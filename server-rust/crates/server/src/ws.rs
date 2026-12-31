//! `GET /ws/room`: the WebSocket upgrade (IoSocketController + PusherRoomSocketController).
//!
//! Shutdown and overload return HTTP 503. For application errors the browser expects
//! a successful upgrade, an explanatory message and a normal close.

use std::time::Duration;

use axum::Extension;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, RawQuery, State};
use axum::http::{HeaderMap, header};
use axum::response::Response;
use wa_proto::messages as pb;

use crate::AppState;
use crate::front::{ScalarQuery, query_pairs};
use crate::jwt;
use crate::local_admin;
use crate::logic;
use crate::progress::WriteProgress;
use crate::session::{self, Session, SessionInfo};

const MAX_MESSAGE: usize = 16 * 1024 * 1024;
const OVERLOAD_GRACE: Duration = Duration::from_secs(1);
const OVERLOAD_POLL: Duration = Duration::from_millis(10);

enum Upgrade {
    Fresh(Box<SessionInfo>),
    Resume(std::sync::Arc<Session>, u32),
    Reject(Box<pb::server_to_client_message::Message>, u32),
    Refuse(u16, &'static str),
}

fn error_screen(
    r#type: &str,
    code: &str,
    title: &str,
    subtitle: &str,
    details: String,
) -> pb::server_to_client_message::Message {
    pb::server_to_client_message::Message::ErrorScreenMessage(pb::ErrorScreenMessage {
        r#type: r#type.into(),
        code: Some(code.into()),
        title: Some(title.into()),
        subtitle: Some(subtitle.into()),
        details: Some(details),
        image: Some(String::new()),
        ..pb::ErrorScreenMessage::default()
    })
}

fn internal_error_message(details: &str) -> Box<pb::server_to_client_message::Message> {
    Box::new(error_screen(
        "error",
        "internal_error",
        "500 Internal Server Error",
        "Something wrong happened while connecting!",
        details.into(),
    ))
}

/// toErrorScreenMessage: an ErrorApiData of the admin as the front's error screen.
fn admin_error_screen(e: &serde_json::Value) -> pb::server_to_client_message::Message {
    let s = |k: &str| e[k].as_str().map(str::to_owned);
    let kind = s("type").unwrap_or_else(|| "error".into());
    let mut m = pb::ErrorScreenMessage { r#type: kind.clone(), ..pb::ErrorScreenMessage::default() };
    if ["retry", "error", "unauthorized"].contains(&kind.as_str()) {
        (m.code, m.title, m.subtitle, m.details) = (s("code"), s("title"), s("subtitle"), s("details"));
        (m.image, m.image_logo) = (s("image"), s("imageLogo"));
        if kind != "error" {
            m.button_title = s("buttonTitle");
        }
    }
    if kind == "retry" {
        m.can_retry_manual = e["canRetryManual"].as_bool();
        m.time_to_retry = e["timeToRetry"].as_i64().map(|t| t as i32);
    }
    if kind == "redirect" {
        m.url_to_redirect = s("urlToRedirect");
    }
    pb::server_to_client_message::Message::ErrorScreenMessage(m)
}

fn texture_of(v: &serde_json::Value) -> Option<wa_core::user::Texture> {
    Some(wa_core::user::Texture { id: v["id"].as_str()?.to_owned(), url: v["url"].as_str()?.to_owned() })
}

/// ApplicationDefinitionInterface as the front's ApplicationMessage.
pub fn application_of(a: &serde_json::Value) -> pb::ApplicationMessage {
    let s = |k: &str| a[k].as_str().map(str::to_owned);
    let b = |k: &str| a[k].as_bool();
    pb::ApplicationMessage {
        name: s("name").unwrap_or_default(),
        script: s("script"),
        doc: s("doc"),
        description: s("description"),
        image: s("image"),
        enabled: b("enabled"),
        regex_url: s("regexUrl"),
        target_url: s("targetUrl"),
        default: b("default"),
        force_new_tab: b("forceNewTab"),
        allow_api: b("allowAPI"),
        policy: s("policy"),
        image_logo: s("imageLogo"),
    }
}

async fn prepare(state: &AppState, query: Option<&str>, token: &str, headers: &HeaderMap) -> Upgrade {
    let pairs = query_pairs(query);
    let get = |k: &str| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    let parsed_resume_nonce =
        get("lastReceivedNonce").filter(|v| !v.is_empty()).map(|raw| reconnect_nonce(&raw).ok_or(()));
    // Numbered after the frames the client already has: a uint32, as protobufjs wraps it.
    let reject_nonce = match &parsed_resume_nonce {
        Some(Ok(last)) => ((last + 1.0) % 4_294_967_296.0) as u32,
        _ => 1,
    };

    let mut fields = ScalarQuery::new(&pairs);
    let room_id = fields.required("roomId");
    // characterTextureIds is intentionally repeatable for layered avatars.
    fields.optional("companionTextureId");
    fields.optional("lastCommandId");
    for key in ["version", "chatID", "roomName", "cameraState", "microphoneState"] {
        fields.required(key);
    }
    fields.nonempty("tabId");
    let connection_id = fields.optional("connectionId").filter(|c| !c.is_empty());
    if let Err(errors) = fields.finish() {
        return Upgrade::Reject(
            Box::new(error_screen(
                "error",
                "WS_BAD_REQUEST",
                "400 Bad Request",
                "Something wrong happened while connecting!",
                errors.join("\n"),
            )),
            reject_nonce,
        );
    }

    let resume_nonce = match parsed_resume_nonce {
        Some(Ok(last)) => Some(last),
        Some(Err(_)) => {
            let raw = get("lastReceivedNonce").unwrap_or_default();
            return Upgrade::Reject(
                internal_error_message(&format!(
                    "Parameter lastReceivedNonce: Expected nonnegative integer, received {raw}"
                )),
                1,
            );
        }
        None => None,
    };

    let retained =
        || connection_id.and_then(|c| state.sessions.get(c).map(|s| s.clone())).filter(|s| !s.is_disconnecting());
    // A transport resume without the checks: onto a retained session, for the same token and room.
    if let Some(last) = resume_nonce
        && let Some(s) = retained()
        && s.info.token == token
        && s.info.room_id == room_id
    {
        return Upgrade::Resume(s, last as u32);
    }

    match prepare_fresh(state, &pairs, room_id, connection_id, token, headers).await {
        Err(message) => Upgrade::Reject(message, reject_nonce),
        Ok(info) => match resume_nonce {
            None => Upgrade::Fresh(info),
            // Run version/auth/admin checks before refusing an unretained resume so a resumed client hits NEW_VERSION
            // or access errors rather than a silent 1008 close (PusherRoomSocketController #7169). As the pusher's
            // open() and replaceSocket(), a renewed token may resume the same user in the same room.
            Some(last) => match retained().filter(|s| s.info.user_uuid == info.user_uuid) {
                None => Upgrade::Refuse(1008, "Cannot replace socket: previous connection not retained"),
                Some(s) if s.info.room_id != info.room_id => {
                    Upgrade::Refuse(1008, "Cannot replace socket: room mismatch")
                }
                Some(s) => Upgrade::Resume(s, last as u32),
            },
        },
    }
}

/// lastReceivedNonce as the pusher's parseReconnectNonce accepts it: a decimal string whose `Number()` is a
/// nonnegative integer ("13.0" and "1e3" included). Not the hexadecimal, octal and binary forms of `Number()`.
fn reconnect_nonce(raw: &str) -> Option<f64> {
    let n = raw.trim().parse::<f64>().ok()?;
    (n.is_finite() && n >= 0.0 && n.fract() == 0.0).then_some(n)
}

async fn prepare_fresh(
    state: &AppState,
    pairs: &[(String, String)],
    room_id: &str,
    connection_id: Option<&str>,
    token: &str,
    headers: &HeaderMap,
) -> Result<Box<SessionInfo>, Box<pb::server_to_client_message::Message>> {
    use pb::server_to_client_message::Message as M;
    let get = |k: &str| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());

    let version = get("version").unwrap_or_default();
    if let Some(expected) = state.front.api_version()
        && expected != version
    {
        return Err(Box::new(M::ErrorScreenMessage(pb::ErrorScreenMessage {
            r#type: "retry".into(),
            code: Some("NEW_VERSION".into()),
            title: Some("Please refresh".into()),
            subtitle: Some("New version available".into()),
            details: Some("A new version of WorkAdventure is available. Please refresh your window".into()),
            image: Some("/resources/icons/new_version.png".into()),
            image_logo: Some("/static/images/logo.png".into()),
            can_retry_manual: Some(true),
            button_title: Some("Refresh".into()),
            time_to_retry: Some(999_999),
            url_to_redirect: None,
        })));
    }

    let claims = if token.is_empty() {
        if state.config.disable_anonymous {
            return Err(internal_error_message("Expecting token"));
        }
        jwt::Claims::default()
    } else {
        match jwt::verify(&state.config.secret_key, token) {
            Ok(c) => c,
            Err(_) => return Err(Box::new(M::TokenExpiredMessage(pb::TokenExpiredMessage {}))),
        }
    };

    let is_logged = jwt::is_logged(claims.access_token.as_deref());
    let texture_ids: Vec<String> =
        pairs.iter().filter(|(k, _)| k == "characterTextureIds").map(|(_, v)| v.clone()).collect();
    let ip_address = crate::http::first_hop(headers, "x-forwarded-for").unwrap_or_default().to_owned();
    if let Some(admin) = &state.admin {
        // A3: the admin says who this is, what they wear and what they may do (bans and full worlds included).
        let companion_id = get("companionTextureId");
        let chat_id = get("chatID").filter(|c| !c.is_empty());
        let locale = headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
        let access = admin
            .room_access(crate::admin_api::RoomAccess {
                user_identifier: &claims.identifier,
                play_uri: room_id,
                ip_address: &ip_address,
                character_texture_ids: &texture_ids,
                companion_texture_id: companion_id.as_deref(),
                access_token: claims.access_token.as_deref(),
                chat_id: chat_id.as_deref(),
                locale,
            })
            .await;
        if access["status"] != "ok" {
            return Err(Box::new(admin_error_screen(&access)));
        }
        if access["isCharacterTexturesValid"] == false {
            return Err(Box::new(M::InvalidCharacterTextureMessage(pb::InvalidCharacterTextureMessage {
                message: "Invalid character textures".into(),
            })));
        }
        if access["isCompanionTextureValid"] == false {
            return Err(Box::new(M::InvalidCompanionTextureMessage(pb::InvalidCompanionTextureMessage {
                message: "Invalid companion texture".into(),
            })));
        }
        let strs = |k: &str| -> Vec<String> {
            access[k].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
        };
        return Ok(Box::new(SessionInfo {
            world: access["world"].as_str().unwrap_or_default().to_owned(),
            can_edit: access["canEdit"].as_bool().unwrap_or(false),
            can_record: access["canRecord"].as_bool().unwrap_or(false),
            analytics_enabled: access["analyticsEventsEnabled"].as_bool().unwrap_or(true),
            room_id: room_id.to_owned(),
            token: token.to_owned(),
            catalog_identifier: (!token.is_empty()).then_some(claims.identifier),
            user_uuid: access["userUuid"].as_str().unwrap_or_default().to_owned(),
            is_logged,
            ip_address,
            tags: strs("tags"),
            initial_textures: access["characterTextures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(texture_of)
                .collect(),
            companion: texture_of(&access["companionTexture"]),
            visit_card_url: access["visitCardUrl"].as_str().map(str::to_owned),
            // The Admin profile may still refer to an earlier Matrix login.
            chat_id,
            room_name: get("roomName").filter(|r| !r.is_empty()),
            tab_id: get("tabId").unwrap_or_default(),
            connection_id: connection_id.map(str::to_owned),
            last_command_id: get("lastCommandId").filter(|c| !c.is_empty()),
            applications: access["applications"].as_array().into_iter().flatten().map(application_of).collect(),
            user_room_token: access["userRoomToken"].as_str().unwrap_or_default().to_owned(),
            activated_invite_user: access["activatedInviteUser"].as_bool().unwrap_or(true),
        }));
    }
    let Some(textures) = local_admin::resolve_textures(&texture_ids) else {
        return Err(Box::new(M::InvalidCharacterTextureMessage(pb::InvalidCharacterTextureMessage {
            message: "Invalid character textures".into(),
        })));
    };
    let companion = match get("companionTextureId").filter(|c| !c.is_empty()) {
        None => None,
        Some(id) => match local_admin::resolve_companion(&id) {
            Some(t) => Some(t),
            None => {
                return Err(Box::new(M::InvalidCompanionTextureMessage(pb::InvalidCompanionTextureMessage {
                    message: "Invalid companion texture".into(),
                })));
            }
        },
    };
    let Some(world) = local_admin::world_of(room_id) else {
        return Err(internal_error_message("User cannot access this world"));
    };
    let tags = claims.tags.clone().unwrap_or_default();
    Ok(Box::new(SessionInfo {
        can_record: local_admin::can_record(&state.config, is_logged),
        analytics_enabled: false,
        activated_invite_user: true,
        user_room_token: String::new(),
        can_edit: local_admin::can_edit(&state.config, room_id, &claims.identifier, &tags),
        room_id: room_id.to_owned(),
        world,
        token: token.to_owned(),
        catalog_identifier: None,
        user_uuid: claims.identifier,
        is_logged,
        ip_address,
        tags,
        initial_textures: textures,
        companion,
        visit_card_url: None,
        chat_id: get("chatID").filter(|c| !c.is_empty()),
        room_name: get("roomName").filter(|r| !r.is_empty()),
        tab_id: get("tabId").unwrap_or_default(),
        connection_id: connection_id.map(str::to_owned),
        last_command_id: get("lastCommandId").filter(|c| !c.is_empty()),
        applications: local_admin::applications(&state.config),
    }))
}

/// Outbound frames beyond the memory budget: the clients do not take what the rooms produce. The resume cache
/// is no such signal. It evicts to stay within its budget, so a busy server keeps it full.
fn overloaded(state: &AppState) -> bool {
    state.budgets.outboxes.utilization() >= 0.95
}

/// A join snapshot or a broadcast can fill the budget until the writers take it, milliseconds later.
/// Only a backlog that outlasts OVERLOAD_GRACE is an overload.
async fn stays_overloaded(state: &AppState) -> bool {
    tokio::time::timeout(OVERLOAD_GRACE, async {
        while overloaded(state) {
            tokio::time::sleep(OVERLOAD_POLL).await;
        }
    })
    .await
    .is_err()
}

pub(crate) fn unavailable() -> Response {
    let refusal = (axum::http::StatusCode::SERVICE_UNAVAILABLE, [(header::RETRY_AFTER, "5")]);
    crate::observability::intentional_refusal(refusal)
}

fn retained_candidate(state: &AppState, query: Option<&str>) -> bool {
    let pairs = query_pairs(query);
    pairs.iter().any(|(key, value)| key == "lastReceivedNonce" && !value.is_empty() && reconnect_nonce(value).is_some())
        && pairs.iter().any(|(key, id)| key == "connectionId" && state.sessions.contains_key(id))
}

pub async fn ws_room(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
    connection: Option<Extension<ConnectInfo<WriteProgress>>>,
) -> Response {
    if *state.shutdown.borrow() {
        return unavailable();
    }
    // Reserve before authorization so simultaneous upgrades cannot claim the same slot.
    let slot = state.room_slots.clone().try_acquire_owned().ok();
    if !retained_candidate(&state, query.as_deref()) && (slot.is_none() || stays_overloaded(&state).await) {
        return unavailable();
    }
    // The token travels as the sub-protocol and must be echoed, or the browser fails the handshake.
    let token = headers.get(header::SEC_WEBSOCKET_PROTOCOL).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let mut ws = ws.max_message_size(MAX_MESSAGE).max_frame_size(MAX_MESSAGE);
    if !token.is_empty() {
        ws = ws.protocols([token.clone()]);
    }
    let upgrade = prepare(&state, query.as_deref(), &token, &headers).await;
    // Only a verified resume can reuse the retained session's slot under pressure.
    if !matches!(upgrade, Upgrade::Resume(..)) && (slot.is_none() || stays_overloaded(&state).await) {
        return unavailable();
    }
    // Shutdown may have started while authorization waited on the Admin API or the queues drained.
    if *state.shutdown.borrow() {
        return unavailable();
    }
    let progress = connection.map(|Extension(ConnectInfo(progress))| progress).unwrap_or_default();
    match upgrade {
        Upgrade::Fresh(info) => ws.on_upgrade(move |socket| async move {
            let _slot = slot;
            let parts = Session::start(
                *info,
                socket,
                progress,
                state.config.socket_idle_timer,
                crate::resume::ResumeLimits {
                    retention: state.config.client_disconnection_retention,
                    max_frames: state.config.resume_store_max_messages,
                    max_bytes: state.config.resume_store_max_bytes,
                },
                state.config.batch,
                &state.budgets,
            );
            logic::run(parts, state).await;
        }),
        Upgrade::Resume(session, last) => ws.on_upgrade(move |socket| async move {
            if *state.shutdown.borrow() {
                return session::refuse(socket, 1001, "Server shutting down").await;
            }
            if !session.resume(socket, progress, last).await {
                tracing::info!(user = %session.info.user_uuid, "transport resume refused");
            }
        }),
        Upgrade::Reject(message, nonce) => ws.on_upgrade(move |socket| session::reject(socket, *message, nonce)),
        Upgrade::Refuse(code, reason) => ws.on_upgrade(move |socket| session::refuse(socket, code, reason)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Env};
    use pb::server_to_client_message::Message as M;

    fn state(vars: &[(&str, &str)]) -> AppState {
        let mut all = vec![("SECRET_KEY", "s")];
        all.extend_from_slice(vars);
        AppState::new(
            Config::load(Env::new(all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())).unwrap(),
        )
    }

    const BASE: &str = "roomId=http%3A%2F%2Fplay.test%2F_%2Fglobal%2Fmaps.test%2Fm.json&version=v&chatID=&roomName=r&cameraState=true&microphoneState=true&tabId=t";

    fn screen(u: Upgrade) -> (pb::ErrorScreenMessage, u32) {
        match u {
            Upgrade::Reject(m, nonce) => match *m {
                M::ErrorScreenMessage(e) => (e, nonce),
                other => panic!("not an error screen: {other:?}"),
            },
            _ => panic!("not a rejection"),
        }
    }

    #[tokio::test]
    async fn local_login_and_recording_require_a_nonempty_access_token() {
        let mut vars = vec![
            ("LIVEKIT_RECORDING_S3_ENDPOINT", "http://127.0.0.1:9000"),
            ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "fixture"),
            ("LIVEKIT_RECORDING_S3_SECRET_KEY", "fixture"),
            ("LIVEKIT_RECORDING_S3_REGION", "us-east-1"),
            ("LIVEKIT_RECORDING_S3_BUCKET", "recordings"),
        ];
        let room = "http://play.test/_/global/maps.test/m.json";
        assert_eq!(local_admin::map_details(&state(&[]).config, room)["recording"]["buttonState"], "hidden");
        let without_livekit = state(&[vars.as_slice(), &[("PLAY_URL", "https://play.test")]].concat());
        assert_eq!(local_admin::map_details(&without_livekit.config, room)["recording"]["buttonState"], "disabled");
        vars.extend([
            ("LIVEKIT_HOST", "wss://livekit.test"),
            ("LIVEKIT_API_KEY", "fixture"),
            ("LIVEKIT_API_SECRET", "fixture"),
        ]);
        let standalone = state(&vars);
        assert_eq!(local_admin::map_details(&standalone.config, room)["recording"]["buttonState"], "disabled");
        vars.push(("PLAY_URL", "https://play.test/team"));
        let configured = state(&vars);
        assert_eq!(local_admin::map_details(&configured.config, room)["recording"]["buttonState"], "enabled");
        for (access_token, logged) in [(None, false), (Some(""), false), (Some("fixture"), true)] {
            let token = jwt::create(
                "s",
                jwt::Claims {
                    identifier: "alice".into(),
                    access_token: access_token.map(str::to_owned),
                    ..Default::default()
                },
            );
            for (server, can_record) in [(&standalone, false), (&without_livekit, false), (&configured, logged)] {
                let Upgrade::Fresh(info) = prepare(server, Some(BASE), &token, &HeaderMap::new()).await else {
                    panic!("refused")
                };
                assert_eq!((info.is_logged, info.can_record), (logged, can_record));
            }
        }
    }

    #[tokio::test]
    async fn new_version_rejection_matches_the_workadventure_payload() {
        let state = state(&[("API_VERSION_HASH", "expected-version")]);
        let (error, nonce) = screen(prepare(&state, Some(BASE), "", &HeaderMap::new()).await);
        assert_eq!(nonce, 1);
        assert_eq!(error.code.as_deref(), Some("NEW_VERSION"));
        assert_eq!(error.title.as_deref(), Some("Please refresh"));
        assert_eq!(error.subtitle.as_deref(), Some("New version available"));
        assert_eq!(error.image.as_deref(), Some("/resources/icons/new_version.png"));
        assert_eq!(
            error.details.as_deref(),
            Some("A new version of WorkAdventure is available. Please refresh your window")
        );
        assert_eq!(error.can_retry_manual, Some(true));
        assert_eq!(error.button_title.as_deref(), Some("Refresh"));
        assert_eq!(error.time_to_retry, Some(999_999));
        assert_eq!(error.image_logo.as_deref(), Some("/static/images/logo.png"));

        let (resumed_error, resumed_nonce) = screen(
            prepare(&state, Some(&format!("{BASE}&lastReceivedNonce=13&connectionId=gone")), "", &HeaderMap::new())
                .await,
        );
        assert_eq!(resumed_nonce, 14);
        assert_eq!(resumed_error.code.as_deref(), Some("NEW_VERSION"));
    }

    async fn rejected_resumed_upgrade(state: AppState) -> pb::ErrorScreenMessage {
        use futures_util::StreamExt;
        use prost::Message as _;
        use tokio_tungstenite::tungstenite::{Message as WsMsg, client::IntoClientRequest};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });

        let req = format!("ws://{address}/ws/room?{BASE}&lastReceivedNonce=13&connectionId=gone")
            .into_client_request()
            .unwrap();
        let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        let wait = std::time::Duration::from_secs(5);
        let WsMsg::Binary(frame) = tokio::time::timeout(wait, ws.next()).await.unwrap().unwrap().unwrap() else {
            panic!("expected binary error frame")
        };
        let envelope = pb::PusherToFrontWebSocketMessage::decode(frame).unwrap();
        assert_eq!(envelope.nonce, 14);
        let Some(M::ErrorScreenMessage(error)) = envelope.message.and_then(|m| m.message) else {
            panic!("expected the server to refuse admission with an error screen");
        };
        let close = tokio::time::timeout(wait, ws.next()).await.unwrap().unwrap().unwrap();
        assert!(matches!(close, WsMsg::Close(Some(ref c)) if u16::from(c.code) == 1000));
        task.abort();
        error
    }

    #[tokio::test]
    async fn rejected_resumed_upgrade_sends_nonce_after_last_received_over_websocket() {
        let error = rejected_resumed_upgrade(state(&[("API_VERSION_HASH", "expected-version")])).await;
        assert_eq!(error.code.as_deref(), Some("NEW_VERSION"));
    }

    #[tokio::test]
    async fn room_access_rejects_malformed_answers_and_preserves_capacity_retries() {
        use axum::{Json, Router, routing::get};
        use serde_json::json;

        async fn with_admin(answer: serde_json::Value) -> pb::ErrorScreenMessage {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let admin = Router::new().route("/api/room/access", get(move || async move { Json(answer) }));
            let task = tokio::spawn(async move { axum::serve(listener, admin).await.unwrap() });
            let mut app = state(&[]);
            app.admin = Some(crate::admin_api::AdminApi::with(&base, "fixture", json!({}), reqwest::Client::new()));
            let error = rejected_resumed_upgrade(app).await;
            task.abort();
            error
        }

        let retry = json!({"status":"error","type":"retry","code":"WORLD_FULL","title":"Full",
            "subtitle":"","details":"Please wait","buttonTitle":"Retry","timeToRetry":30,"canRetryManual":true});
        let mut conflict = retry.clone();
        conflict["status"] = json!("ok");
        let mut incomplete = retry.clone();
        incomplete.as_object_mut().unwrap().remove("canRetryManual");
        for invalid in [conflict, incomplete] {
            let error = with_admin(invalid).await;
            assert_eq!(error.code.as_deref(), Some("ROOM_ACCESS_VALIDATION"));
        }
        let error = with_admin(retry).await;
        assert_eq!(error.r#type, "retry");
        assert_eq!(error.code.as_deref(), Some("WORLD_FULL"));
        assert_eq!(error.time_to_retry, Some(30));
        assert_eq!(error.can_retry_manual, Some(true));
        assert_eq!(error.button_title.as_deref(), Some("Retry"));
    }

    #[tokio::test]
    async fn websocket_query_only_accepts_repeated_character_layers() {
        let s = state(&[]);
        let headers = HeaderMap::new();
        let query = format!("{BASE}&characterTextureIds=male1&characterTextureIds=male2");
        let Upgrade::Fresh(info) = prepare(&s, Some(&query), "", &headers).await else { panic!("layers refused") };
        assert_eq!(info.initial_textures.len(), 2);
        for key in [
            "roomId",
            "companionTextureId",
            "lastCommandId",
            "version",
            "chatID",
            "roomName",
            "cameraState",
            "microphoneState",
            "tabId",
            "connectionId",
        ] {
            let query = format!("{BASE}&{key}=one&{key}=two");
            let (error, _) = screen(prepare(&s, Some(&query), "", &headers).await);
            assert_eq!(error.code.as_deref(), Some("WS_BAD_REQUEST"));
            assert_eq!(error.details, Some(format!("Parameter {key}: Expected string, received array")));
        }
        let query = format!("{}&companionTextureId=a&companionTextureId=b", BASE.trim_end_matches('t'));
        let (error, _) = screen(prepare(&s, Some(&query), "", &headers).await);
        assert_eq!(
            error.details.as_deref(),
            Some(
                "Parameter companionTextureId: Expected string, received array\nParameter tabId: String must contain at least 1 character(s)"
            )
        );
    }

    #[tokio::test]
    async fn an_upgrade_is_refused_for_each_reason_the_pusher_has() {
        let s = state(&[]);
        let h = HeaderMap::new();
        // Missing parameters, each named.
        let (e, nonce) = screen(prepare(&s, Some("roomId=x"), "", &h).await);
        assert_eq!(nonce, 1);
        assert_eq!(e.code.as_deref(), Some("WS_BAD_REQUEST"));
        assert!(e.details.unwrap().contains("Parameter tabId: Required"));
        // A resume: a bad nonce, then a session that is not retained.
        let (e, nonce) = screen(prepare(&s, Some(&format!("{BASE}&lastReceivedNonce=abc")), "", &h).await);
        assert_eq!(nonce, 1);
        assert!(e.details.unwrap().contains("lastReceivedNonce"));
        let r = prepare(&s, Some(&format!("{BASE}&lastReceivedNonce=3&connectionId=gone")), "", &h).await;
        assert!(matches!(r, Upgrade::Refuse(1008, _)));
        // A token that does not verify.
        let r = prepare(&s, Some(BASE), "not.a.jwt", &h).await;
        assert!(matches!(r, Upgrade::Reject(m, 1) if matches!(*m, M::TokenExpiredMessage(_))));
        let r_resumed = prepare(&s, Some(&format!("{BASE}&lastReceivedNonce=9")), "not.a.jwt", &h).await;
        assert!(matches!(r_resumed, Upgrade::Reject(m, 10) if matches!(*m, M::TokenExpiredMessage(_))));
        // lastReceivedNonce as Number() reads it; the next nonce wraps as a uint32 does on the wire.
        for (raw, next) in [("13.0", 14), ("1e3", 1001), ("4294967295", 0), ("4294967296", 1)] {
            let r =
                prepare(&s, Some(&format!("{BASE}&lastReceivedNonce={raw}&connectionId=gone")), "not.a.jwt", &h).await;
            assert!(
                matches!(r, Upgrade::Reject(ref m, n) if n == next && matches!(**m, M::TokenExpiredMessage(_))),
                "{raw}"
            );
        }
        for raw in ["1.5", "-1", "Infinity", "NaN"] {
            let (e, nonce) = screen(prepare(&s, Some(&format!("{BASE}&lastReceivedNonce={raw}")), "", &h).await);
            assert_eq!((e.code.as_deref(), nonce), (Some("internal_error"), 1), "{raw}");
        }
        // Unknown textures and companions.
        let r = prepare(&s, Some(&format!("{BASE}&characterTextureIds=nope")), "", &h).await;
        assert!(matches!(r, Upgrade::Reject(m, 1) if matches!(*m, M::InvalidCharacterTextureMessage(_))));
        let r = prepare(&s, Some(&format!("{BASE}&companionTextureId=nope")), "", &h).await;
        assert!(matches!(r, Upgrade::Reject(m, 1) if matches!(*m, M::InvalidCompanionTextureMessage(_))));
        // A room of no world.
        let r = prepare(
            &s,
            Some(&BASE.replace("http%3A%2F%2Fplay.test%2F_%2Fglobal%2Fmaps.test%2Fm.json", "nowhere")),
            "",
            &h,
        )
        .await;
        let (e, _) = screen(r);
        assert_eq!(e.code.as_deref(), Some("internal_error"));
        assert_eq!(e.details.as_deref(), Some("User cannot access this world"));
        // Anonymous players, when they are not allowed.
        let s = state(&[("DISABLE_ANONYMOUS", "true")]);
        assert_eq!(screen(prepare(&s, Some(BASE), "", &h).await).0.details.as_deref(), Some("Expecting token"));
        // And the fresh session otherwise, with the forwarded address.
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "203.0.113.7, 10.0.0.1".parse().unwrap());
        let Upgrade::Fresh(info) = prepare(&state(&[]), Some(BASE), "", &h).await else { panic!("refused") };
        assert_eq!(
            (info.ip_address.as_str(), info.tab_id.as_str(), info.world.as_str()),
            ("203.0.113.7", "t", "http://play.test")
        );
    }

    #[tokio::test]
    async fn admission_sheds_before_upgrade_and_recovers_when_capacity_returns() {
        use tokio_tungstenite::{connect_async, tungstenite::Error};
        let state = state(&[("MAX_CONNECTIONS", "1"), ("CLIENT_DISCONNECTION_RETENTION_MS", "0")]);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(axum::serve(listener, crate::router(state.clone())).into_future());
        let url = format!("ws://{address}/ws/room?{BASE}&connectionId=missing&lastReceivedNonce=0");
        let refused = || async {
            let Error::Http(response) = connect_async(&url).await.unwrap_err() else { panic!("expected HTTP refusal") };
            assert_eq!(response.status(), 503);
            assert_eq!(response.headers()["retry-after"], "5");
        };
        let budget = &state.budgets.outboxes;
        let threshold = (state.config.outbox_budget * 95).div_ceil(100);
        budget.add(threshold - 1);
        assert!(!overloaded(&state));
        budget.add(1);
        refused().await;
        budget.sub(threshold);
        let fresh = format!("ws://{address}/ws/room?{BASE}");
        let (mut first, _) = connect_async(&fresh).await.unwrap();
        refused().await;
        first.close(None).await.unwrap();
        let released = tokio::time::timeout(std::time::Duration::from_secs(5), state.room_slots.acquire())
            .await
            .expect("closing the only session must return its slot")
            .unwrap();
        drop(released);
        let (_second, response) = connect_async(&fresh).await.unwrap();
        assert_eq!(response.status(), 101);
        state.shutdown.send_replace(true);
        refused().await;
        server.abort();
    }

    /// A listening server and the URL of a fresh connection to it.
    async fn serve(state: &AppState) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, crate::router(state.clone())).into_future());
        format!("ws://{address}/ws/room?{BASE}")
    }

    #[tokio::test]
    async fn a_full_resume_cache_does_not_refuse_new_connections() {
        let state = state(&[("SERVER_RESUME_BUDGET_MB", "1")]);
        let url = serve(&state).await;
        let limits = crate::resume::ResumeLimits {
            retention: std::time::Duration::from_secs(30),
            max_frames: None,
            max_bytes: None,
        };
        let mut busy = crate::resume::ResumeStore::new(limits, state.budgets.resume.clone());
        for nonce in 1..=200 {
            busy.add(nonce, vec![0; 10 * 1024].into(), std::time::Instant::now());
        }
        assert!(!busy.can_resume_after(0, std::time::Instant::now()), "the cache must be evicting");
        let (_socket, response) = tokio_tungstenite::connect_async(url).await.expect("refused by a healthy server");
        assert_eq!(response.status(), 101);
    }

    #[tokio::test]
    async fn frames_about_to_be_written_do_not_refuse_new_connections() {
        use crate::outbox::{Frame, Limits, Outbox};
        let state = state(&[("SERVER_OUTBOX_BUDGET_MB", "1")]);
        let url = serve(&state).await;
        let peer = Outbox::new(Limits::default(), state.budgets.outboxes.clone(), state.config.batch);
        peer.push(Frame::RoomSnapshot(vec![0; 2 * 1024 * 1024].into())).unwrap();
        let writer = async {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            peer.drain()
        };
        let (joined, _) = tokio::join!(tokio_tungstenite::connect_async(url), writer);
        assert_eq!(joined.expect("refused by a healthy server").1.status(), 101);
    }

    #[tokio::test]
    async fn a_renewed_token_resumes_its_own_users_connection() {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message as WsMsg;
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;

        let state = state(&[("SERVER_MAX_CONNECTIONS", "2")]);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(axum::serve(listener, crate::router(state.clone())).into_future());
        let token = |identifier: &str, username: &str| {
            jwt::sign(
                "s",
                &serde_json::json!({"identifier": identifier, "username": username, "exp": 4_000_000_000u64}),
            )
        };
        let connect = |base: &str, query: &str, token: String| {
            let mut request =
                format!("ws://{address}/ws/room?{base}&connectionId=c{query}").into_client_request().unwrap();
            request.headers_mut().insert("sec-websocket-protocol", token.parse().unwrap());
            tokio_tungstenite::connect_async(request)
        };

        // A first transport, dropped without a close frame: its session is retained.
        let wait = std::time::Duration::from_secs(5);
        let (mut first, _) = connect(BASE, "", token("alice", "old")).await.unwrap();
        let initial = tokio::time::timeout(wait, first.next()).await.unwrap().unwrap().unwrap();
        assert!(matches!(initial, WsMsg::Binary(_)));
        let retained = state.sessions.get("c").unwrap().clone();
        drop(first);

        let ambiguous = format!("{BASE}&connectionId=c&connectionId=d&lastReceivedNonce=3");
        let (error, nonce) = screen(prepare(&state, Some(&ambiguous), &token("alice", "old"), &HeaderMap::new()).await);
        assert_eq!(nonce, 4);
        assert_eq!(error.code.as_deref(), Some("WS_BAD_REQUEST"));
        assert_eq!(error.details.as_deref(), Some("Parameter connectionId: Expected string, received array"));

        // Another user cannot take it over, even with a valid token.
        let (mut other, _) = connect(BASE, "&lastReceivedNonce=0", token("bob", "bob")).await.unwrap();
        let close = tokio::time::timeout(wait, other.next()).await.unwrap();
        assert!(matches!(close, Some(Ok(WsMsg::Close(Some(ref c)))) if u16::from(c.code) == 1008), "{close:?}");

        // A fresh authorization for another room must not inherit the retained room's subscriptions.
        let elsewhere = BASE.replace("m.json", "another.json");
        let (mut wrong_room, _) = connect(&elsewhere, "&lastReceivedNonce=0", token("alice", "renewed")).await.unwrap();
        let close = tokio::time::timeout(wait, wrong_room.next()).await.unwrap();
        assert!(
            matches!(close, Some(Ok(WsMsg::Close(Some(ref c)))) if u16::from(c.code) == 1008 && c.reason == "Cannot replace socket: room mismatch"),
            "{close:?}"
        );

        assert_eq!(state.room_slots.available_permits(), 1);
        let _last_slot = state.room_slots.clone().try_acquire_owned().unwrap();
        let error = connect(BASE, "&lastReceivedNonce=0", token("bob", "bob")).await.unwrap_err();
        assert!(matches!(error, tokio_tungstenite::tungstenite::Error::Http(ref r) if r.status() == 503));
        // The original room still replays the first frame when the client resumes from nonce zero.
        let (mut renewed, _) = connect(BASE, "&lastReceivedNonce=0", token("alice", "renewed")).await.unwrap();
        let replay = tokio::time::timeout(wait, renewed.next()).await.unwrap().unwrap().unwrap();
        assert_eq!(replay, initial);
        assert!(!retained.is_disconnecting());
        assert!(std::sync::Arc::ptr_eq(&retained, &state.sessions.get("c").unwrap()));
        server.abort();
    }

    #[test]
    fn the_admins_errors_and_applications_reach_the_front_as_the_pusher_sends_them() {
        let retry = serde_json::json!({"type": "retry", "code": "C", "title": "T", "subtitle": "S", "details": "D",
            "image": "i", "imageLogo": "l", "buttonTitle": "B", "canRetryManual": true, "timeToRetry": 5});
        let M::ErrorScreenMessage(e) = admin_error_screen(&retry) else { panic!() };
        assert_eq!(
            (e.code.as_deref(), e.button_title.as_deref(), e.time_to_retry, e.can_retry_manual),
            (Some("C"), Some("B"), Some(5), Some(true))
        );
        let M::ErrorScreenMessage(e) =
            admin_error_screen(&serde_json::json!({"type": "error", "buttonTitle": "B", "code": "X"}))
        else {
            panic!()
        };
        assert_eq!((e.code.as_deref(), e.button_title), (Some("X"), None));
        let M::ErrorScreenMessage(e) =
            admin_error_screen(&serde_json::json!({"type": "redirect", "urlToRedirect": "/u", "code": "X"}))
        else {
            panic!()
        };
        assert_eq!((e.url_to_redirect.as_deref(), e.code), (Some("/u"), None));
        let app = application_of(
            &serde_json::json!({"name": "Klaxoon", "allowAPI": true, "regexUrl": "k", "forceNewTab": false}),
        );
        assert_eq!(
            (app.name.as_str(), app.allow_api, app.regex_url.as_deref(), app.force_new_tab),
            ("Klaxoon", Some(true), Some("k"), Some(false))
        );
        assert!(texture_of(&serde_json::json!({"id": "a"})).is_none());
    }
}
