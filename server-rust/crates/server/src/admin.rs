//! What the admin calls on the pusher with ADMIN_API_TOKEN (AdminController).

use std::time::Duration;
use tokio::sync::oneshot;
use tokio::time::{Instant, timeout_at};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};

use crate::front::ScalarQuery;
use crate::moderation_peers::AdminEvent;
use crate::room_actor::RoomCmd;
use crate::space_actor::relay::{control, remote};
use crate::{
    AppState,
    request_body::{Posted, type_error},
};
use wa_proto::messages as pb;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/rooms", get(rooms))
        .route("/global/event", post(global_event))
        .route("/livekit/egress/webhook", post(egress_webhook))
        .route("/room/refresh", post(room_refresh))
        .route("/message", post(message))
        .route("/external-module/event", post(external_module_event))
        .route("/dump", get(dump))
        .route("/debug/close-space-connection", post(close_space_connection))
}

fn expected_admin_token(state: &AppState) -> Result<&str, Box<Response>> {
    state
        .config
        .raw
        .get("ADMIN_API_TOKEN")
        .filter(|t| !t.is_empty())
        .map(String::as_str)
        .ok_or_else(|| Box::new((StatusCode::UNAUTHORIZED, "No token configured!").into_response()))
}

/// The back's DebugController token: `?token=` must be ADMIN_API_TOKEN.
fn refused_query(state: &AppState, pairs: &[(String, String)]) -> Option<Response> {
    let expected = match expected_admin_token(state) {
        Ok(t) => t,
        Err(r) => return Some(*r),
    };
    let mut query = ScalarQuery::new(pairs);
    if query.required("token") != expected || query.finish().is_err() {
        return Some((StatusCode::UNAUTHORIZED, "Invalid token sent!").into_response());
    }
    None
}

const ROOM_DEADLINE: Duration = Duration::from_secs(1);

/// Waiting for capacity and receiving the answer share a single deadline across rooms.
pub(crate) async fn snapshots<C, T>(
    actors: Vec<tokio::sync::mpsc::Sender<C>>,
    deadline: Instant,
    command: fn(oneshot::Sender<T>) -> C,
) -> Vec<T> {
    let asks = actors.into_iter().map(|actor| async move {
        let (tx, rx) = oneshot::channel();
        timeout_at(deadline, actor.send(command(tx))).await.ok()?.ok()?;
        timeout_at(deadline, rx).await.ok()?.ok()
    });
    futures_util::future::join_all(asks).await.into_iter().flatten().collect()
}

/// Only expose public player identifiers and live memberships, never the backing session.
async fn dump(State(state): State<AppState>, axum::extract::RawQuery(q): axum::extract::RawQuery) -> Response {
    let pairs = crate::front::query_pairs(q.as_deref());
    if let Some(r) = refused_query(&state, &pairs) {
        return r;
    }
    let deadline = Instant::now() + ROOM_DEADLINE;
    let (rooms, spaces) =
        tokio::join!(snapshots(state.rooms.live(), deadline, RoomCmd::Users), control::members(&state, deadline));
    let complete = spaces.complete;
    let mut memberships = std::collections::HashMap::<&str, Vec<&str>>::new();
    for space in &spaces.spaces {
        for id in &space.users {
            memberships.entry(id).or_default().push(&space.key);
        }
    }
    let mut result = Vec::with_capacity(rooms.len());
    for (url, users) in rooms {
        let mut players = Vec::with_capacity(users.len());
        for user in users {
            let mut spaces = user.space_user_id.as_deref().and_then(|id| memberships.remove(id)).unwrap_or_default();
            spaces.sort_unstable();
            players.push(serde_json::json!({
                "uuid": user.uuid,
                "name": user.name,
                "spaceUserId": user.space_user_id,
                "spaces": spaces,
            }));
        }
        result.push(serde_json::json!({"roomUrl": url, "users": players, "spacesComplete": complete}));
    }
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], serde_json::Value::from(result).to_string()).into_response()
}

/// `POST /debug/close-space-connection?spaceName=&token=`: on the back, cuts the pusher's link to that space,
/// which the browser then rejoins. Retire only the named actor and keep the room sockets alive.
async fn close_space_connection(
    State(state): State<AppState>,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> Response {
    let pairs = crate::front::query_pairs(q.as_deref());
    if let Some(r) = refused_query(&state, &pairs) {
        return r;
    }
    let mut query = ScalarQuery::new(&pairs);
    let name = query.required("spaceName");
    if name.is_empty() || query.finish().is_err() {
        return (StatusCode::BAD_REQUEST, "Space name is required!").into_response();
    }
    let status =
        if remote(&state, name) { control::close(&state, name).await } else { close_local(&state, name).await };
    if status.is_success() {
        "Space connection closed".into_response()
    } else {
        (status, "Error closing space connection").into_response()
    }
}

pub(crate) async fn close_local(state: &AppState, name: &str) -> StatusCode {
    let Some(space) = state.spaces.get(name) else {
        return StatusCode::INTERNAL_SERVER_ERROR;
    };
    let (reply, closed) = oneshot::channel();
    let close = async {
        space.send(crate::space_actor::SpaceCmd::CloseConnection(reply)).await.ok()?;
        closed.await.ok()
    };
    match tokio::time::timeout(ROOM_DEADLINE, close).await {
        Ok(Some(())) => StatusCode::OK,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// The adminToken middleware: `admin-token` (deprecated) or `Authorization` must be ADMIN_API_TOKEN.
fn refused(state: &AppState, headers: &HeaderMap) -> Option<Response> {
    let expected = match expected_admin_token(state) {
        Ok(t) => t,
        Err(r) => return Some(*r),
    };
    let token = headers
        .get("admin-token")
        .filter(|value| !value.is_empty())
        .or_else(|| headers.get(header::AUTHORIZATION))
        .and_then(|v| v.to_str().ok());
    if token != Some(expected) {
        tracing::error!("admin access refused");
        return Some((StatusCode::UNAUTHORIZED, "Incorrect token").into_response());
    }
    None
}

/// `POST /global/event` `{name, data?}`: the event to every room, as if from the Room API (no sender).
async fn global_event(State(state): State<AppState>, headers: HeaderMap, Posted(body): Posted) -> Response {
    if let Some(r) = refused(&state, &headers) {
        return r;
    }
    let invalid = |error: String| (StatusCode::BAD_REQUEST, axum::Json([error])).into_response();
    if !body.is_object() {
        return invalid(type_error("", "object", &body));
    }
    let name = match body.get("name") {
        Some(serde_json::Value::String(name)) => name,
        Some(value) => return invalid(type_error("name", "string", value)),
        None => return invalid("Parameter name: Required".into()),
    };
    let event = AdminEvent::Global(pb::DispatchGlobalEventRequest {
        name: name.clone(),
        value: body.get("data").map(crate::wire::json_to),
    });
    if !event.dispatch(&state).await {
        tracing::warn!("Global event delivery was incomplete");
    }
    "ok".into_response()
}

async fn dispatch(delivery: impl Future<Output = bool>) -> Response {
    dispatch_with_failure(delivery, || {
        (StatusCode::SERVICE_UNAVAILABLE, "Replica delivery failed. Some targets may have received the command.")
            .into_response()
    })
    .await
}

/// Dropping the future cancels pending sends. Other rooms may already have accepted the command.
async fn dispatch_with_failure(delivery: impl Future<Output = bool>, failure: impl FnOnce() -> Response) -> Response {
    match tokio::time::timeout(ROOM_DEADLINE, delivery).await {
        Ok(true) => "ok".into_response(),
        Ok(false) => failure(),
        Err(_) => {
            let response = (
                StatusCode::SERVICE_UNAVAILABLE,
                "Room delivery timed out. Some targets may have received the command.",
            )
                .into_response();
            let report =
                crate::error::ErrorReport::new("RoomDeliveryTimeout", "Admin room delivery timed out", "pusher.error");
            crate::error::ApiError::new(response, report).into_response()
        }
    }
}

fn identifier(value: &serde_json::Value) -> Option<&str> {
    value.as_str().filter(|id| !id.is_empty())
}

/// `POST /room/refresh {roomId}`: the users of the room reload it.
async fn room_refresh(State(state): State<AppState>, headers: HeaderMap, Posted(body): Posted) -> Response {
    if let Some(r) = refused(&state, &headers) {
        return r;
    }
    if body.is_null() {
        return (StatusCode::BAD_REQUEST, "Invalid JSON body").into_response();
    };
    let Some(room) = identifier(&body["roomId"]) else {
        return (StatusCode::BAD_REQUEST, "Incorrect roomId parameter").into_response();
    };
    dispatch(AdminEvent::Refresh(pb::RefreshRoomPromptMessage { room_id: room.into() }).dispatch(&state)).await
}

/// `POST /message {text, type: message | capacity, targets}`: an admin message, or the world-full warning.
async fn message(State(state): State<AppState>, headers: HeaderMap, Posted(body): Posted) -> Response {
    if let Some(r) = refused(&state, &headers) {
        return r;
    }
    if body.is_null() {
        return (StatusCode::BAD_REQUEST, "Invalid JSON body").into_response();
    };
    let (Some(text), Some(kind), Some(targets)) =
        (body["text"].as_str(), body["type"].as_str(), body["targets"].as_array())
    else {
        return (StatusCode::BAD_REQUEST, "Incorrect text, type or targets parameter").into_response();
    };
    if kind != "message" && kind != "capacity" {
        return (StatusCode::BAD_REQUEST, "Incorrect type parameter").into_response();
    }
    // Validate the entire list before dispatching to any room.
    let Some(rooms) = targets.iter().map(|room| identifier(room).map(str::to_owned)).collect::<Option<_>>() else {
        return (StatusCode::BAD_REQUEST, "Incorrect targets parameter").into_response();
    };
    let targets = crate::moderation_peers::Targets::Exact(rooms);
    let message = (kind == "message").then(|| pb::SendUserMessage {
        r#type: kind.into(),
        message: text.into(),
        ..Default::default()
    });
    dispatch(crate::moderation_peers::announce(&state, &targets, message.as_ref())).await
}

/// `POST /external-module/event {data: {roomId, moduleId, recipientUuid, message}}`: to one user of a room.
async fn external_module_event(State(state): State<AppState>, headers: HeaderMap, Posted(body): Posted) -> Response {
    if let Some(r) = refused(&state, &headers) {
        return r;
    }
    if body.is_null() {
        return (StatusCode::BAD_REQUEST, "Invalid JSON body").into_response();
    };
    let d = &body["data"];
    let (Some(room), Some(module), Some(recipient)) =
        (identifier(&d["roomId"]), identifier(&d["moduleId"]), identifier(&d["recipientUuid"]))
    else {
        return (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({"cause": "Incorrect parameters"})))
            .into_response();
    };
    // AdminController accepts JS objects, including arrays and explicit null.
    // A missing field is distinct from a protobuf Value carrying null.
    let Some(payload) = d.get("message").filter(|v| v.is_object() || v.is_array() || v.is_null()) else {
        return (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({"cause": "Incorrect message parameter"})))
            .into_response();
    };
    let message = wa_proto::messages::ExternalModuleMessage {
        module_id: module.to_owned(),
        recipient_uuid: Some(recipient.to_owned()),
        room_id: Some(room.to_owned()),
        message: Some(crate::wire::json_to(payload)),
    };
    dispatch_with_failure(AdminEvent::External(message).dispatch(&state), || {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({"cause":"External module delivery incomplete"})),
        )
            .into_response()
    })
    .await
}

/// Verify delayed webhooks against the credentials retained when the recording started.
fn egress_after_space_teardown(state: &AppState, space: &str, session_id: &str, auth: &str, body: &[u8]) -> StatusCode {
    crate::space_actor::recording_webhook(state, space, session_id, auth, body).err().unwrap_or(StatusCode::NO_CONTENT)
}

async fn egress_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
    body: axum::body::Body,
) -> Response {
    let body = match crate::request_body::webhook_bytes(&headers, body).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let pairs = crate::front::query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let space = query.nonempty("space");
    let session_id = query.nonempty("recordingSessionId");
    if let Err(errors) = query.finish() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    let Some(body) = body else {
        return (StatusCode::BAD_REQUEST, "Invalid request body").into_response();
    };
    if body.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing webhook body").into_response();
    }
    let auth = headers
        .get(header::AUTHORIZATION)
        .or_else(|| headers.get("authorize"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    tracing::info!(%space, %session_id, "egress webhook");
    if remote(&state, space) {
        return control::webhook(&state, space, session_id, auth, body).await.into_response();
    }
    egress_local(&state, space, session_id, auth, body).await.into_response()
}

pub(crate) async fn egress_local(
    state: &AppState,
    space: &str,
    session_id: &str,
    auth: String,
    body: axum::body::Bytes,
) -> StatusCode {
    // The space checks it, with the credentials it records with (the admin's, per world, or the server's).
    let Some(actor) = state.spaces.get(space) else {
        return egress_after_space_teardown(state, space, session_id, &auth, &body);
    };
    let (reply, answer) = tokio::sync::oneshot::channel();
    let cmd = crate::space_actor::SpaceCmd::Egress {
        session_id: session_id.to_owned(),
        auth: auth.clone(),
        body: body.clone(),
        reply,
    };
    if actor.send(cmd).await.is_err() {
        return egress_after_space_teardown(state, space, session_id, &auth, &body);
    }
    match answer.await {
        Ok(status) => status,
        Err(_) => egress_after_space_teardown(state, space, session_id, &auth, &body),
    }
}

/// `GET /rooms`: `{roomUrl: users}` for every room; a room that does not answer within a second is left out.
async fn rooms(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(r) = refused(&state, &headers) {
        return r;
    }
    let (local, remote) = tokio::join!(
        snapshots(state.rooms.ready_matching(|_| true), Instant::now() + ROOM_DEADLINE, |reply| RoomCmd::Describe {
            reply
        }),
        crate::moderation_peers::remote_rooms(&state)
    );
    let mut rooms = std::collections::BTreeMap::<String, usize>::new();
    for (url, count) in local.into_iter().chain(remote) {
        *rooms.entry(url).or_default() += count;
    }
    axum::Json(rooms).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use base64::Engine;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use wa_core::space::{FilterType, MediaConfig, Space, SpaceEvent, SpaceSink, SpaceUser};

    struct SilentSink;

    impl SpaceSink for SilentSink {
        fn emit(&mut self, _: &[&str], _: SpaceEvent<'_>) {}
    }

    struct FixedClock;

    impl wa_core::room::Clock for FixedClock {
        fn now_ms(&self) -> u64 {
            1_760_000_000_000
        }
    }

    fn recording_space() -> Space {
        let mut space = Space::new("space".into(), FilterType::AllUsers, vec!["cameraState".into()], "instance".into());
        space.configure_media(MediaConfig { livekit: true, ..Default::default() }, Box::new(FixedClock));
        let mut sink = SilentSink;
        let recorder = SpaceUser {
            space_user_id: "space-user".into(),
            uuid: "recorder-uuid".into(),
            play_uri: "http://play.test/@/world/room".into(),
            camera_state: true,
            ..SpaceUser::default()
        };
        space.join(FilterType::AllUsers, recorder, &mut sink).unwrap();
        space.after_join("space-user", &mut sink);
        space.start_recording("space-user", "session-1".into(), &mut sink).unwrap();
        space
    }

    #[test]
    fn admin_receives_legacy_egress_files_only_when_the_current_list_is_empty() {
        use serde_json::json;

        let space = recording_space();
        let files = |info| {
            crate::space_actor::recording_event(space.recording_session().unwrap(), "EG_1", &info)["files"].clone()
        };
        let legacy = json!({"filename":"legacy.mp4", "size":"150", "duration":"2500000000"});
        let expected = json!([{"filename":"legacy.mp4", "sizeBytes":150, "durationSeconds":3}]);
        assert_eq!(files(json!({"file":legacy})), expected);
        assert_eq!(files(json!({"fileResults":[], "file":legacy})), expected);
        assert_eq!(files(json!({"file":null})), json!([]));
        let current = json!({"filename":"current.mp4", "size":200, "duration":1000000000});
        assert_eq!(
            files(json!({"file_results":[current], "file":legacy})),
            json!([{"filename":"current.mp4", "sizeBytes":200, "durationSeconds":1}])
        );
    }

    #[test]
    fn admin_receives_the_same_status_for_both_livekit_enum_encodings() {
        let space = recording_space();
        for status in [serde_json::json!("EGRESS_COMPLETE"), serde_json::json!(3)] {
            let payload = crate::space_actor::recording_event(
                space.recording_session().unwrap(),
                "EG_1",
                &serde_json::json!({"status":status}),
            );
            assert_eq!(payload["status"], "EGRESS_COMPLETE");
        }
    }

    #[tokio::test]
    async fn recording_ended_after_space_teardown_reaches_admin() {
        for start_before_detach in [false, true] {
            check_detached_recording(start_before_detach, StatusCode::ACCEPTED).await;
        }
    }

    #[tokio::test]
    async fn rejected_recording_delivery_reports_once_without_session_details() {
        check_detached_recording(false, StatusCode::BAD_REQUEST).await;
    }

    async fn check_detached_recording(start_before_detach: bool, final_status: StatusCode) {
        const SECRET: &str = "test-livekit-secret-32-bytes-long";
        const BODY: &[u8] = br#"{"event":"egress_ended","egressInfo":{"egressId":"EG_1","roomName":"space-1","status":"EGRESS_COMPLETE","startedAt":"1760000000000000000","endedAt":"1760000005000000000","fileResults":[{"filename":"recording.mp4","size":"100","duration":"5000000000"},{}]}}"#;

        let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(1);
        let (stops, mut stopped_ids) = tokio::sync::mpsc::unbounded_channel();
        let (report_tx, mut reports) = tokio::sync::mpsc::unbounded_channel();
        let admin_app = axum::Router::new()
            .route("/api/73/envelope/", post(move |body: String| async move { report_tx.send(body).unwrap() }))
            .route(
                "/twirp/livekit.Egress/StopEgress",
                post(move |body: axum::body::Bytes| async move {
                    use prost::Message;
                    let request = livekit_protocol::StopEgressRequest::decode(body).unwrap();
                    stops.send(request.egress_id).unwrap();
                    ([(header::CONTENT_TYPE, "application/protobuf")], Vec::<u8>::new())
                }),
            )
            .route(
                "/api/recordings/events",
                post(move |axum::Json(event): axum::Json<serde_json::Value>| {
                    let event_tx = event_tx.clone();
                    async move {
                        let (ack, response) = tokio::sync::oneshot::channel();
                        event_tx.send((event, ack)).await.unwrap();
                        response.await.unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let admin_url = format!("http://{}", listener.local_addr().unwrap());
        let (shutdown, stopped) = tokio::sync::oneshot::channel();
        let admin_server = tokio::spawn(async move {
            axum::serve(listener, admin_app)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
                .unwrap();
        });

        let dsn = format!("{}/73", admin_url.replacen("http://", "http://test@", 1));
        let config = crate::config::Config::load(crate::config::Env::new(HashMap::from([
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("SENTRY_DSN".to_owned(), dsn),
        ])))
        .unwrap();
        let mut state = AppState::new(config);
        state.admin = Some(crate::admin_api::AdminApi::with(
            &admin_url,
            "admin-token",
            serde_json::json!({"api/recordings/events": "v1"}),
            reqwest::Client::new(),
        ));
        let livekit = crate::livekit::Livekit { host: admin_url, key: "devkey".into(), secret: SECRET.into() };
        let mut active_space = recording_space();
        crate::space_actor::retain_pending_recording(&state, "space-1", &active_space, Some(&livekit));
        crate::space_actor::retain_pending_recording(&state, "expired", &active_space, Some(&livekit));
        crate::space_actor::detach_recording(
            &state,
            "expired",
            active_space.recording_session().unwrap(),
            Duration::ZERO,
        )
        .expect("first handoff schedules expiry")
        .await
        .unwrap();
        assert_eq!(state.recording_webhooks.len(), 1);
        active_space.stop_recording("space-user", &mut SilentSink).unwrap();
        let recording = active_space.recording_session().unwrap().clone();
        drop(active_space);
        let state_after_webhook = state.clone();

        let sign = |body: &[u8]| {
            let sha = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(body));
            crate::jwt::sign(
                SECRET,
                &serde_json::json!({
                    "iss":"devkey", "sha256":sha, "exp":crate::jwt::now_secs()+60, "nbf":crate::jwt::now_secs(),
                }),
            )
        };
        // The space closed before the start RPC returned. Only its signed event can bind the ID.
        use crate::space_actor::{EgressChange, recording_webhook};
        let text = std::str::from_utf8(BODY).unwrap();
        let started = text.replace("egress_ended", "egress_started");
        let send = |body: &[u8]| recording_webhook(&state, "space-1", "session-1", &sign(body), body);
        assert!(matches!(send(started.replace("space-1", "").as_bytes()), Err(StatusCode::BAD_REQUEST)));
        let start = || assert!(matches!(send(started.as_bytes()), Ok(EgressChange::Started(id)) if id == "EG_1"));
        if start_before_detach {
            start();
        }
        let detach = || crate::space_actor::detach_recording(&state, "space-1", &recording, Duration::from_secs(3_600));
        assert!(detach().is_some());
        assert!(detach().is_none());
        start();
        start();
        let stopped = tokio::time::timeout(Duration::from_secs(2), stopped_ids.recv()).await.unwrap();
        assert_eq!(stopped.as_deref(), Some("EG_1"));
        // Replaying the handoff after the signed start must not dispatch StopEgress twice.
        assert!(detach().is_none());
        start();
        assert!(matches!(send(started.replace("EG_1", "EG_2").as_bytes()), Ok(EgressChange::Ignored)));
        for wrong in [text.replace("space-1", "space-2"), text.replace("EG_1", "EG_2")] {
            let bytes = wrong.as_bytes();
            assert_eq!(
                egress_after_space_teardown(&state, "space-1", "session-1", &sign(bytes), bytes),
                StatusCode::NO_CONTENT
            );
            assert_eq!(state.recording_webhooks.len(), 1);
        }
        let authorization = sign(BODY);
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, HeaderValue::from_str(&format!("Bearer {authorization}")).unwrap());
        let query = || axum::extract::RawQuery(Some("space=space-1&recordingSessionId=session-1".into()));
        let invalid =
            egress_webhook(State(state.clone()), headers.clone(), query(), axum::body::Body::from(BODY)).await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(state.recording_webhooks.len(), 1);
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/webhook+json; charset=utf-8"));
        use futures_util::FutureExt;
        let (done, listener) = tokio::sync::oneshot::channel();
        let mut drain = std::pin::pin!(state_after_webhook.drain_recordings_after(listener));
        assert!(drain.as_mut().now_or_never().is_none());
        let response = egress_webhook(State(state), headers, query(), axum::body::Body::from(BODY)).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);

        done.send(()).unwrap();
        let (event, ack) = tokio::time::timeout(Duration::from_secs(2), event_rx.recv())
            .await
            .expect("the admin should receive the completed recording event")
            .expect("the admin event channel should remain open");
        assert_eq!(event["phase"], "ended");
        assert_eq!(
            event["files"],
            serde_json::json!([
                {"filename":"recording.mp4","sizeBytes":100,"durationSeconds":5},
                {"filename":"","sizeBytes":0,"durationSeconds":0}
            ])
        );
        assert_eq!(event["recordingSessionId"], "session-1");
        assert_eq!(event["playUri"], "http://play.test/@/world/room");
        assert_eq!(event["recorder"], serde_json::json!({"uuid": "recorder-uuid", "spaceUserId": "space-user"}));
        assert!(state_after_webhook.recording_webhooks.is_empty());
        assert!(matches!(
            recording_webhook(&state_after_webhook, "space-1", "session-1", &authorization, BODY),
            Ok(EgressChange::Ignored)
        ));

        ack.send(StatusCode::SERVICE_UNAVAILABLE).unwrap();
        let (retry, ack) = tokio::time::timeout(Duration::from_secs(2), event_rx.recv()).await.unwrap().unwrap();
        assert_eq!(retry, event);
        assert!(drain.as_mut().now_or_never().is_none());
        ack.send(final_status).unwrap();
        tokio::time::timeout(Duration::from_secs(2), drain).await.unwrap();
        state_after_webhook.observability.flush().await;
        if !final_status.is_success() {
            let report = reports.try_recv().expect("missing delivery failure");
            let event: serde_json::Value = serde_json::from_str(report.lines().nth(2).unwrap()).unwrap();
            assert_eq!(event["tags"]["service"], "back");
            assert_eq!(event["tags"]["entryPoint"], "back.recording.ended");
            for private in ["admin-token", "session-1", "recorder-uuid", "recording.mp4", "play.test"] {
                assert!(!report.contains(private));
            }
        }
        assert!(reports.try_recv().is_err());
        assert!(event_rx.try_recv().is_err());
        assert!(stopped_ids.try_recv().is_err());
        let _ = shutdown.send(());
        admin_server.await.unwrap();
    }
}
