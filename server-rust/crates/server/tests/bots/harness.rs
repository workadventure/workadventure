#![allow(dead_code)]
//! End to end, through real WebSockets: headless clients against the server started in-process.

use std::time::Duration;

use wa_bot::{Bot, Inbox, Incoming, Options, Sub, Top};
use wa_proto::messages as pb;
use wa_server::config::{Config, Env};
use wa_server::{AppState, router};

pub(crate) const TILED_MAP: &str = r#"{"type":"map","tiledversion":"1.10","tilewidth":32,"tileheight":32,"orientation":"orthogonal","layers":[{"name":"floorLayer","type":"objectgroup","objects":[],"opacity":1,"visible":true}],"tilesets":[],"properties":[{"name":"mapName","type":"string","value":"T"}]}"#;

pub(crate) const SCREEN: (i32, i32, i32, i32) = (0, 0, 1000, 1000);
pub(crate) const MEDIA: [&str; 3] = ["cameraState", "microphoneState", "screenSharingState"];
pub(crate) const WAIT: Duration = Duration::from_secs(5);

pub(crate) async fn start() -> String {
    start_with(&[("SECRET_KEY", "test")]).await.0
}

/// A storage directory with a valid WAM for each of these paths, and no Tiled map.
pub(crate) fn storage_with(wams: &[&str]) -> String {
    let dir = std::env::temp_dir().join(format!("wa-stored-rooms-{}", uuid::Uuid::new_v4()));
    for wam in wams {
        let path = dir.join(wam);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, wa_core::wam::Wam::fresh("./map.tmj", b"{}").to_json()).unwrap();
    }
    dir.to_str().unwrap().to_owned()
}

/// The server and its map-storage listener.
pub(crate) async fn start_with(vars: &[(&str, &str)]) -> (String, String) {
    let (play, maps, _) = start_state(vars).await;
    (play, maps)
}

pub(crate) async fn start_state(vars: &[(&str, &str)]) -> (String, String, AppState) {
    let config = Config::load(Env::new(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())).unwrap();
    let state = AppState::new(config);
    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let maps = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let urls = (format!("http://{}", play.local_addr().unwrap()), format!("http://{}", maps.local_addr().unwrap()));
    let map_storage = wa_server::map_storage::router(state.clone());
    let app = router(state.clone());
    tokio::spawn(async move { axum::serve(play, app).await });
    tokio::spawn(async move { axum::serve(maps, map_storage).await });
    (urls.0, urls.1, state)
}

pub(crate) async fn bot(server: &str, room: &str, name: &str, x: i32, y: i32) -> (Bot, Inbox) {
    let (bot, stream) = Bot::connect(Options {
        server: server.into(),
        room_url: room.into(),
        name: name.into(),
        x,
        y,
        viewport: SCREEN,
        availability: 1,
        token: None,
        tab_id: None,
        connection_id: None,
    })
    .await
    .unwrap();
    (bot, Inbox::spawn(stream))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn bot_with_ids(
    server: &str,
    room: &str,
    name: &str,
    x: i32,
    y: i32,
    token: String,
    tab_id: &str,
    connection_id: &str,
) -> (Bot, Inbox) {
    let (bot, stream) = Bot::connect(Options {
        server: server.into(),
        room_url: room.into(),
        name: name.into(),
        x,
        y,
        viewport: SCREEN,
        availability: 1,
        token: Some(token),
        tab_id: Some(tab_id.into()),
        connection_id: Some(connection_id.into()),
    })
    .await
    .unwrap();
    (bot, Inbox::spawn(stream))
}

pub(crate) async fn start_with_avatar_admin() -> (String, std::sync::Arc<parking_lot::Mutex<Vec<String>>>) {
    use axum::extract::RawQuery;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let woka_queries = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let query_log = woka_queries.clone();
    let next_user = std::sync::Arc::new(AtomicUsize::new(0));
    let next_access = next_user.clone();
    let catalog = serde_json::json!({
        "woka": {"collections": [{"name":"default", "textures": [{"id": "shared", "name": "shared", "url": "/first-shared.png"}]}]},
        "body": {"collections": [{"name":"default", "textures": [
            {"id": "body", "name": "body", "url": "/body.png"},
            {"id": "shared", "name": "shared", "url": "/later-shared.png"}
        ]}]},
        "eyes": {"collections": [{"name":"default", "textures": [{"id": "eyes", "name": "eyes", "url": "/eyes.png"}]}]}
    });
    let app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(move || {
                let id = next_access.fetch_add(1, Ordering::SeqCst) + 1;
                async move {
                    axum::Json(serde_json::json!({
                        "status": "ok", "email": null, "userUuid": format!("avatar-user-{id}"), "tags": [],
                        "visitCardUrl": null, "isCharacterTexturesValid": true,
                        "characterTextures": [{"id": "initial", "url": "/initial.png"}],
                        "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false
                    }))
                }
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({"group": "acme", "mapUrl": "http://maps.test/m.json"}))
            }),
        )
        .route(
            "/api/woka/list",
            axum::routing::get(move |RawQuery(query): RawQuery| {
                if let Some(query) = query {
                    query_log.lock().push(query);
                }
                let catalog = catalog.clone();
                async move { axum::Json(catalog) }
            }),
        );
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(admin_listener, app).await.unwrap() });

    let config = Config::load(Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect())).unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "admin-token",
        serde_json::json!({"api/woka/list": "v1"}),
        reqwest::Client::new(),
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    (server, woka_queries)
}

pub(crate) async fn start_with_gated_avatar_admin() -> (
    String,
    std::sync::Arc<tokio::sync::Semaphore>,
    std::sync::Arc<tokio::sync::Notify>,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let started = std::sync::Arc::new(tokio::sync::Notify::new());
    let calls = std::sync::Arc::new(AtomicUsize::new(0));
    let gate_admin = gate.clone();
    let started_admin = started.clone();
    let calls_admin = calls.clone();
    let next_user = std::sync::Arc::new(AtomicUsize::new(0));
    let next_access = next_user.clone();
    let catalog = serde_json::json!({
        "body": {"collections": [{"textures": [{"id": "body", "url": "/body.png"}]}]},
        "eyes": {"collections": [{"textures": [{"id": "eyes", "url": "/eyes.png"}]}]}
    });
    let app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(move || {
                let id = next_access.fetch_add(1, Ordering::SeqCst) + 1;
                async move {
                    axum::Json(serde_json::json!({
                        "status": "ok", "email": null, "userUuid": format!("gated-user-{id}"), "tags": [],
                        "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                        "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false
                    }))
                }
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({"group": "acme", "mapUrl": "http://maps.test/m.json"}))
            }),
        )
        .route(
            "/api/woka/list",
            axum::routing::get(move || {
                let call = calls_admin.fetch_add(1, Ordering::SeqCst);
                let gate = gate_admin.clone();
                let started = started_admin.clone();
                let catalog = catalog.clone();
                async move {
                    if call == 0 {
                        started.notify_one();
                        let permit = gate.acquire().await.unwrap();
                        permit.forget();
                    }
                    axum::Json(catalog)
                }
            }),
        );
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(admin_listener, app).await.unwrap() });

    let config = Config::load(Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect())).unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "admin-token",
        serde_json::json!({"api/woka/list": "v1"}),
        reqwest::Client::new(),
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    (server, gate, started, calls)
}

pub(crate) fn private_event(m: &Incoming) -> Option<(&pb::SpaceUser, &pb::private_space_event::Event)> {
    match m {
        Incoming::Sub(Sub::PrivateEvent(e)) => Some((e.sender.as_ref()?, e.space_event.as_ref()?.event.as_ref()?)),
        _ => None,
    }
}

pub(crate) fn player_details_variable_message(message: &Incoming, name: &str) -> Option<pb::SetPlayerVariableMessage> {
    match message {
        Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(update)) => {
            update.details.as_ref()?.set_variable.as_ref().filter(|variable| variable.name == name).cloned()
        }
        _ => None,
    }
}

pub(crate) fn player_details_variable(message: &Incoming, name: &str) -> Option<String> {
    player_details_variable_message(message, name).map(|variable| variable.value)
}

pub(crate) fn answer_to(id: i32) -> impl FnMut(&Incoming) -> Option<pb::answer_message::Answer> {
    move |m| match m {
        Incoming::Top(Top::AnswerMessage(a)) if a.id == id => a.answer.clone(),
        _ => None,
    }
}

pub(crate) fn state_patch(m: &Incoming) -> Option<serde_json::Value> {
    match m {
        Incoming::Sub(Sub::SpaceStatePatchMessage(p)) => serde_json::from_str(&p.patch).ok(),
        _ => None,
    }
}

pub(crate) fn state_query(space: &str, q: pb::space_state_query::Query) -> pb::query_message::Query {
    pb::query_message::Query::SpaceStateQuery(pb::SpaceStateQueryFrontToPusher {
        space_name: space.into(),
        query: Some(pb::SpaceStateQuery { query: Some(q) }),
    })
}

pub(crate) fn edit(id: &str, message: pb::edit_map_message::Message) -> pb::client_to_server_message::Message {
    pb::client_to_server_message::Message::EditMapCommandMessage(pb::EditMapCommandMessage {
        id: id.into(),
        edit_map_message: Some(pb::EditMapMessage { message: Some(message) }),
    })
}

pub(crate) fn edit_echo(m: &Incoming) -> Option<&pb::EditMapCommandMessage> {
    match m {
        Incoming::Sub(Sub::EditMapCommandMessage(c)) => Some(c),
        _ => None,
    }
}

pub(crate) const EMPTY_WASM: &str = "\0asm\x01\0\0\0";

pub(crate) fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub(crate) async fn fake_admin() -> (String, std::sync::Arc<parking_lot::Mutex<Vec<String>>>) {
    use axum::extract::RawQuery;
    let seen = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let log = seen.clone();
    let updates = seen.clone();
    let app = axum::Router::new()
        .route("/api/members/a@test/chatId", axum::routing::put(move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<serde_json::Value>| async move {
            assert_eq!(headers["authorization"], "tok");
            updates.lock().push(body.to_string());
            axum::http::StatusCode::NO_CONTENT
        }))
        .route(
            "/api/room/access",
            axum::routing::get(move |RawQuery(q): RawQuery| {
                let log = log.clone();
                async move {
                    let q = q.unwrap_or_default();
                    log.lock().push(q.clone());
                    if q.contains("banned") {
                        return axum::Json(
                            serde_json::json!({"status": "error", "type": "error", "code": "USER_BANNED",
                            "title": "Banned", "subtitle": "", "details": "You were banned", "image": ""}),
                        );
                    }
                    axum::Json(serde_json::json!({
                        "status": "ok", "email": null, "userUuid": "admin-uuid-1", "tags": ["admin", "member"],
                        "visitCardUrl": "https://cards/1", "isCharacterTexturesValid": true,
                        "characterTextures": [{"id": "w1", "url": "https://wokas/w1.png"}],
                        "isCompanionTextureValid": true, "world": "acme", "chatID": "@stale:d", "userRoomToken": "urt-1", "canEdit": true,
                    }))
                }
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(|RawQuery(q): RawQuery| async move {
                axum::Json(if q.unwrap_or_default().contains("area.wam") {
                    serde_json::json!({"group": "acme", "wamUrl": "http://maps.test/area.wam"})
                } else {
                    serde_json::json!({"group": "acme", "mapUrl": "http://maps.test/m.json"})
                })
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, seen)
}

pub(crate) async fn next<
    S: futures_util::Stream<
            Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>,
        > + Unpin,
>(
    admin: &mut S,
) -> serde_json::Value {
    use futures_util::StreamExt;
    let Ok(Some(Ok(tokio_tungstenite::tungstenite::Message::Text(t)))) = tokio::time::timeout(WAIT, admin.next()).await
    else {
        panic!("no admin event")
    };
    serde_json::from_str(&t).unwrap()
}

pub(crate) async fn analytics_admin() -> (String, std::sync::Arc<parking_lot::Mutex<Vec<serde_json::Value>>>) {
    let got = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let log = got.clone();
    let app = axum::Router::new()
        .route(
            "/api/map",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({"group": "acme", "mapUrl": "http://maps.test/m.json"}))
            }),
        )
        .route(
            "/api/room/access",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "status": "ok", "email": null, "visitCardUrl": null, "userUuid": "uuid-a", "tags": ["member"], "isCharacterTexturesValid": true,
                    "characterTextures": [], "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false,
                }))
            }),
        )
        .route(
            "/api/analytics/events-batch",
            axum::routing::post(move |headers: axum::http::HeaderMap, axum::Json(batch): axum::Json<serde_json::Value>| {
                let log = log.clone();
                async move {
                    assert_eq!(headers["authorization"], "Bearer tok");
                    let events = batch["events"].as_array().cloned().unwrap_or_default();
                    if events.iter().any(|e| e["properties"]["bad"] == true) {
                        return axum::http::StatusCode::UNPROCESSABLE_ENTITY;
                    }
                    log.lock().extend(events);
                    axum::http::StatusCode::ACCEPTED
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, got)
}

pub(crate) async fn expiring_provider() -> (String, std::sync::Arc<parking_lot::Mutex<Vec<String>>>) {
    let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", provider.local_addr().unwrap());
    let doc = serde_json::json!({
        "issuer": issuer, "authorization_endpoint": format!("{issuer}/auth"), "token_endpoint": format!("{issuer}/token"),
        "userinfo_endpoint": format!("{issuer}/userinfo"), "revocation_endpoint": format!("{issuer}/revoke"),
    });
    let revoked = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let log = revoked.clone();
    let app = axum::Router::new()
        .route("/.well-known/openid-configuration", axum::routing::get(move || async move { axum::Json(doc) }))
        .route(
            "/userinfo",
            axum::routing::get(|headers: axum::http::HeaderMap| async move {
                match headers["authorization"].to_str().unwrap() {
                    "Bearer fresh" => {}
                    "Bearer stale" => {
                        return Err((axum::http::StatusCode::UNAUTHORIZED, axum::Json(serde_json::Value::Null)));
                    }
                    other => {
                        return Err((
                            axum::http::StatusCode::BAD_REQUEST,
                            axum::Json(serde_json::json!({"error":other.strip_prefix("Bearer ")})),
                        ));
                    }
                }
                Ok(axum::Json(serde_json::json!({"sub": "s", "email": "a@b.c", "username": "New", "tags": r#"["member"]"#})))
            }),
        )
        .route(
            "/token",
            axum::routing::post(|body: String| async move {
                if body == "grant_type=refresh_token&refresh_token=persistent" {
                    return Ok(axum::Json(serde_json::json!({"access_token":"fresh", "token_type":"Bearer"})));
                }
                if body != "grant_type=refresh_token&refresh_token=r1" {
                    return Err(axum::http::StatusCode::BAD_REQUEST);
                }
                Ok(axum::Json(
                    serde_json::json!({"access_token": "fresh", "refresh_token": "rotated.token", "token_type": "Bearer"}),
                ))
            }),
        )
        .route(
            "/revoke",
            axum::routing::post(move |body: String| {
                let log = log.clone();
                async move { log.lock().push(body) }
            }),
        );
    tokio::spawn(async move { axum::serve(provider, app).await });
    (issuer, revoked)
}

/// A Synapse that answers the admin's calls and keeps them, as "METHOD path [body]".
pub(crate) async fn fake_synapse() -> (String, std::sync::Arc<parking_lot::Mutex<Vec<String>>>) {
    fake_synapse_with_pending_invite(None).await
}

pub(crate) async fn fake_synapse_with_pending_invite(
    resume: Option<std::sync::Arc<tokio::sync::Notify>>,
) -> (String, std::sync::Arc<parking_lot::Mutex<Vec<String>>>) {
    use axum::extract::{OriginalUri, Request};
    let calls = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let retry_power = std::sync::Arc::new(parking_lot::Mutex::new((15, 2)));
    let log = calls.clone();
    let app = axum::Router::new().fallback(move |OriginalUri(uri): OriginalUri, req: Request| {
        let log = log.clone();
        let resume = resume.clone();
        let retry_power = retry_power.clone();
        async move {
            let method = req.method().clone();
            let body = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap_or_default();
            let path = uri.path().to_owned();
            log.lock().push(format!("{method} {path} {}", String::from_utf8_lossy(&body)));
            let (status, answer) = match (method.as_str(), path.as_str()) {
                ("POST", "/_matrix/client/r0/rooms/!pending:d/invite") => {
                    if let Some(resume) = resume {
                        resume.notified().await;
                    }
                    (200, serde_json::json!({}))
                }
                ("POST", "/_matrix/client/r0/login") => (200, serde_json::json!({"access_token": "admin-token"})),
                (_, p) if p.starts_with("/_matrix/client/r0/directory/room/") => {
                    (200, serde_json::json!({"room_id": "!folder:d"}))
                }
                ("GET", p) if p.contains("/state/m.space.child/") => {
                    (200, serde_json::json!({"sender":"@admin:d","content":{"via":["d"]}}))
                }
                ("POST", "/_matrix/client/r0/createRoom") if body.windows(16).any(|w| w == b"creation_content") => {
                    (200, serde_json::json!({"room_id": "!folder:d"}))
                }
                ("POST", "/_matrix/client/r0/createRoom") => (200, serde_json::json!({"room_id": "!area:d"})),
                ("GET", "/_matrix/client/r0/rooms/!second:d/state/m.room.member/%40new%3Ad") => {
                    (200, serde_json::json!({"membership":"join"}))
                }
                ("POST", "/_matrix/client/r0/rooms/!broken:d/kick")
                | ("POST", "/_matrix/client/r0/rooms/!second:d/invite")
                | ("POST", "/_matrix/client/r0/rooms/!refused:d/invite") => {
                    (403, serde_json::json!({"errcode":"M_FORBIDDEN"}))
                }
                ("GET", "/_matrix/client/r0/rooms/!retry:d/state/m.room.power_levels") => {
                    (200, serde_json::json!({"users": {"@new:d": retry_power.lock().0}}))
                }
                ("PUT", "/_matrix/client/r0/rooms/!retry:d/state/m.room.power_levels") => {
                    let levels: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    let level = levels["users"]["@new:d"].as_i64().unwrap();
                    let mut power = retry_power.lock();
                    if level == 15 && power.1 > 0 {
                        power.1 -= 1;
                        (503, serde_json::json!({}))
                    } else {
                        power.0 = level;
                        (200, serde_json::json!({}))
                    }
                }
                ("GET", p) if p.ends_with("/m.room.power_levels") => {
                    (200, serde_json::json!({"users": {"@admin:d": 100}}))
                }
                ("GET", p) if p.ends_with("/members") => (
                    200,
                    serde_json::json!({"chunk": [
                    {"state_key": "@admin:d", "content": {"membership": "join"}},
                    {"state_key":"@joined:d","content":{"membership":"join"}},
                    {"state_key":"@left:d","content":{"membership":"leave"}},
                    {"state_key":"@banned:d","content":{"membership":"ban"}},
                    {"state_key": "@gone:d", "content": {"membership": "invite"}}]}),
                ),
                _ => (200, serde_json::json!({})),
            };
            (axum::http::StatusCode::from_u16(status).unwrap(), axum::Json(answer))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, calls)
}
