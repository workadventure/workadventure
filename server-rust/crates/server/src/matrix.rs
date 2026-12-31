//! Synapse, as the pusher's MatrixProvider uses it: an admin session (configured directly with
//! MATRIX_ADMIN_ACCESS_TOKEN, or logged in with MATRIX_ADMIN_USER / MATRIX_ADMIN_PASSWORD on
//! MATRIX_API_URI) that creates the chat rooms of the map's areas, invites players into them, makes the
//! admins of the world their moderators, and kicks those who leave.
//!
//! When using password login, the admin's access token is shared by every server through Redis
//! (`matrix-admin-access-token:<domain>:<user>`, no expiry), behind a lock (`…-lock:…`, 30 s) so that only
//! one of them logs in; a 401 or `M_UNKNOWN_TOKEN` drops it and the request is tried once more with a new one.
//! When `MATRIX_ADMIN_ACCESS_TOKEN` is set, it is sent as-is without logging in or retrying on 401.

mod membership;
pub(crate) use membership::Membership;

use std::sync::Arc;
use std::time::{Duration, Instant};

use redis::AsyncCommands;
use redis::aio::ConnectionManager;
use serde_json::{Value, json};
use wa_core::wam_properties::matrix_room_property;

use crate::config::Config;

const FOLDER: &str = "current-visited-room";

#[derive(Debug)]
struct CallError {
    message: String,
    status: Option<u16>,
    retryable: bool,
    retry_after: Option<Duration>,
}

impl CallError {
    fn response(message: String, status: u16, body: &Value, delay: Option<&reqwest::header::HeaderValue>) -> Self {
        Self {
            message,
            status: Some(status),
            retryable: (status == 429 || status >= 500) && body["errcode"] != "M_UNKNOWN_TOKEN",
            retry_after: retry_delay(body, delay.and_then(|v| v.to_str().ok())),
        }
    }

    fn unavailable(message: String) -> Self {
        Self { message, status: None, retryable: true, retry_after: None }
    }

    /// Synapse did not apply the request. A lost or failed answer proves nothing.
    fn is_refusal(&self) -> bool {
        self.status.is_some_and(|status| status < 500 && status != 408)
    }
}

#[derive(Debug)]
enum InviteError {
    /// The user has no invitation from this call.
    Refused(String),
    /// Synapse may have invited the user, so the entry needs a departure.
    Unconfirmed(String),
}

fn retry_delay(body: &Value, header: Option<&str>) -> Option<Duration> {
    body["retry_after_ms"]
        .as_f64()
        .and_then(|ms| Duration::try_from_secs_f64(ms / 1000.0).ok())
        .or_else(|| Duration::try_from_secs_f64(header?.trim().parse().ok()?).ok())
}

type SetupAttempt = Arc<tokio::sync::OnceCell<Result<(), String>>>;

pub struct Matrix {
    rooms: membership::Rooms,
    shared_areas: bool,
    cleanup_slots: tokio::sync::Semaphore,
    /// MATRIX_API_URI, ending with exactly one `/`.
    api: String,
    domain: String,
    user: String,
    password: Option<String>,
    /// Configured MATRIX_ADMIN_ACCESS_TOKEN: takes precedence over password login and is never refreshed.
    configured_token: Option<String>,
    http: reqwest::Client,
    redis: Option<ConnectionManager>,
    token: tokio::sync::Mutex<Option<String>>,
    setup: parking_lot::Mutex<SetupAttempt>,
    folder: tokio::sync::OnceCell<String>,
}

/// `!` and an opaque part. Since room version 12 that part is a hash without a server name.
/// URL delimiters are refused even though they could be encoded: a proxy may decode them.
fn is_room_id(id: &str) -> bool {
    id.len() <= 255
        && id.strip_prefix('!').is_some_and(|opaque| {
            !opaque.is_empty()
                && !opaque.contains(|c: char| c.is_control() || matches!(c, '/' | '\\' | '?' | '#' | '%'))
        })
}

fn room_segment(room: &str) -> Result<percent_encoding::PercentEncode<'_>, String> {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const ESCAPE: &AsciiSet =
        &NON_ALPHANUMERIC.remove(b'!').remove(b':').remove(b'-').remove(b'.').remove(b'_').remove(b'~');
    if !is_room_id(room) {
        return Err("Invalid Matrix room ID".into());
    }
    Ok(utf8_percent_encode(room, ESCAPE))
}

/// The client API path of one room. Every request about a room goes through here.
fn room_path(room: &str, resource: &str) -> Result<String, String> {
    Ok(format!("_matrix/client/r0/rooms/{}/{resource}", room_segment(room)?))
}

fn redis_key(domain: &str, user: &str) -> String {
    format!("matrix-admin-access-token:{domain}:{user}")
}

impl Matrix {
    /// None unless MATRIX_API_URI, MATRIX_ADMIN_USER, MATRIX_DOMAIN and either
    /// MATRIX_ADMIN_ACCESS_TOKEN or MATRIX_ADMIN_PASSWORD are set.
    pub fn from_config(config: &Config, http: reqwest::Client) -> Option<Arc<Self>> {
        let get = |k: &str| config.raw.get(k).filter(|v| !v.is_empty()).cloned();
        let password = get("MATRIX_ADMIN_PASSWORD");
        let configured_token = get("MATRIX_ADMIN_ACCESS_TOKEN");
        if password.is_none() && configured_token.is_none() {
            return None;
        }
        let matrix = Arc::new(Self {
            shared_areas: config.redis_host.is_some(),
            api: format!("{}/", get("MATRIX_API_URI")?.trim_end_matches('/')),
            domain: get("MATRIX_DOMAIN")?,
            user: get("MATRIX_ADMIN_USER")?,
            password,
            configured_token,
            http,
            redis: crate::redis_store::connect(config, None),
            token: Default::default(),
            setup: Default::default(),
            rooms: Default::default(),
            cleanup_slots: tokio::sync::Semaphore::new(10),
            folder: Default::default(),
        });
        if matrix.shared_areas {
            membership::start(&matrix);
        }
        Some(matrix)
    }

    /// `@<MATRIX_ADMIN_USER>:<MATRIX_DOMAIN>`.
    pub fn admin_id(&self) -> String {
        format!("@{}:{}", self.user, self.domain)
    }

    async fn login(&self) -> Result<String, CallError> {
        let password = self.password.as_deref().ok_or_else(|| CallError {
            status: None,
            message: "MATRIX_ADMIN_PASSWORD is not configured".to_owned(),
            retryable: false,
            retry_after: None,
        })?;
        let body = json!({"type": "m.login.password", "user": self.user, "password": password});
        let response = self
            .http
            .post(format!("{}_matrix/client/r0/login", self.api))
            .json(&body)
            .send()
            .await
            .map_err(|e| CallError::unavailable(e.to_string()))?;
        let status = response.status().as_u16();
        let delay = response.headers().get(reqwest::header::RETRY_AFTER).cloned();
        let v: Value = response.json().await.unwrap_or(Value::Null);
        match v["access_token"].as_str() {
            Some(t) if status == 200 && v["errcode"].is_null() && !t.is_empty() => Ok(t.to_owned()),
            _ => {
                Err(CallError::response(format!("Matrix login: {status} {}", v["errcode"]), status, &v, delay.as_ref()))
            }
        }
    }

    /// The admin's token: configured token, this process's, Redis's, or a new login under the lock.
    async fn access_token(&self) -> Result<String, CallError> {
        if let Some(token) = &self.configured_token {
            return Ok(token.clone());
        }
        let mut mine = self.token.lock().await;
        if let Some(t) = mine.as_ref() {
            return Ok(t.clone());
        }
        let Some(mut redis) = self.redis.clone() else {
            let t = self.login().await?;
            *mine = Some(t.clone());
            return Ok(t);
        };
        let key = redis_key(&self.domain, &self.user);
        let lock = format!("matrix-admin-access-token-lock:{}:{}", self.domain, self.user);
        let me = format!("{}-{}", std::process::id(), uuid::Uuid::new_v4());
        let deadline = Instant::now() + Duration::from_secs(35);
        while Instant::now() < deadline {
            if let Ok(Some(t)) = redis.get::<_, Option<String>>(&key).await {
                *mine = Some(t.clone());
                return Ok(t);
            }
            if crate::redis_store::try_acquire_lease(&mut redis, &lock, &me, 30)
                .await
                .map_err(CallError::unavailable)?
            {
                let found = redis.get::<_, Option<String>>(&key).await.ok().flatten();
                let result = match found {
                    Some(t) => Ok(t),
                    None => match self.login().await {
                        Ok(t) => redis
                            .set::<_, _, ()>(&key, &t)
                            .await
                            .map(|()| t)
                            .map_err(|e| CallError::unavailable(e.to_string())),
                        Err(e) => Err(e),
                    },
                };
                crate::redis_store::delete_if_value(&mut redis, &lock, &me).await;
                let t = result?;
                *mine = Some(t.clone());
                return Ok(t);
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err(CallError::unavailable("Timed out while waiting for the Matrix admin access token lock".into()))
    }

    /// Forgets a token Synapse refused, here and in Redis (unless another server already replaced it).
    async fn invalidate(&self, bad: &str) {
        let mut mine = self.token.lock().await;
        if mine.as_deref() == Some(bad) {
            *mine = None;
        }
        if let Some(mut redis) = self.redis.clone() {
            let key = redis_key(&self.domain, &self.user);
            crate::redis_store::delete_if_value(&mut redis, &key, bad).await;
        }
    }

    /// An authenticated call; a refused token is replaced once. The answer's body, or an error with its status.
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, CallError> {
        let mut retried = false;
        loop {
            let token = self.access_token().await?;
            let mut request = self.http.request(method.clone(), format!("{}{path}", self.api)).bearer_auth(&token);
            if let Some(b) = body {
                request = request.json(b);
            }
            let r = request
                .timeout(Duration::from_secs(30))
                .send()
                .await
                .map_err(|e| CallError::unavailable(e.to_string()))?;
            let status = r.status().as_u16();
            let delay = r.headers().get(reqwest::header::RETRY_AFTER).cloned();
            let v: Value = r.json().await.unwrap_or(Value::Null);
            let refused = status == 401 || v["errcode"] == "M_UNKNOWN_TOKEN";
            if refused && self.configured_token.is_none() && !retried {
                retried = true;
                self.invalidate(&token).await;
                continue;
            }
            if status == 200 && !refused {
                return Ok(v);
            }
            if refused && self.configured_token.is_some() {
                tracing::error!("The configured Matrix admin token was rejected. Issue a new one and redeploy.");
            }
            let message = format!("{path}: {status} {}", v["error"].as_str().unwrap_or_default());
            return Err(CallError::response(message, status, &v, delay.as_ref()));
        }
    }

    /// Set up the admin account once. Synapse's delay takes priority over linear backoff.
    async fn lift_rate_limit(&self) -> Result<(), String> {
        // All waiters observe the same failure. Only a new call starts a fresh attempt.
        let attempt = {
            let mut setup = self.setup.lock();
            if setup.get().is_some_and(Result::is_err) {
                *setup = Default::default();
            }
            setup.clone()
        };
        attempt
            .get_or_init(|| async {
                let path = format!("_synapse/admin/v1/users/{}/override_ratelimit", self.admin_id());
                let body = json!({"message_per_second": 0, "burst_count": 0});
                let mut attempt = 1;
                loop {
                    match self.call(reqwest::Method::POST, &path, Some(&body)).await {
                        Ok(_) => return Ok(()),
                        Err(error) if error.retryable && attempt < 10 => {
                            tokio::time::sleep(error.retry_after.unwrap_or(Duration::from_secs(attempt))).await;
                            attempt += 1;
                        }
                        Err(error) => return Err(error.message),
                    }
                }
            })
            .await
            .clone()
            .inspect_err(|e| tracing::error!(error = %e, "Failed to override admin account ratelimit"))
    }

    async fn admin_call(&self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        self.lift_rate_limit().await?;
        self.call(method, path, body).await.map_err(|error| error.message)
    }

    /// The space every area room belongs to (`#current-visited-room:<domain>`), found or created once.
    async fn folder(&self) -> Result<String, String> {
        self.folder
            .get_or_try_init(|| async {
                let alias = format!("_matrix/client/r0/directory/room/%23{FOLDER}:{}", self.domain);
                let lookup = || self.call(reqwest::Method::GET, &alias, None);
                let v = match lookup().await {
                    Ok(found) => found,
                    Err(error) if error.status == Some(404) => {
                        let body = json!({"visibility": "public", "room_alias_name": FOLDER, "name": FOLDER,
                            "creation_content": {"type": "m.space"}});
                        match self.call(reqwest::Method::POST, "_matrix/client/r0/createRoom", Some(&body)).await {
                            Ok(created) => created,
                            // Another server may have registered the alias between lookup and creation.
                            Err(error) if matches!(error.status, Some(400 | 409)) => {
                                lookup().await.map_err(|_| error.message)?
                            }
                            Err(error) => return Err(error.message),
                        }
                    }
                    Err(error) => return Err(error.message),
                };
                v["room_id"].as_str().map(str::to_owned).ok_or_else(|| "no room_id".to_owned())
            })
            .await
            .cloned()
    }

    /// The WAM names a room. Only the server account's current folder link confirms it.
    async fn require_area_room(&self, room: &str) -> Result<(), String> {
        let child = format!("state/m.space.child/{}?format=event", room_segment(room)?);
        self.lift_rate_limit().await?;
        let folder = self
            .folder
            .get_or_try_init(|| async {
                let alias = format!("_matrix/client/r0/directory/room/%23{FOLDER}:{}", self.domain);
                let value = self.call(reqwest::Method::GET, &alias, None).await.map_err(|error| error.message)?;
                value["room_id"].as_str().map(str::to_owned).ok_or_else(|| "no room_id".to_owned())
            })
            .await?;
        let event = self.admin_call(reqwest::Method::GET, &room_path(folder, &child)?, None).await?;
        if event["sender"] != self.admin_id()
            || !event["content"]["via"].as_array().is_some_and(|via| via.iter().any(|host| host == &self.domain))
        {
            return Err("Missing Matrix area room registration".into());
        }
        Ok(())
    }

    /// createRoomForArea: a private room, its history for those who joined, invitations for the admin only,
    /// in the areas' space.
    pub async fn create_room_for_area(&self) -> Result<String, String> {
        self.lift_rate_limit().await?;
        let folder = self.folder().await?;
        let body = json!({
            "visibility": "private",
            "initial_state": [
                {"type": "m.room.history_visibility", "content": {"history_visibility": "joined"}},
                {"type": "m.space.parent", "state_key": folder, "content": {"via": [self.domain]}},
            ],
            "power_level_content_override": {"invite": 100, "ban": 50, "kick": 50},
        });
        let v = self.admin_call(reqwest::Method::POST, "_matrix/client/r0/createRoom", Some(&body)).await?;
        let room = v["room_id"].as_str().ok_or("no room_id")?.to_owned();
        let child = room_path(&folder, &format!("state/m.space.child/{}", room_segment(&room)?))?;
        self.admin_call(reqwest::Method::PUT, &child, Some(&json!({"via": [self.domain]})))
            .await
            .map_err(|e| format!("Failed to add room : {room} to room area folder: {e}"))?;
        Ok(room)
    }

    async fn invite(&self, user: &str, room: &str) -> Result<(), InviteError> {
        let path = room_path(room, "invite").map_err(InviteError::Refused)?;
        self.lift_rate_limit().await.map_err(InviteError::Refused)?;
        let Err(error) = self.call(reqwest::Method::POST, &path, Some(&json!({"user_id": user}))).await else {
            return Ok(());
        };
        // Another tab may have joined before this invitation.
        if error.status == Some(403) && self.membership_state(room, user).await.as_deref() == Some("join") {
            return Ok(());
        }
        Err(if error.is_refusal() {
            InviteError::Refused(error.message)
        } else {
            InviteError::Unconfirmed(error.message)
        })
    }

    async fn membership_state(&self, room: &str, user: &str) -> Option<String> {
        let user = percent_encoding::utf8_percent_encode(user, percent_encoding::NON_ALPHANUMERIC);
        let path = room_path(room, &format!("state/m.room.member/{user}")).ok()?;
        self.lift_rate_limit().await.ok()?;
        match self.call(reqwest::Method::GET, &path, None).await {
            Ok(state) => state["membership"].as_str().map(str::to_owned),
            // Without a membership event the user was never in the room.
            Err(error) => (error.status == Some(404)).then(|| "leave".to_owned()),
        }
    }

    pub async fn kick(&self, user: &str, room: &str) -> Result<(), String> {
        let path = room_path(room, "kick")?;
        self.admin_call(reqwest::Method::POST, &path, Some(&json!({"reason": "kick", "user_id": user}))).await.map(drop)
    }

    pub async fn rename(&self, room: &str, name: &str) -> Result<(), String> {
        let path = room_path(room, "state/m.room.name")?;
        self.admin_call(reqwest::Method::PUT, &path, Some(&json!({"name": name}))).await.map(drop)
    }

    /// Keep the admin in the room until cleanup succeeds so a failed deletion can be retried.
    async fn remove_all_members(&self, room: &str) -> Result<(), String> {
        let members = self.admin_call(reqwest::Method::GET, &room_path(room, "members")?, None).await?;
        let admin = self.admin_id();
        let events = members["chunk"].as_array().ok_or("missing Matrix membership list")?;
        let mut kicks = futures_util::stream::FuturesUnordered::new();
        for event in events {
            let user = event["state_key"].as_str().ok_or("missing Matrix member ID")?;
            let membership = event["content"]["membership"].as_str().ok_or("missing Matrix membership")?;
            if user != admin && matches!(membership, "join" | "invite" | "knock") {
                kicks.push(self.kick_for_cleanup(user, room));
            }
        }
        use futures_util::StreamExt;
        let mut result = Ok(());
        while let Some(kick) = kicks.next().await {
            result = result.and(kick);
        }
        result?;
        self.kick_for_cleanup(&admin, room).await
    }

    async fn kick_for_cleanup(&self, user: &str, room: &str) -> Result<(), String> {
        let _slot = self.cleanup_slots.acquire().await.expect("cleanup semaphore is never closed");
        self.kick(user, room).await
    }
}

/// The mapStorageToken middleware: `authorization` must be MAP_STORAGE_API_TOKEN, as it is.
fn refused(state: &crate::AppState, headers: &axum::http::HeaderMap) -> Option<axum::response::Response> {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    let Some(expected) = state.config.raw.get("MAP_STORAGE_API_TOKEN").filter(|t| !t.is_empty()) else {
        return Some((StatusCode::UNAUTHORIZED, "No token configured!").into_response());
    };
    if headers.get(axum::http::header::AUTHORIZATION).and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
        tracing::error!("map-storage call to /roomArea refused: incorrect token");
        return Some((StatusCode::UNAUTHORIZED, "Incorrect token").into_response());
    }
    None
}

/// What `/roomArea` does with a property (MatrixRoomAreaController): POST creates the area's room and puts its id
/// in the property's server data (201 and the property), PATCH renames it (200), DELETE empties it (204).
pub async fn room_area_change(
    state: &crate::AppState,
    method: &axum::http::Method,
    body: &Value,
) -> (axum::http::StatusCode, Option<Value>, &'static str) {
    use axum::http::{Method, StatusCode};
    let Some(mut property) = matrix_room_property(body) else {
        let message = if *method == Method::POST { "Invalid Request Body" } else { "Invalid request body" };
        return (StatusCode::BAD_REQUEST, None, message);
    };
    let failed = |e: String| {
        tracing::error!(error = %e, "/roomArea failed");
        (StatusCode::INTERNAL_SERVER_ERROR, None, "Internal Server Error")
    };
    if *method == Method::POST {
        let Some(matrix) = &state.matrix else { return failed("Matrix is not configured".into()) };
        return match matrix.create_room_for_area().await {
            Ok(id) => {
                property["serverData"] = json!({"matrixRoomId": id});
                (StatusCode::CREATED, Some(property), "")
            }
            Err(e) => failed(e),
        };
    }
    if let Some(room) = property["serverData"]["matrixRoomId"].as_str().filter(|id| !id.is_empty()) {
        let Some(matrix) = &state.matrix else { return failed("Matrix is not configured".into()) };
        if let Err(error) = matrix.require_area_room(room).await {
            return failed(error);
        }
        let result = if *method == Method::PATCH {
            matrix.rename(room, property["displayName"].as_str().unwrap_or_default()).await
        } else {
            matrix.delete_room(room).await
        };
        if let Err(error) = result {
            return failed(error);
        }
    }
    if *method == Method::PATCH {
        (StatusCode::OK, None, "Room name updated successfully")
    } else {
        (StatusCode::NO_CONTENT, None, "")
    }
}

async fn room_area(
    axum::extract::State(state): axum::extract::State<crate::AppState>,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    crate::request_body::Posted(body): crate::request_body::Posted,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if let Some(r) = refused(&state, &headers) {
        return r;
    }
    match room_area_change(&state, &method, &body).await {
        (status, Some(property), _) => (status, axum::Json(property)).into_response(),
        (status, None, text) => (status, text).into_response(),
    }
}

pub fn routes() -> axum::Router<crate::AppState> {
    axum::Router::new().route("/roomArea", axum::routing::post(room_area).patch(room_area).delete(room_area))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
    async fn invalidation_preserves_another_servers_newer_synapse_token() {
        let port = std::env::var("WA_TEST_REDIS_PORT").unwrap();
        let domain = uuid::Uuid::new_v4().to_string();
        let vars = [
            ("SECRET_KEY", "test"),
            ("MATRIX_API_URI", "http://127.0.0.1"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_DOMAIN", &domain),
            ("MATRIX_ADMIN_PASSWORD", "fixture"),
            ("REDIS_HOST", "127.0.0.1"),
            ("REDIS_PORT", &port),
        ];
        let config = Config::load(crate::config::Env::new(
            vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
        ))
        .unwrap();
        let matrix = Matrix::from_config(&config, reqwest::Client::new()).unwrap();
        let mut other = crate::redis_store::connect(&config, None).unwrap();
        let key = redis_key(&domain, "admin");
        other.set::<_, _, ()>(&key, "old").await.unwrap();
        assert_eq!(matrix.access_token().await.unwrap(), "old");
        other.set::<_, _, ()>(&key, "new").await.unwrap();
        matrix.invalidate("old").await;
        assert_eq!(matrix.access_token().await.unwrap(), "new");
        matrix.invalidate("new").await;
        assert!(!other.exists::<_, bool>(&key).await.unwrap());
    }

    #[test]
    fn synapse_delay_prefers_body_milliseconds_then_header_seconds() {
        assert_eq!(retry_delay(&json!({"retry_after_ms":125}), Some("2")), Some(Duration::from_millis(125)));
        assert_eq!(retry_delay(&json!({"retry_after_ms":-1}), Some("2")), Some(Duration::from_secs(2)));
        assert_eq!(retry_delay(&Value::Null, Some("0.5")), Some(Duration::from_millis(500)));
        assert_eq!(retry_delay(&Value::Null, Some("NaN")), None);
        assert_eq!(retry_delay(&json!({"retry_after_ms":"5"}), None), None);
    }

    #[tokio::test]
    async fn password_login_preserves_synapse_failures_during_admin_setup() {
        use axum::http::{StatusCode, header::RETRY_AFTER};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        let router = axum::Router::new()
            .route(
                "/_matrix/client/r0/login",
                axum::routing::post(move || {
                    let attempt = count.fetch_add(1, Ordering::Relaxed);
                    async move {
                        let (status, body) = match attempt {
                            0 => (StatusCode::FORBIDDEN, json!({"errcode": "M_FORBIDDEN"})),
                            1 => (StatusCode::SERVICE_UNAVAILABLE, json!({})),
                            2 => (StatusCode::TOO_MANY_REQUESTS, json!({"retry_after_ms": 125})),
                            3 => (StatusCode::TOO_MANY_REQUESTS, json!({"retry_after_ms": 0})),
                            _ => (StatusCode::OK, json!({"access_token": "fixture"})),
                        };
                        (status, [(RETRY_AFTER, "60")], axum::Json(body))
                    }
                }),
            )
            .route(
                "/_synapse/admin/v1/users/@admin:d/override_ratelimit",
                axum::routing::post(|| async { axum::Json(json!({})) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let uri = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let vars = [
            ("SECRET_KEY", "test"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_ADMIN_PASSWORD", "fixture"),
            ("MATRIX_DOMAIN", "d"),
            ("MATRIX_API_URI", uri.as_str()),
        ];
        let config = Config::load(crate::config::Env::new(
            vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
        ))
        .unwrap();
        let matrix = Matrix::from_config(&config, reqwest::Client::new()).unwrap();
        let setup = || tokio::time::timeout(Duration::from_secs(5), matrix.lift_rate_limit());
        assert!(setup().await.unwrap().unwrap_err().contains("403"));
        assert_eq!(attempts.load(Ordering::Relaxed), 1);
        for expected in [Duration::from_secs(60), Duration::from_millis(125)] {
            let error = matrix.access_token().await.unwrap_err();
            assert!(error.retryable);
            assert_eq!(error.retry_after, Some(expected));
        }
        setup().await.unwrap().unwrap();
        assert_eq!(attempts.load(Ordering::Relaxed), 5);
        assert_eq!(matrix.access_token().await.unwrap(), "fixture");
    }

    pub(super) async fn configured_matrix(router: axum::Router) -> Arc<Matrix> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let uri = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let vars = [
            ("SECRET_KEY", "test"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_ADMIN_ACCESS_TOKEN", "test"),
            ("MATRIX_DOMAIN", "d"),
            ("MATRIX_API_URI", uri.as_str()),
        ];
        let config = Config::load(crate::config::Env::new(
            vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
        ))
        .unwrap();
        Matrix::from_config(&config, reqwest::Client::new()).unwrap()
    }

    #[tokio::test]
    async fn folder_creation_requires_a_missing_alias_and_recovers_from_a_race() {
        use axum::http::StatusCode;
        use std::sync::atomic::{AtomicUsize, Ordering};
        for conflict in [StatusCode::BAD_REQUEST, StatusCode::CONFLICT] {
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let matrix = configured_matrix(axum::Router::new().fallback(move |uri: axum::http::Uri| {
                let step = count.fetch_add(1, Ordering::Relaxed);
                async move {
                    let (status, body) = match (step, uri.path().ends_with("/createRoom")) {
                        (0, false) => (StatusCode::SERVICE_UNAVAILABLE, json!({})),
                        (1, false) => (StatusCode::NOT_FOUND, json!({"errcode":"M_NOT_FOUND"})),
                        (2, true) => (conflict, json!({"errcode":"M_ROOM_IN_USE"})),
                        (3, false) => (StatusCode::OK, json!({"room_id":"!winner:d"})),
                        _ => (StatusCode::BAD_REQUEST, json!({})),
                    };
                    (status, axum::Json(body))
                }
            }))
            .await;
            assert!(matrix.folder().await.unwrap_err().contains("503"));
            assert_eq!(calls.load(Ordering::Relaxed), 1);
            assert_eq!(matrix.folder().await.unwrap(), "!winner:d");
            assert_eq!(matrix.folder().await.unwrap(), "!winner:d");
            assert_eq!(calls.load(Ordering::Relaxed), 4);
        }
    }

    #[tokio::test]
    async fn room_requests_address_exactly_one_room() {
        let requests = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
        let log = requests.clone();
        let matrix = configured_matrix(axum::Router::new().fallback(move |uri: axum::http::Uri| {
            log.lock().push(uri.to_string());
            async { axum::Json(json!({"users":{"@u:d":50},"chunk":[]})) }
        }))
        .await;
        matrix.lift_rate_limit().await.unwrap();
        requests.lock().clear();

        let long = format!("!{}", "a".repeat(255));
        for room in [
            "",
            "!",
            "area:d",
            "#alias:d",
            "..",
            "../x",
            "!r:d/ban?x=",
            "!r:d/../x",
            "!r:d\\x",
            "!r:d?x",
            "!r:d#x",
            "!r:d%2Fx",
            "!r\n:d",
            &long,
        ] {
            assert!(matrix.invite("@u:d", room).await.is_err(), "{room}");
            assert!(matrix.kick("@u:d", room).await.is_err(), "{room}");
            assert!(matrix.rename(room, "Hall").await.is_err(), "{room}");
            assert!(matrix.delete_room(room).await.is_err(), "{room}");
            assert_eq!(matrix.membership_state(room, "@u:d").await, None, "{room}");
        }
        assert_eq!(*requests.lock(), Vec::<String>::new());

        // Since room version 12 an ID is a hash without a server name.
        for (room, segment) in [
            ("!area:d", "!area:d"),
            ("!area:[::1]:8448", "!area:%5B::1%5D:8448"),
            ("!31hneApxJ_1o-63DmFrpeqnkFfWppnzWso1JvH3ogLM", "!31hneApxJ_1o-63DmFrpeqnkFfWppnzWso1JvH3ogLM"),
            ("!caf\u{e9} 1:d", "!caf%C3%A9%201:d"),
        ] {
            matrix.invite("@u:d", room).await.unwrap();
            matrix.kick("@u:d", room).await.unwrap();
            assert_eq!(
                std::mem::take(&mut *requests.lock()),
                ["invite", "kick"].map(|action| format!("/_matrix/client/r0/rooms/{segment}/{action}"))
            );
        }
    }

    #[tokio::test]
    async fn concurrent_setup_shares_failure_and_allows_a_later_retry() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        let matrix =
            configured_matrix(
                axum::Router::new().fallback(move || {
                    let attempt = count.fetch_add(1, Ordering::Relaxed);
                    async move {
                        if attempt == 0 { axum::http::StatusCode::UNAUTHORIZED } else { axum::http::StatusCode::OK }
                    }
                }),
            )
            .await;
        let (first, second) = tokio::join!(matrix.lift_rate_limit(), matrix.lift_rate_limit());
        assert!(first.unwrap_err().contains("401"));
        assert!(second.unwrap_err().contains("401"));
        assert_eq!(attempts.load(Ordering::Relaxed), 1);
        matrix.lift_rate_limit().await.unwrap();
        matrix.lift_rate_limit().await.unwrap();
        assert_eq!(attempts.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn concurrent_deletions_share_the_kick_limit() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let total = Arc::new(AtomicUsize::new(0));
        let counters = (active, peak.clone(), total.clone());
        let matrix = configured_matrix(axum::Router::new().fallback(move |uri: axum::http::Uri| {
            let (active, peak, total) = counters.clone();
            async move {
                if uri.path().ends_with("/members") {
                    let members: Vec<_> = (0..20)
                        .map(|n| json!({"state_key":format!("@{n}:d"),"content":{"membership":"invite"}}))
                        .collect();
                    return axum::Json(json!({"chunk":members}));
                }
                if uri.path().ends_with("/kick") {
                    total.fetch_add(1, SeqCst);
                    peak.fetch_max(active.fetch_add(1, SeqCst) + 1, SeqCst);
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    active.fetch_sub(1, SeqCst);
                }
                axum::Json(json!({}))
            }
        }))
        .await;
        let (a, b) = tokio::join!(matrix.delete_room("!a:d"), matrix.delete_room("!b:d"));
        a.unwrap();
        b.unwrap();
        assert_eq!(total.load(SeqCst), 42);
        assert!(peak.load(SeqCst) <= 10);
    }

    #[tokio::test]
    async fn rate_limit_setup_stops_on_the_tenth_failure_without_an_extra_wait() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        let router = axum::Router::new().fallback(move || {
            let attempt = count.fetch_add(1, Ordering::Relaxed);
            async move {
                let delay = if attempt < 9 { 0 } else { 60000 };
                (axum::http::StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"retry_after_ms":delay})))
            }
        });
        let matrix = configured_matrix(router).await;
        let result = tokio::time::timeout(Duration::from_secs(3), matrix.lift_rate_limit()).await.unwrap();
        assert!(result.unwrap_err().contains("429"));
        assert_eq!(attempts.load(Ordering::Relaxed), 10);
    }

    #[test]
    fn an_area_room_property_keeps_the_keys_zod_knows() {
        let p = matrix_room_property(&json!({"id": "p1", "type": "matrixRoomPropertyData", "shouldOpenAutomatically": false,
            "displayName": "Lobby", "resourceUrl": "http://play/roomArea", "serverData": {"matrixRoomId": "!r:d", "extra": 2}, "extra": 1}))
        .unwrap();
        assert_eq!(p["serverData"], json!({"matrixRoomId": "!r:d"}));
        assert!(p.get("extra").is_none());
        assert!(
            matrix_room_property(
                &json!({"id": "p1", "type": "other", "shouldOpenAutomatically": false, "displayName": ""})
            )
            .is_none()
        );
        assert!(
            matrix_room_property(&json!({"id": "p1", "type": "matrixRoomPropertyData", "displayName": ""})).is_none()
        );
    }

    #[tokio::test]
    async fn admin_access_token_skips_login_and_does_not_retry_when_rejected() {
        use axum::extract::{OriginalUri, Request};
        use parking_lot::Mutex;

        async fn spawn_matrix(reject_calls: bool) -> (String, std::sync::Arc<Mutex<Vec<(String, Option<String>)>>>) {
            let calls = std::sync::Arc::new(Mutex::new(Vec::new()));
            let log = calls.clone();
            let app = axum::Router::new().fallback(move |OriginalUri(uri): OriginalUri, req: Request| {
                let log = log.clone();
                async move {
                    let auth = req
                        .headers()
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    let path = uri.path().to_owned();
                    log.lock().push((path.clone(), auth));
                    if path == "/_matrix/client/r0/login" {
                        return (axum::http::StatusCode::OK, axum::Json(json!({"access_token": "pw-token"})));
                    }
                    if reject_calls {
                        return (
                            axum::http::StatusCode::UNAUTHORIZED,
                            axum::Json(json!({"errcode": "M_UNKNOWN_TOKEN", "error": "Invalid token"})),
                        );
                    }
                    (axum::http::StatusCode::OK, axum::Json(json!({})))
                }
            });
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            (format!("http://{address}"), calls)
        }

        let matrix_from = |vars: &[(&str, &str)]| {
            let mut map: std::collections::HashMap<String, String> =
                vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
            map.insert("SECRET_KEY".into(), "s".into());
            let config = Config::load(crate::config::Env::new(map)).unwrap();
            Matrix::from_config(&config, reqwest::Client::new()).unwrap()
        };

        let (uri, calls) = spawn_matrix(false).await;
        let matrix = matrix_from(&[
            ("MATRIX_API_URI", &uri),
            ("MATRIX_DOMAIN", "d"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_ADMIN_PASSWORD", "pw"),
            ("MATRIX_ADMIN_ACCESS_TOKEN", "configured-token"),
        ]);
        matrix.kick("@u:d", "!room:d").await.unwrap();
        let seen = calls.lock().clone();
        assert!(!seen.iter().any(|(path, _)| path == "/_matrix/client/r0/login"), "{seen:?}");
        assert!(seen.iter().all(|(_, auth)| auth.as_deref() == Some("Bearer configured-token")), "{seen:?}");

        let (reject_uri, reject_calls) = spawn_matrix(true).await;
        let rejected = matrix_from(&[
            ("MATRIX_API_URI", &reject_uri),
            ("MATRIX_DOMAIN", "d"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_ADMIN_ACCESS_TOKEN", "revoked-token"),
        ]);
        let err = rejected.kick("@u:d", "!room:d").await.unwrap_err();
        assert!(err.contains("401"), "{err}");
        let seen = reject_calls.lock().clone();
        assert_eq!(seen.len(), 1, "must not retry or log in on rejected static token: {seen:?}");

        let (pw_uri, pw_calls) = spawn_matrix(false).await;
        let by_password = matrix_from(&[
            ("MATRIX_API_URI", &pw_uri),
            ("MATRIX_DOMAIN", "d"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_ADMIN_PASSWORD", "pw"),
        ]);
        by_password.kick("@u:d", "!room:d").await.unwrap();
        let seen = pw_calls.lock().clone();
        assert!(seen.iter().any(|(path, _)| path == "/_matrix/client/r0/login"), "{seen:?}");
        assert!(seen.iter().any(|(_, auth)| auth.as_deref() == Some("Bearer pw-token")), "{seen:?}");
    }

    #[tokio::test]
    async fn a_first_area_room_stops_at_a_rejected_token() {
        // createRoomForArea: the rate limit is lifted before the folder is looked up, so a refusal is not taken
        // for a missing folder and the rejected token is not sent again.
        let paths = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
        let log = paths.clone();
        let synapse = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            log.lock().push(uri.path().to_owned());
            async { (axum::http::StatusCode::UNAUTHORIZED, axum::Json(json!({"errcode": "M_UNKNOWN_TOKEN"}))) }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let uri = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, synapse).await.unwrap() });
        let vars = [
            ("SECRET_KEY", "s"),
            ("MATRIX_API_URI", uri.as_str()),
            ("MATRIX_DOMAIN", "d"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_ADMIN_ACCESS_TOKEN", "revoked-token"),
        ];
        let env = crate::config::Env::new(vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect());
        let matrix = Matrix::from_config(&Config::load(env).unwrap(), reqwest::Client::new()).unwrap();
        let err = matrix.create_room_for_area().await.unwrap_err();
        assert!(err.contains("401"), "{err}");
        assert_eq!(*paths.lock(), ["/_synapse/admin/v1/users/@admin:d/override_ratelimit"]);
    }
}
