//! The remote admin (SaaS), when ADMIN_API_URL is set: the calls of the pusher and back to it, as
//! dev/contracts/admin-api.md lists them (A1…A24). Without it, LocalAdmin (local_admin.rs) answers instead.
//!
//! Most calls carry `Authorization: <ADMIN_API_TOKEN>` (raw); three go to the public ADMIN_URL (A16, A17, A18).
//! Business errors come as HTTP 200 with an ErrorApiData body; transport errors and non-2xx answers become an
//! ErrorApiData built here for A2 and A3, and errors for the others.

use crate::admin_types::{
    IceServer, LivekitCredentials, MemberData, OauthRefreshToken, ShortMapDescriptionListItem, map_answer,
};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::error::ErrorReport;
use crate::observability::Observability;

/// A timeout the TS calls do not have: an admin that stops answering must not hold a page or a socket forever.
const TIMEOUT: Duration = Duration::from_secs(30);

/// AdminAuthenticator applies JavaScript encodeURI before serializing the query.
fn encoded_room(room: &str) -> String {
    use percent_encoding::{CONTROLS, utf8_percent_encode};
    const ESCAPED: &percent_encoding::AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'"')
        .add(b'%')
        .add(b'<')
        .add(b'>')
        .add(b'[')
        .add(b'\\')
        .add(b']')
        .add(b'^')
        .add(b'`')
        .add(b'{')
        .add(b'|')
        .add(b'}');
    utf8_percent_encode(room, ESCAPED).to_string()
}

/// Member identifiers are opaque, including email aliases and provider-specific IDs.
fn member_url(base: &str, id: &str, action: Option<&str>) -> Result<reqwest::Url, String> {
    if matches!(id, "" | "." | "..") {
        return Err("Invalid member identifier".into());
    }
    let mut url = reqwest::Url::parse(base).map_err(|_| "Invalid Admin URL")?;
    url.path_segments_mut()
        .map_err(|_| "Invalid Admin URL")?
        .pop_if_empty()
        .extend(["api", "members", id])
        .extend(action);
    Ok(url)
}

pub struct AdminApi {
    pub(crate) base: String,
    /// ADMIN_URL: the admin's public address.
    public: String,
    pub(crate) token: String,
    http: reqwest::Client,
    room_grants: Option<crate::grants::Grants>,
    observability: Option<Arc<Observability>>,
    /// A1, read once at startup.
    pub capabilities: Value,
}

/// CapabilitiesData.ts strips unknown keys and accepts any string version for a known key.
fn parse_capabilities(mut value: Value) -> Option<Value> {
    const KEYS: &[&str] = &[
        "api/companion/list",
        "api/woka/list",
        "api/domain/verify",
        "api/save-name",
        "api/save-textures",
        "api/livekit/credentials",
        "api/ice-servers",
        "api/analytics/events-batch",
        "api/ban",
        "api/recordings/events",
    ];
    let fields = value.as_object_mut()?;
    fields.retain(|key, _| KEYS.contains(&key.as_str()));
    fields.values().all(Value::is_string).then_some(value)
}

/// `{status:"error", type:"error", …}` built here (the pusher's ROOM_ACCESS_ERROR, MAP_VALIDATION…).
pub fn error_data(code: &str, title: &str, details: &str) -> Value {
    json!({
        "status": "error", "type": "error", "code": code, "title": title, "subtitle": "",
        "details": details, "image": "",
    })
}

/// A status-only Admin call succeeds once the full acknowledgement arrives.
/// Drain chunks under the request timeout without buffering an unbounded body.
pub(crate) async fn send_for_status(request: reqwest::RequestBuilder) -> reqwest::Result<u16> {
    Ok(send_for_headers(request).await?.status().as_u16())
}

/// Return the response metadata after consuming the entire body of a successful acknowledgement.
pub(crate) async fn send_for_headers(request: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    let mut response = request.send().await?;
    if response.status().is_success() {
        while response.chunk().await?.is_some() {}
    }
    Ok(response)
}

async fn acknowledge(request: reqwest::RequestBuilder) -> Result<(), String> {
    match send_for_status(request).await.map_err(request_error)? {
        200..=299 => Ok(()),
        status => Err(format!("Request failed with status code {status}")),
    }
}

// Both query parameters and member paths can contain private identifiers.
fn request_error(error: reqwest::Error) -> String {
    error.without_url().to_string()
}

fn room_access_error(code: &str, title: &str, details: &str) -> Value {
    let mut error = error_data(code, title, details);
    error["subtitle"] = json!("Something wrong happened while connecting!");
    error
}

#[derive(Debug)]
pub enum HostnameChallengeError {
    Request,
    Status(reqwest::StatusCode),
    InvalidPayload,
}

pub(crate) enum SaveError {
    Request,
    UnexpectedStatus,
    Empty(reqwest::StatusCode),
    Refused { status: reqwest::StatusCode, public_error: Option<Value> },
}

/// Who asks A3 (fetchMemberDataByUuid).
pub struct RoomAccess<'a> {
    pub user_identifier: &'a str,
    pub play_uri: &'a str,
    pub ip_address: &'a str,
    pub character_texture_ids: &'a [String],
    pub companion_texture_id: Option<&'a str>,
    pub access_token: Option<&'a str>,
    pub chat_id: Option<&'a str>,
    pub locale: Option<&'a str>,
}

enum Lookup {
    BackMap,
    PusherMap,
    RoomAccess,
}

impl AdminApi {
    // Reports must never include the request URL, provider response or user identifiers.
    fn report_lookup_failure(&self, lookup: Lookup, kind: &'static str) {
        let (entry, path) = match lookup {
            Lookup::BackMap => ("back.map", "/api/map"),
            Lookup::PusherMap => ("pusher.map", "/api/map"),
            Lookup::RoomAccess => ("pusher.room.access", "/api/room/access"),
        };
        tracing::error!(entry, kind, path, "Admin lookup failed");
        let Some(telemetry) = &self.observability else { return };
        let report = ErrorReport::new(kind, format!("Admin lookup failed for {path}"), entry);
        match lookup {
            Lookup::BackMap => telemetry.capture_back_error(report),
            Lookup::PusherMap | Lookup::RoomAccess => telemetry.capture(report),
        }
    }

    /// A1: waits for the capabilities, retrying every ADMIN_API_RETRY_DELAY ms (500) for as long as it takes, as the
    /// pusher and the back do before they listen. None without ADMIN_API_URL.
    pub async fn connect(state: &crate::AppState) -> Option<Arc<Self>> {
        let config = &state.config;
        let http = state.http.clone();
        let get = |k: &str| config.raw.get(k).filter(|v| !v.is_empty()).cloned();
        let base = config.admin_api_url.clone()?;
        let retry = Duration::from_millis(get("ADMIN_API_RETRY_DELAY").and_then(|v| v.parse().ok()).unwrap_or(500));
        let mut warned = false;
        let capabilities = loop {
            let asked = http.get(format!("{base}/api/capabilities")).timeout(TIMEOUT).send().await;
            if let Ok(response) = asked
                && response.status().is_success()
                && let Ok(body) = response.json().await
                && let Some(capabilities) = parse_capabilities(body)
            {
                break capabilities;
            }
            if !warned {
                tracing::warn!(%base, "the admin does not answer /api/capabilities yet, retrying");
                warned = true;
            }
            tokio::time::sleep(retry).await;
        };
        tracing::info!(%base, "connected to the admin");
        Some(Arc::new(Self {
            public: get("ADMIN_URL").unwrap_or_else(|| base.clone()).trim_end_matches('/').to_owned(),
            base,
            token: get("ADMIN_API_TOKEN").unwrap_or_default(),
            http,
            room_grants: crate::grants::Grants::for_config(config),
            observability: Some(state.observability.clone()),
            capabilities,
        }))
    }

    /// For tests: an admin at `base` with known capabilities.
    pub fn with(base: &str, token: &str, capabilities: Value, http: reqwest::Client) -> Arc<Self> {
        Arc::new(Self {
            base: base.into(),
            public: base.into(),
            token: token.into(),
            http,
            room_grants: None,
            observability: None,
            capabilities,
        })
    }

    /// A capability is on at "v1".
    pub fn has(&self, capability: &str) -> bool {
        self.capabilities[capability] == "v1"
    }

    fn request(&self, method: reqwest::Method, url: impl reqwest::IntoUrl) -> reqwest::RequestBuilder {
        self.http.request(method, url).header("Authorization", &self.token).timeout(TIMEOUT)
    }

    fn api(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.request(method, format!("{}{path}", self.base))
    }

    async fn response(builder: reqwest::RequestBuilder) -> Result<reqwest::Response, String> {
        let r = builder.send().await.map_err(request_error)?;
        let status = r.status();
        if !status.is_success() {
            return Err(format!("Request failed with status code {}", status.as_u16()));
        }
        Ok(r)
    }

    async fn json(builder: reqwest::RequestBuilder) -> Result<Value, String> {
        Self::response(builder).await?.json::<Value>().await.map_err(request_error)
    }

    /// Axios passes malformed JSON on successful responses through to schema validation.
    async fn schema_body(builder: reqwest::RequestBuilder) -> Result<Value, String> {
        let bytes = Self::response(builder).await?.bytes().await.map_err(request_error)?;
        Ok(serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    /// A2 from the backend has no browser locale or player credentials.
    pub(crate) async fn room_map_details(&self, play_uri: &str) -> Value {
        self.fetch_map(play_uri, None, None).await
    }

    /// A2: the map of a room (MapDetailsData), a redirection (RoomRedirect) or an error, never a failure.
    pub async fn map_details(&self, play_uri: &str, user: Option<(&str, Option<&str>)>, locale: Option<&str>) -> Value {
        self.fetch_map(play_uri, user, Some(locale.unwrap_or("en"))).await
    }

    async fn fetch_map(&self, play_uri: &str, user: Option<(&str, Option<&str>)>, locale: Option<&str>) -> Value {
        let mut query = vec![("playUri", play_uri.to_owned())];
        if let Some((id, token)) = user {
            query.push(("userId", id.to_owned()));
            if let Some(t) = token {
                query.push(("accessToken", t.to_owned()));
            }
        }
        let request = self.api(reqwest::Method::GET, "/api/map").query(&query);
        let request = match locale {
            Some(language) => request.header("Accept-Language", language),
            None => request.header("Accept", "application/json"),
        };
        let lookup = if locale.is_some() { Lookup::PusherMap } else { Lookup::BackMap };
        let mut error = match Self::schema_body(request).await {
            Ok(body) => {
                if let Some(answer) = map_answer(&body) {
                    return answer;
                }
                self.report_lookup_failure(lookup, "AdminSchemaError");
                error_data(
                    "MAP_VALIDATION",
                    "Invalid server response",
                    "The server answered with an invalid response. The administrator has been notified.",
                )
            }
            Err(message) => {
                self.report_lookup_failure(lookup, "AdminRequestError");
                error_data("ROOM_ACCESS_ERROR", "Connection error", &message)
            }
        };
        error["subtitle"] = json!("Something wrong happened while fetching map details!");
        if locale.is_some() {
            error.as_object_mut().unwrap().remove("image");
        }
        error
    }

    /// A3: who the user is in this room (FetchMemberDataByUuidResponse), or an ErrorApiData.
    pub async fn room_access(&self, a: RoomAccess<'_>) -> Value {
        let mut query: Vec<(&str, String)> = vec![
            ("userIdentifier", a.user_identifier.to_owned()),
            ("playUri", a.play_uri.to_owned()),
            ("ipAddress", a.ip_address.to_owned()),
        ];
        for id in a.character_texture_ids {
            query.push(("characterTextureIds[]", id.clone()));
        }
        if let Some(c) = a.companion_texture_id {
            query.push(("companionTextureId", c.to_owned()));
        }
        if let Some(t) = a.access_token {
            query.push(("accessToken", t.to_owned()));
        }
        query.push(("isLogged", if crate::jwt::is_logged(a.access_token) { "1" } else { "0" }.to_owned()));
        if let Some(c) = a.chat_id {
            query.push(("chatID", c.to_owned()));
        }
        let builder = self
            .api(reqwest::Method::GET, "/api/room/access")
            .query(&query)
            .header("Accept-Language", a.locale.unwrap_or("en"));
        let body = match Self::schema_body(builder).await {
            Ok(body) => body,
            Err(message) => {
                self.report_lookup_failure(Lookup::RoomAccess, "AdminRequestError");
                return room_access_error("ROOM_ACCESS_ERROR", "Connection error", &message);
            }
        };
        if let Some(answer) = crate::admin_types::room_access_answer(&body) {
            return answer;
        }
        self.report_lookup_failure(Lookup::RoomAccess, "AdminSchemaError");
        room_access_error(
            "ROOM_ACCESS_VALIDATION",
            "Invalid server response",
            "The server answered with an invalid response. The administrator has been notified.",
        )
    }

    /// A4: the Cloudflare challenge of a custom host name (no token).
    pub async fn cf_challenge(&self, host: &str) -> Result<String, HostnameChallengeError> {
        let response = self
            .http
            .get(format!("{}/white-label/cf-challenge", self.base))
            .query(&[("host", host)])
            .timeout(TIMEOUT)
            .send()
            .await
            .map_err(|_| HostnameChallengeError::Request)?;
        if !response.status().is_success() {
            return Err(HostnameChallengeError::Status(response.status()));
        }
        let plain = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/plain"));
        let text = response.text().await.map_err(|_| HostnameChallengeError::Request)?;
        // Axios decodes JSON before the string schema runs. Preserve plain numeric challenge codes verbatim.
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::String(challenge)) => Ok(challenge),
            Ok(Value::Number(_)) if plain => Ok(text),
            Ok(_) => Err(HostnameChallengeError::InvalidPayload),
            Err(_) => Ok(text),
        }
    }

    /// A5: a report (the answer is ignored, errors swallowed by the caller).
    pub async fn report(&self, reported: &str, comment: &str, reporter: &str, room: &str) -> Result<(), String> {
        let body = json!({"reportedUserUuid": reported, "reportedUserComment": comment, "reporterUserUuid": reporter, "reportWorldSlug": room});
        acknowledge(self.api(reqwest::Method::POST, "/api/report").header("Accept-Language", "en").json(&body)).await
    }

    /// A6: the maps of the world.
    pub async fn rooms_from_same_world(
        &self,
        room: &str,
        tags: &[String],
        bypass: bool,
    ) -> Result<Vec<ShortMapDescriptionListItem>, String> {
        let query = [("roomUrl", room.to_owned()), ("bypassTagFilter", bypass.to_string()), ("tags", tags.join(","))];
        let builder =
            self.api(reqwest::Method::GET, "/api/room/sameWorld").query(&query).header("Accept-Language", "en");
        let value = Self::json(builder).await?;
        // ShortMapDescription permits an omitted wamUrl, while nullable metadata is valid.
        if value.as_array().is_some_and(|rooms| rooms.iter().any(|room| room.get("wamUrl").is_some_and(Value::is_null)))
        {
            return Err("Invalid answer from the admin to /api/room/sameWorld: wamUrl must be a string".into());
        }
        crate::admin_types::parse_list("/api/room/sameWorld", value)
    }

    /// A7: true when the ban is stored, false when the admin refuses it.
    pub async fn ban(
        &self,
        uuid: &str,
        play_uri: &str,
        name: &str,
        message: &str,
        by: &str,
        ip: Option<&str>,
    ) -> Result<bool, String> {
        let mut body =
            json!({"uuidToBan": uuid, "playUri": play_uri, "name": name, "message": message, "byUserUuid": by});
        if let Some(ip) = ip {
            body["ipAddress"] = ip.into();
        }
        let response = self.api(reqwest::Method::POST, "/api/ban").json(&body).send().await.map_err(request_error)?;
        if !response.status().is_success() {
            return Err(format!("Ban request failed with status {}", response.status()));
        }
        // A7 accepts any successful body, including 204 or plain text. Only an
        // explicit error status denotes a refusal, regardless of the other fields.
        let bytes = response.bytes().await.map_err(request_error)?;
        if serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| v["status"] == "error") {
            tracing::warn!(user = %uuid, "the admin refused the ban");
            return Ok(false);
        }
        Ok(true)
    }

    /// A8: the tags used in the room ([] on any failure).
    pub async fn room_tags(&self, room: &str) -> Vec<String> {
        let v = Self::json(self.api(reqwest::Method::GET, "/api/room/tags").query(&[("roomUrl", room)])).await;
        match v.map(serde_json::from_value) {
            Ok(Ok(tags)) => tags,
            Ok(Err(e)) => {
                tracing::warn!(%room, error = %e, "the admin's room tags are not a list of strings");
                Vec::new()
            }
            Err(e) => {
                tracing::warn!(%room, error = %e, "could not fetch the room tags from the admin");
                Vec::new()
            }
        }
    }

    /// A9, A10, A11: saves of a logged user's choices; exactly 204 is a success.
    pub(crate) async fn save(&self, path: &str, body: Value) -> Result<(), SaveError> {
        let response =
            self.api(reqwest::Method::POST, path).json(&body).send().await.map_err(|_| SaveError::Request)?;
        let status = response.status();
        if status == reqwest::StatusCode::NO_CONTENT {
            return Ok(());
        }
        if !status.is_client_error() && !status.is_server_error() {
            return Err(SaveError::UnexpectedStatus);
        }
        let bytes = response.bytes().await.map_err(|_| SaveError::Request)?;
        let body = serde_json::from_slice::<Value>(&bytes).ok();
        // GlobalErrorHandler falls back to the HTTP reason phrase for an empty or falsy body.
        if bytes.is_empty()
            || matches!(&body, Some(Value::Null | Value::Bool(false)))
            || body.as_ref().is_some_and(|v| v.as_str() == Some("") || v.as_f64() == Some(0.0))
        {
            return Err(SaveError::Empty(status));
        }
        let public_error = body.as_ref().and_then(crate::admin_types::error_answer);
        Err(SaveError::Refused { status, public_error })
    }

    /// A12, A13, A14: lists of the world for a search.
    pub async fn search(&self, path: &str, play_uri: &str, text: &str) -> Result<Value, String> {
        Self::json(self.api(reqwest::Method::GET, path).query(&[("playUri", play_uri), ("searchText", text)])).await
    }

    /// A15: one member.
    pub async fn member(&self, uuid: &str) -> Result<MemberData, String> {
        let url = member_url(&self.base, uuid, None)?;
        let mut card = Self::json(self.request(reqwest::Method::GET, url)).await?;
        // A15 can omit the nullable contact fields that A13 requires on search results.
        if let Some(fields) = card.as_object_mut() {
            fields.entry("name").or_insert(Value::Null);
            fields.entry("email").or_insert(Value::Null);
        }
        crate::admin_types::parse("/api/members/{uuid}", card)
    }

    /// A16: the Matrix id of a member (on ADMIN_URL).
    pub async fn update_chat_id(&self, email: &str, chat_id: &str, room: &str) -> Result<(), String> {
        let body = json!({"chatId": chat_id, "userIdentifier": email, "roomUrl": room});
        let url = member_url(&self.public, email, Some("chatId"))?;
        acknowledge(self.request(reqwest::Method::PUT, url).json(&body)).await
    }

    /// A17: a third-party token refreshed (on ADMIN_URL).
    pub async fn refresh_oauth_token(
        &self,
        token: &str,
        provider: Option<&str>,
        user: Option<&str>,
    ) -> Result<OauthRefreshToken, String> {
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct RefreshRequest<'a> {
            access_token: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            provider: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            user_identifier: Option<&'a str>,
        }
        let body = RefreshRequest { access_token: token, provider, user_identifier: user };
        let builder =
            self.request(reqwest::Method::POST, format!("{}/api/oauth/refreshtoken", self.public)).json(&body);
        crate::admin_types::parse("/api/oauth/refreshtoken", Self::json(builder).await?)
    }

    /// A18: the ICE servers of the user (on ADMIN_URL).
    pub async fn ice_servers(&self, room: &str, user: &str) -> Result<Vec<IceServer>, String> {
        let url = format!("{}/api/ice-servers", self.public);
        let builder = self.request(reqwest::Method::GET, url).query(&[("roomUrl", room), ("userIdentifier", user)]);
        let data = Self::json(builder).await?;
        // IceServer.ts allows these strings to be absent, but rejects explicit nulls.
        for server in data.as_array().into_iter().flatten() {
            for field in ["username", "credential", "credentialType"] {
                if server.get(field).is_some_and(Value::is_null) {
                    return Err(format!("Invalid answer from the admin to /api/ice-servers: {field} must be a string"));
                }
            }
        }
        crate::admin_types::parse_list("/api/ice-servers", data)
    }

    /// A19, A20: the wokas or companions offered in a room.
    pub async fn list(&self, path: &str, room: &str, uuid: &str) -> Result<Value, String> {
        Self::json(self.api(reqwest::Method::GET, path).query(&[("roomUrl", room), ("uuid", uuid)])).await
    }

    /// A21: whether a playUri may receive the browser after a login or a logout.
    pub async fn verify_domain(&self, uri: &str) -> bool {
        acknowledge(self.api(reqwest::Method::GET, "/api/domain/verify").query(&[("uri", uri)])).await.is_ok()
    }

    /// A24: the LiveKit credentials of a room (capability api/livekit/credentials).
    pub async fn livekit_credentials(&self, play_uri: &str) -> Result<LivekitCredentials, String> {
        let builder = self
            .api(reqwest::Method::GET, "/api/livekit/credentials")
            .query(&[("playUri", play_uri)])
            .header("Accept", "application/json");
        let data = Self::json(builder).await?;
        if data.get("autoRecording").is_some_and(Value::is_null) {
            return Err(
                "Invalid answer from the admin to /api/livekit/credentials: autoRecording must be a boolean".into()
            );
        }
        let mut settings: LivekitCredentials = crate::admin_types::parse("/api/livekit/credentials", data)?;
        settings.livekit_host = crate::livekit::Livekit::api_host(
            &settings.livekit_host,
            &settings.livekit_api_key,
            &settings.livekit_api_secret,
        )
        .ok_or("Invalid LiveKit endpoint or credentials from the admin")?;
        Ok(settings)
    }

    /// A23: the end of a recording, retried after 250 ms, 1 s and 4 s on a network error, 5xx, 408 or 429.
    pub async fn recording_ended(&self, payload: Value) -> Result<(), String> {
        for delay in [0u64, 250, 1000, 4000] {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let request = self
                .api(reqwest::Method::POST, "/api/recordings/events")
                .header("Accept", "application/json")
                .timeout(Duration::from_secs(5))
                .json(&payload);
            match send_for_status(request).await {
                Ok(200..=299) => return Ok(()),
                Ok(status @ 400..=499) if status != 408 && status != 429 => {
                    return Err(format!("Admin rejected the recording event with HTTP {status}"));
                }
                _ => {}
            }
        }
        Err("Recording event delivery failed after four attempts".into())
    }

    /// AdminAuthenticator: `GET /api/room-api/authorization?roomUrl=` with the key.
    pub async fn room_api_authorize(&self, key: &str, room: &str) -> Result<(), tonic::Status> {
        let room = encoded_room(room);
        crate::grants::Grants::authorize(self.room_grants.as_ref(), &room, key, self.check_room_key(key, &room)).await
    }

    async fn check_room_key(&self, key: &str, room: &str) -> Result<Option<Duration>, tonic::Status> {
        let response = self
            .http
            .get(format!("{}/api/room-api/authorization", self.base))
            .header("X-API-Key", key)
            .query(&[("roomUrl", room)])
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "the admin did not answer the Room API authorization");
                tonic::Status::internal("Internal error, please contact us!")
            })?;
        let status = response.status();
        let ttl = crate::grants::response_lifetime(&response);
        let invalid = || tonic::Status::internal("Unexpected error! Please contact us!");
        let text = response.text().await.map_err(|_| invalid())?;
        let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
        if !status.is_success() {
            let code = match status.as_u16() {
                400 => tonic::Code::Unknown,
                403 => tonic::Code::PermissionDenied,
                404 => tonic::Code::NotFound,
                500.. => tonic::Code::Internal,
                _ => tonic::Code::Unauthenticated,
            };
            let message = body["message"].as_str().or_else(|| body.as_str()).unwrap_or_else(|| {
                if body.is_object() || text.is_empty() { "Room authorization failed" } else { &text }
            });
            return Err(tonic::Status::new(code, message));
        }
        match body["success"].as_bool() {
            Some(true) => return Ok(ttl),
            Some(false) => {}
            None => return Err(invalid()),
        }
        let message = body["message"].as_str().ok_or_else(invalid)?;
        Err(match body["error"].as_str() {
            Some("UNAUTHENTICATED") => tonic::Status::unauthenticated(message),
            Some("NOT_FOUND") => tonic::Status::not_found(message),
            Some("PERMISSION_DENIED") => tonic::Status::permission_denied(message),
            Some("INTERNAL") => tonic::Status::internal(message),
            Some("UNKNOWN") => tonic::Status::unknown(message),
            _ => invalid(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn truncated_success() -> axum::response::Response {
        let short = futures_util::stream::once(async {
            // Let the client receive successful headers before the connection closes.
            tokio::time::sleep(Duration::from_millis(20)).await;
            Ok::<_, std::io::Error>("x")
        });
        axum::response::Response::builder()
            .header("content-length", "10")
            .body(axum::body::Body::from_stream(short))
            .unwrap()
    }

    #[tokio::test]
    async fn incomplete_admin_acknowledgements_are_not_successes() {
        use axum::{
            Json, Router,
            http::StatusCode,
            response::IntoResponse,
            routing::{get, post, put},
        };
        use std::sync::atomic::{AtomicBool, Ordering};

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let first = Arc::new(AtomicBool::new(true));
        let api = Router::new()
            .route("/api/domain/verify", get(truncated_success))
            .route("/api/report", post(truncated_success))
            .route("/api/members/alice/chatId", put(truncated_success))
            .route(
                "/api/recordings/events",
                post(move |Json(body): Json<Value>| async move {
                    let rejected = body["egressId"] == "rejected";
                    tx.send(body).unwrap();
                    if rejected {
                        StatusCode::BAD_REQUEST.into_response()
                    } else if first.swap(false, Ordering::Relaxed) {
                        truncated_success().await
                    } else {
                        StatusCode::NO_CONTENT.into_response()
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        let admin = AdminApi::with(&base, "fixture", json!({}), reqwest::Client::new());
        let event = json!({"egressId": "capture", "phase": "ended"});
        admin.recording_ended(event.clone()).await.unwrap();
        assert_eq!(rx.try_recv().unwrap(), event);
        assert_eq!(rx.try_recv().unwrap(), event);
        let rejected = json!({"egressId": "rejected"});
        assert!(admin.recording_ended(rejected.clone()).await.unwrap_err().contains("400"));
        assert_eq!(rx.try_recv().unwrap(), rejected);
        assert!(rx.try_recv().is_err());

        let room = "https://team.test/@/world/lobby";
        assert!(!admin.verify_domain(room).await);
        assert!(admin.report("alice", "test", "bob", room).await.is_err());
        assert!(admin.update_chat_id("alice", "@alice:team.test", room).await.is_err());
        task.abort();
    }

    #[test]
    fn capabilities_keep_all_supported_string_versions_and_strip_extensions() {
        let expected = json!({
            "api/companion/list":"v1", "api/woka/list":"v1", "api/domain/verify":"v1",
            "api/save-name":"v1", "api/save-textures":"v1", "api/livekit/credentials":"v1",
            "api/ice-servers":"v2", "api/analytics/events-batch":"v1", "api/ban":"v1",
            "api/recordings/events":"v1"
        });
        let mut input = expected.clone();
        input["api/analytics/video-quality-batch"] = json!("v1");
        input["extension"] = json!(false);
        assert_eq!(parse_capabilities(input), Some(expected));
        assert_eq!(parse_capabilities(json!({})), Some(json!({})));
        assert_eq!(parse_capabilities(json!([])), None);
    }

    #[test]
    fn metatag_defaults_preserve_absent_null_and_explicit_values() {
        for details in [
            json!({"group":"acme"}),
            json!({"group":null,"metatags":null}),
            json!({"group":null,"metatags":{
                "title":"Acme", "description":"", "author":"Team", "provider":"Studio",
                "favIcons":[], "manifestIcons":[]
            }}),
        ] {
            assert_eq!(map_answer(&details).unwrap(), details);
        }
        assert_eq!(map_answer(&json!({"group":null,"metatags":{}})).unwrap()["metatags"]["title"], "WorkAdventure");
    }

    #[tokio::test]
    async fn map_access_errors_do_not_expose_the_access_token() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = axum::Router::new()
            .route("/api/map", axum::routing::get(|| async { (axum::http::StatusCode::OK, "not-json") }))
            .route("/api/room/access", axum::routing::get(|| async { (axum::http::StatusCode::OK, "not-json") }));
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let admin = AdminApi::with(&base, "test", json!({}), reqwest::Client::new());

        let answer =
            admin.map_details("http://play.test/room", Some(("alice", Some("secret-access-token"))), None).await;
        assert_eq!(answer["code"], "MAP_VALIDATION");
        let details = answer["details"].as_str().unwrap();
        assert!(!details.contains("secret-access-token"), "{details}");

        let access = admin
            .room_access(RoomAccess {
                user_identifier: "alice",
                play_uri: "http://play.test/room",
                ip_address: "127.0.0.1",
                character_texture_ids: &[],
                companion_texture_id: None,
                access_token: Some("secret-access-token"),
                chat_id: None,
                locale: None,
            })
            .await;
        let details = access["details"].as_str().unwrap();
        assert!(!details.contains("secret-access-token"), "{details}");
    }

    #[tokio::test]
    async fn room_authorization_checks_http_status_before_accepting_a_verdict() {
        use axum::{Json, extract::Query, http::HeaderMap, response::IntoResponse};
        use tonic::Code;
        let app = axum::Router::new().route(
            "/api/room-api/authorization",
            axum::routing::get(
                |headers: HeaderMap, Query(query): Query<std::collections::HashMap<String, String>>| async move {
                    assert_eq!(query["roomUrl"], "https://play.test/@/caf%C3%A9%20a+b/%252F?x=1&y=2#start");
                    match headers["x-api-key"].to_str().unwrap() {
                        "business" => {
                            Json(json!({"success":false,"error":"NOT_FOUND","message":"missing"})).into_response()
                        }
                        "json-string" => {
                            (axum::http::StatusCode::FORBIDDEN, Json("Access to \"room\" denied")).into_response()
                        }
                        "plain" => (axum::http::StatusCode::FORBIDDEN, "Access denied").into_response(),
                        "object" => (axum::http::StatusCode::FORBIDDEN, Json(json!({"message":"Access denied"})))
                            .into_response(),
                        "no-flag" => Json(json!({"error":"NOT_FOUND","message":"missing"})).into_response(),
                        "no-message" => Json(json!({"success":false,"error":"NOT_FOUND"})).into_response(),
                        status => (
                            axum::http::StatusCode::from_u16(status.parse().unwrap()).unwrap(),
                            Json(json!({"success":true})),
                        )
                            .into_response(),
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, app).into_future());
        let admin = AdminApi::with(&base, "test", json!({}), reqwest::Client::new());
        for (key, code) in [
            ("400", Code::Unknown),
            ("401", Code::Unauthenticated),
            ("403", Code::PermissionDenied),
            ("json-string", Code::PermissionDenied),
            ("plain", Code::PermissionDenied),
            ("object", Code::PermissionDenied),
            ("404", Code::NotFound),
            ("503", Code::Internal),
            ("business", Code::NotFound),
            ("no-flag", Code::Internal),
            ("no-message", Code::Internal),
        ] {
            let err =
                admin.room_api_authorize(key, "https://play.test/@/café a+b/%2F?x=1&y=2#start").await.unwrap_err();
            assert_eq!(err.code(), code, "{key}");
            match key {
                "json-string" => assert_eq!(err.message(), "Access to \"room\" denied"),
                "plain" | "object" => assert_eq!(err.message(), "Access denied"),
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn room_api_authorize_handles_success_refusal_and_network_failure() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = axum::Router::new().route(
            "/api/room-api/authorization",
            axum::routing::get(|headers: axum::http::HeaderMap| async move {
                let key = headers.get("X-API-Key").and_then(|v| v.to_str().ok()).unwrap_or("");
                match key {
                    "valid-key" => axum::Json(json!({ "success": true })).into_response(),
                    "bad-key" => (
                        axum::http::StatusCode::UNAUTHORIZED,
                        axum::Json(json!({ "success": false, "error": "UNAUTHENTICATED", "message": "bad key" })),
                    )
                        .into_response(),
                    "forbidden-key" => (
                        axum::http::StatusCode::FORBIDDEN,
                        axum::Json(json!({ "success": false, "error": "PERMISSION_DENIED", "message": "forbidden" })),
                    )
                        .into_response(),
                    _ => (axum::http::StatusCode::BAD_GATEWAY, "not-json").into_response(),
                }
            }),
        );
        use axum::response::IntoResponse;
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let admin = AdminApi::with(&base, "test", json!({}), reqwest::Client::new());

        assert!(admin.room_api_authorize("valid-key", "https://play.test/room").await.is_ok());

        let err = admin.room_api_authorize("bad-key", "https://play.test/room").await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Unauthenticated);
        assert_eq!(err.message(), "bad key");

        let err = admin.room_api_authorize("forbidden-key", "https://play.test/room").await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::PermissionDenied);
        assert_eq!(err.message(), "forbidden");

        let err = admin.room_api_authorize("broken-json", "https://play.test/room").await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Internal);

        let closed_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_base = format!("http://{}", closed_listener.local_addr().unwrap());
        drop(closed_listener);
        let unreachable_admin = AdminApi::with(&closed_base, "test", json!({}), reqwest::Client::new());
        let err = unreachable_admin.room_api_authorize("valid-key", "https://play.test/room").await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::Internal);
    }
}
