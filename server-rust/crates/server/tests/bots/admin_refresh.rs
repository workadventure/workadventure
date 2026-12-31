use crate::harness::*;
use std::time::Duration;
use wa_bot::{Bot, Incoming, Options, Sub, Top};
use wa_proto::messages as pb;
use wa_server::config::{Config, Env};
use wa_server::{AppState, router};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn outstanding_admin_queries_are_bounded_per_session() {
    use pb::answer_message::Answer;
    use pb::query_message::Query as Q;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Semaphore;

    const QUERY_LIMIT: usize = 32;
    let started = std::sync::Arc::new(Semaphore::new(0));
    let started_by_admin = started.clone();
    let started_count = std::sync::Arc::new(AtomicUsize::new(0));
    let count_admin = started_count.clone();
    let release_queries = std::sync::Arc::new(Semaphore::new(0));
    let release_admin = release_queries.clone();
    let admin_app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "status": "ok", "email": null, "userUuid": "admin-query-user", "tags": ["admin", "member"],
                    "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                    "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false,
                }))
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({"group": "acme", "mapUrl": "http://maps.test/m.json"}))
            }),
        )
        .route(
            "/api/room/tags",
            axum::routing::get(move || {
                let started = started_by_admin.clone();
                let count = count_admin.clone();
                let release = release_admin.clone();
                async move {
                    count.fetch_add(1, Ordering::Relaxed);
                    started.add_permits(1);
                    let permit = release.acquire().await.unwrap();
                    permit.forget();
                    axum::Json(vec!["admin"])
                }
            }),
        );
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    let (stop_admin, admin_stopped) = tokio::sync::oneshot::channel();
    let admin_server = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async {
                let _ = admin_stopped.await;
            })
            .await
            .unwrap();
    });

    let config = Config::load(Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect())).unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "admin-token",
        serde_json::json!({}),
        reqwest::Client::new(),
    ));
    let play_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play_listener.local_addr().unwrap());
    let (stop_play, play_stopped) = tokio::sync::oneshot::channel();
    let play_server = tokio::spawn(async move {
        axum::serve(play_listener, router(state))
            .with_graceful_shutdown(async {
                let _ = play_stopped.await;
            })
            .await
            .unwrap();
    });

    let (mut client, mut inbox) = bot(&server, "http://play.test/@/acme/world/lobby", "Alice", 100, 100).await;
    for _ in 0..QUERY_LIMIT {
        client.query(Q::RoomTagsQuery(pb::RoomTagsQuery {})).await.unwrap();
    }
    tokio::time::timeout(WAIT, started.acquire_many(QUERY_LIMIT as u32)).await.unwrap().unwrap().forget();

    let rejected_id = client.query(Q::RoomTagsQuery(pb::RoomTagsQuery {})).await.unwrap();
    let response = tokio::time::timeout(WAIT, inbox.expect(WAIT, answer_to(rejected_id))).await;
    release_queries.add_permits(QUERY_LIMIT);
    assert_eq!(started_count.load(Ordering::Relaxed), QUERY_LIMIT);
    match response {
        Ok(Ok(Answer::Error(error))) => {
            assert!(error.message.contains("Too many concurrent queries"), "{}", error.message)
        }
        Ok(Ok(answer)) => panic!("expected the overload error, got {answer:?}"),
        Ok(Err(error)) => panic!("no answer for the overloaded query: {error:?}"),
        Err(error) => panic!("timed out waiting for the overload error: {error}"),
    }

    client.close().await;
    let _ = stop_play.send(());
    let _ = stop_admin.send(());
    play_server.await.unwrap();
    admin_server.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn room_refresh_reloads_admin_group_and_wam_metadata_before_notifying_users() {
    use axum::response::IntoResponse;
    use tokio::sync::{Notify, Semaphore};

    async fn group(actor: &wa_server::room_actor::RoomHandle) -> Option<String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor.send(wa_server::room_actor::RoomCmd::Group(reply)).await.ok()?;
        answer.await.ok().flatten()
    }
    async fn moderator_tag(actor: &wa_server::room_actor::RoomHandle, space: String) -> Option<String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor.send(wa_server::room_actor::RoomCmd::ModeratorTag { space, reply }).await.ok()?;
        answer.await.ok().flatten()
    }
    async fn room_variable(actor: &wa_server::room_actor::RoomHandle, name: &str) -> Option<String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor
            .send(wa_server::room_actor::RoomCmd::Api(wa_server::room_actor::RoomApiCmd::Read {
                name: name.into(),
                reply,
            }))
            .await
            .ok()?;
        answer.await.ok()?.ok().flatten()
    }
    async fn save_room_variable(
        actor: &wa_server::room_actor::RoomHandle,
        name: &str,
        value: &str,
    ) -> Result<(), String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor
            .send(wa_server::room_actor::RoomCmd::Api(wa_server::room_actor::RoomApiCmd::Save {
                room: actor.clone(),
                name: name.into(),
                value: value.into(),
                reply,
            }))
            .await
            .expect("the room actor should accept the variable write");
        answer.await.expect("the room actor should answer the variable write")
    }

    let dir = std::env::temp_dir().join(format!("wa-rust-room-refresh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let wam = |map: &str, tag: &str| {
        format!(
            r#"{{"version":"2.1.0","mapUrl":"./{map}.tmj","areas":[{{"id":"meeting","name":"","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":[{{"id":"moderation","type":"livekitRoomProperty","roomName":"Board","livekitRoomAdminTag":"{tag}"}}]}}],"entities":{{}},"entityCollections":[]}}"#
        )
    };
    std::fs::write(dir.join("maps/a.wam"), wam("a", "old-chair")).unwrap();
    std::fs::write(dir.join("maps/b.wam"), wam("b", "new-chair")).unwrap();
    let tmj = r#"{"layers":[{"type":"objectgroup","objects":[{"name":"doorOpen","class":"variable","properties":[{"name":"default","value":true},{"name":"persist","value":true}]}]}]}"#;
    std::fs::write(dir.join("maps/a.tmj"), tmj).unwrap();
    std::fs::write(dir.join("maps/b.tmj"), tmj).unwrap();

    let details = std::sync::Arc::new(parking_lot::Mutex::new(serde_json::json!({
        "group": "old-world",
        "wamUrl": "http://maps.test/maps/a.wam",
    })));
    let next_details = details.clone();
    let block_next_map = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let block_map = block_next_map.clone();
    let fail_next_map = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fail_map = fail_next_map.clone();
    let map_fetch_started = std::sync::Arc::new(Notify::new());
    let started = map_fetch_started.clone();
    let release_map = std::sync::Arc::new(Semaphore::new(0));
    let release = release_map.clone();
    let admin_app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "status": "ok", "email": null, "userUuid": "refresh-user", "tags": ["member"],
                    "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                    "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": true,
                }))
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(move || {
                let details = next_details.clone();
                let block_map = block_map.clone();
                let fail_map = fail_map.clone();
                let started = started.clone();
                let release = release.clone();
                async move {
                    if block_map.swap(false, std::sync::atomic::Ordering::SeqCst) {
                        started.notify_one();
                        let permit = release.acquire().await.unwrap();
                        permit.forget();
                    }
                    if fail_map.swap(false, std::sync::atomic::Ordering::SeqCst) {
                        return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response();
                    }
                    axum::Json(details.lock().clone()).into_response()
                }
            }),
        );
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    let (stop_admin, admin_stopped) = tokio::sync::oneshot::channel();
    let admin_server = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async {
                let _ = admin_stopped.await;
            })
            .await
            .unwrap();
    });

    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("STORAGE_DIRECTORY".to_owned(), dir.to_str().unwrap().to_owned()),
            ("ADMIN_API_TOKEN".to_owned(), "refresh-token".to_owned()),
            ("ENABLE_MAP_EDITOR".to_owned(), "true".to_owned()),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "remote-admin-token",
        serde_json::json!({}),
        reqwest::Client::new(),
    ));
    let play_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play_listener.local_addr().unwrap());
    let play_app = router(state.clone());
    let (stop_play, play_stopped) = tokio::sync::oneshot::channel();
    let play_server = tokio::spawn(async move {
        axum::serve(play_listener, play_app)
            .with_graceful_shutdown(async {
                let _ = play_stopped.await;
            })
            .await
            .unwrap();
    });

    let room_url = "http://play.test/@/acme/world/lobby";
    let (mut alice, mut inbox) = bot(&server, room_url, "Alice", 100, 100).await;
    let actor = state.rooms.get(room_url).expect("the connected room should be active");
    assert_eq!(group(&actor).await.as_deref(), Some("old-world"));
    let meeting = wa_core::wam::slugify_jitsi_room_name("Board", room_url);
    assert_eq!(moderator_tag(&actor, meeting.clone()).await.as_deref(), Some("old-chair"));
    assert_eq!(room_variable(&actor, "doorOpen").await.as_deref(), Some("true"));

    std::fs::write(dir.join("maps/a.wam"), wam("a", "same-path-chair")).unwrap();
    *details.lock() = serde_json::json!({
        "group": "same-path-world",
        "wamUrl": "http://maps.test/maps/a.wam",
    });
    block_next_map.store(true, std::sync::atomic::Ordering::SeqCst);
    let response = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    tokio::time::timeout(WAIT, map_fetch_started.notified()).await.unwrap();
    let mailbox_response = tokio::time::timeout(Duration::from_secs(1), group(&actor)).await;
    release_map.add_permits(1);
    assert_eq!(
        mailbox_response.expect("the room mailbox answered during the Admin fetch").as_deref(),
        Some("old-world")
    );
    let same_path_version = inbox
        .expect(WAIT, |message| match message {
            Incoming::Top(Top::RefreshRoomMessage(refresh)) => Some(refresh.version_number),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(same_path_version, 2);
    assert_eq!(group(&actor).await.as_deref(), Some("same-path-world"));
    assert_eq!(moderator_tag(&actor, meeting.clone()).await.as_deref(), Some("same-path-chair"));

    use pb::edit_map_message::Message as E;
    assert_eq!(save_room_variable(&actor, "doorOpen", "false").await, Ok(()));
    assert_eq!(room_variable(&actor, "doorOpen").await.as_deref(), Some("false"));
    inbox.clear();
    fail_next_map.store(true, std::sync::atomic::Ordering::SeqCst);
    block_next_map.store(true, std::sync::atomic::Ordering::SeqCst);
    let response = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    tokio::time::timeout(WAIT, map_fetch_started.notified()).await.unwrap();

    block_next_map.store(true, std::sync::atomic::Ordering::SeqCst);
    let response = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(group(&actor).await.as_deref(), Some("same-path-world"));

    release_map.add_permits(1);
    tokio::time::timeout(WAIT, map_fetch_started.notified()).await.unwrap();
    inbox.clear();
    assert_eq!(group(&actor).await.as_deref(), Some("same-path-world"));
    assert_eq!(moderator_tag(&actor, meeting.clone()).await.as_deref(), Some("same-path-chair"));
    assert_eq!(room_variable(&actor, "doorOpen").await.as_deref(), Some("false"));
    assert!(save_room_variable(&actor, "notDefined", "1").await.is_err());

    // The Admin can recover before the WAM is readable. Queue another refresh so its
    // blocked lookup is a deterministic barrier for the preceding load.
    let working_details = details.lock().clone();
    for (path, contents) in [("b", None), ("b", Some(r#"{"mapUrl":"./b.tmj","areas":"invalid"}"#)), ("a", None)] {
        let file = dir.join(format!("maps/{path}.wam"));
        match contents {
            Some(body) => std::fs::write(file, body).unwrap(),
            None => std::fs::remove_file(file).unwrap(),
        }
        *details.lock() = serde_json::json!({
            "group": "unavailable-world",
            "wamUrl": format!("http://maps.test/maps/{path}.wam"),
        });
        block_next_map.store(true, std::sync::atomic::Ordering::SeqCst);
        actor.send(wa_server::room_actor::RoomCmd::Refresh).await.unwrap();
        release_map.add_permits(1);
        tokio::time::timeout(WAIT, map_fetch_started.notified()).await.unwrap();
        assert_eq!(group(&actor).await.as_deref(), Some("same-path-world"), "unresolved {path}.wam");
        assert_eq!(moderator_tag(&actor, meeting.clone()).await.as_deref(), Some("same-path-chair"));
        assert_eq!(room_variable(&actor, "doorOpen").await.as_deref(), Some("false"));
    }
    *details.lock() = working_details;
    std::fs::write(dir.join("maps/a.wam"), wam("a", "same-path-chair")).unwrap();
    std::fs::write(dir.join("maps/b.wam"), wam("b", "new-chair")).unwrap();

    let area = pb::CreateAreaMessage { id: "after-failed-refresh".into(), width: 32, ..Default::default() };
    alice.send(edit("edit-after-failed-refresh", E::CreateAreaMessage(area))).await.unwrap();
    let edit_result = inbox
        .expect(WAIT, |message| {
            edit_echo(message).filter(|command| command.id == "edit-after-failed-refresh").and_then(|command| {
                command.edit_map_message.as_ref()?.message.as_ref().map(|message| match message {
                    E::ErrorCommandMessage(error) => Err(error.reason.clone()),
                    _ => Ok(()),
                })
            })
        })
        .await
        .unwrap();
    assert_eq!(edit_result, Ok(()), "the active map should remain editable after an Admin error");

    release_map.add_permits(1);
    let recovered_version = inbox
        .expect(WAIT, |message| match message {
            Incoming::Top(Top::RefreshRoomMessage(refresh)) => Some(refresh.version_number),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(recovered_version, same_path_version + 1);
    assert_eq!(group(&actor).await.as_deref(), Some("same-path-world"));
    assert_eq!(moderator_tag(&actor, meeting.clone()).await.as_deref(), Some("same-path-chair"));

    inbox.clear();
    *details.lock() = serde_json::json!({
        "group": "new-world",
        "wamUrl": "http://maps.test/maps/b.wam",
    });
    // The destination is already in use through another public room URL.
    let alias = "http://office.test/@/acme/world/lobby";
    let (bob, _alias_inbox) = bot(&server, alias, "Bob", 100, 100).await;
    let response = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    inbox
        .expect(WAIT, |message| matches!(message, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(()))
        .await
        .unwrap();

    assert_eq!(group(&actor).await.as_deref(), Some("new-world"));
    assert_eq!(moderator_tag(&actor, meeting).await.as_deref(), Some("new-chair"));
    let other = state.rooms.get(alias).expect("the alias remains occupied");
    assert_eq!(room_variable(&other, "doorOpen").await.as_deref(), Some("true"));
    drop(other);
    bob.close().await;

    drop(actor);
    alice.close().await;
    tokio::time::timeout(WAIT, async {
        while state.rooms.get(room_url).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let _ = stop_play.send(());
    let _ = stop_admin.send(());
    play_server.await.unwrap();
    admin_server.await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn room_refresh_keeps_join_move_and_leave_responsive_during_metadata_reload() {
    use futures_util::SinkExt;
    use tokio::sync::{Notify, Semaphore};
    use tokio_tungstenite::tungstenite::Message;

    async fn group(actor: &wa_server::room_actor::RoomHandle) -> Option<String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor.send(wa_server::room_actor::RoomCmd::Group(reply)).await.ok()?;
        answer.await.ok().flatten()
    }

    let details = std::sync::Arc::new(parking_lot::Mutex::new(serde_json::json!({
        "group": "old-world",
        "mapUrl": "http://127.0.0.1/map-data",
    })));
    let next_details = details.clone();
    let block_next_map = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let block_map = block_next_map.clone();
    let map_fetch_started = std::sync::Arc::new(Notify::new());
    let started = map_fetch_started.clone();
    let release_map = std::sync::Arc::new(Semaphore::new(0));
    let release = release_map.clone();
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    *details.lock() = serde_json::json!({
        "group": "old-world",
        "mapUrl": format!("{admin_url}/map-data"),
    });
    let admin_app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "status": "ok", "email": null, "userUuid": "refresh-user", "tags": ["member"],
                    "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                    "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": true,
                }))
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(move || {
                let details = next_details.clone();
                async move { axum::Json(details.lock().clone()) }
            }),
        )
        .route(
            "/map-data",
            axum::routing::get(move || {
                let block_map = block_map.clone();
                let started = started.clone();
                let release = release.clone();
                async move {
                    if block_map.swap(false, std::sync::atomic::Ordering::SeqCst) {
                        started.notify_one();
                        let permit = release.acquire().await.unwrap();
                        permit.forget();
                    }
                    axum::Json(serde_json::json!({"layers": []}))
                }
            }),
        );
    let (stop_admin, admin_stopped) = tokio::sync::oneshot::channel();
    let admin_server = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async {
                let _ = admin_stopped.await;
            })
            .await
            .unwrap();
    });

    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("ADMIN_API_TOKEN".to_owned(), "refresh-token".to_owned()),
            ("ADMIN_SOCKETS_TOKEN".to_owned(), "sockets-secret".to_owned()),
            ("STORE_VARIABLES_FOR_LOCAL_MAPS".to_owned(), "true".to_owned()),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "remote-admin-token",
        serde_json::json!({}),
        reqwest::Client::new(),
    ));
    let play_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play_listener.local_addr().unwrap());
    let play_app = router(state.clone());
    let (stop_play, play_stopped) = tokio::sync::oneshot::channel();
    let play_server = tokio::spawn(async move {
        axum::serve(play_listener, play_app)
            .with_graceful_shutdown(async {
                let _ = play_stopped.await;
            })
            .await
            .unwrap();
    });

    let room_url = "http://play.test/@/acme/world/lobby";
    let (mut alice, mut alice_inbox) = bot(&server, room_url, "Alice", 100, 100).await;
    let actor = state.rooms.get(room_url).expect("the connected room should be active");
    assert_eq!(group(&actor).await.as_deref(), Some("old-world"));

    let admin_ws = format!("{}/ws/admin/rooms", server.replacen("http", "ws", 1));
    let (mut room_admin, _) = tokio_tungstenite::connect_async(&admin_ws).await.unwrap();
    let jwt = wa_server::jwt::sign("sockets-secret", &serde_json::json!({"authorizedRoomIds": [room_url]}));
    let listen = serde_json::json!({"event": "listen", "roomIds": [room_url], "jwt": jwt}).to_string();
    room_admin.send(Message::Text(listen.into())).await.unwrap();
    assert_eq!(next(&mut room_admin).await["data"]["name"], "Alice");

    *details.lock() = serde_json::json!({
        "group": "new-world",
        "mapUrl": format!("{admin_url}/map-data"),
    });
    block_next_map.store(true, std::sync::atomic::Ordering::SeqCst);
    let response = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    tokio::time::timeout(WAIT, map_fetch_started.notified()).await.unwrap();

    let mailbox_response = tokio::time::timeout(Duration::from_secs(1), group(&actor)).await;
    if mailbox_response.is_err() {
        release_map.add_permits(1);
    }
    assert_eq!(
        mailbox_response.expect("the room mailbox answered during metadata reload").as_deref(),
        Some("old-world")
    );

    let bob_result = tokio::time::timeout(Duration::from_secs(1), bot(&server, room_url, "Bob", 400, 100)).await;
    if bob_result.is_err() {
        release_map.add_permits(1);
    }
    let (bob, mut bob_inbox) = bob_result.expect("a new player joined during metadata reload");
    let joined = tokio::time::timeout(Duration::from_secs(1), next(&mut room_admin)).await.unwrap();
    assert_eq!((joined["type"].as_str(), joined["data"]["name"].as_str()), (Some("MemberJoin"), Some("Bob")));

    let alice_id = alice.user_id;
    alice.move_to(130, 100, true, SCREEN).await.unwrap();
    bob_inbox
        .expect(Duration::from_secs(1), |message| match message {
            Incoming::Sub(Sub::UserMovedMessage(user))
                if user.user_id == alice_id && user.position.as_ref()?.x == 130 =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();

    bob.close().await;
    let left = tokio::time::timeout(Duration::from_secs(1), next(&mut room_admin)).await.unwrap();
    assert_eq!(left["type"], "MemberLeave");

    release_map.add_permits(1);
    alice_inbox
        .expect(WAIT, |message| matches!(message, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(()))
        .await
        .unwrap();
    assert_eq!(group(&actor).await.as_deref(), Some("new-world"));

    drop(room_admin);
    drop(actor);
    alice.close().await;
    tokio::time::timeout(WAIT, async {
        while state.rooms.get(room_url).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let _ = stop_play.send(());
    let _ = stop_admin.send(());
    play_server.await.unwrap();
    admin_server.await.unwrap();
}

#[tokio::test]
async fn with_an_admin_the_room_access_decides_who_enters_and_as_whom() {
    let config =
        Config::load(Env::new([("SECRET_KEY", "test")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()))
            .unwrap();
    let mut state = AppState::new(config);
    let (admin_url, seen) = fake_admin().await;
    state.admin =
        Some(wa_server::admin_api::AdminApi::with(&admin_url, "tok", serde_json::json!({}), reqwest::Client::new()));
    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(play, router(state)).await });

    // The admin's identity, textures, token and rights are those the room gets.
    let room = "http://play.test/@/acme/world/lobby";
    let map = format!("{server}/map?playUri={room}");
    let invalid = reqwest::get(format!("{map}&authToken=")).await.unwrap();
    assert_eq!(invalid.status(), 401);
    assert_eq!(invalid.text().await.unwrap(), "The Token is invalid");
    let anonymous: serde_json::Value = reqwest::get(map).await.unwrap().json().await.unwrap();
    assert_eq!(anonymous["group"], "acme");

    let (alice, _ia) = bot(&server, room, "Alice", 100, 100).await;
    assert_eq!(alice.joined.user_room_token, "urt-1");
    assert!(alice.joined.can_edit);
    assert_eq!(alice.joined.character_textures[0].url, "https://wokas/w1.png");
    let asked = seen.lock().last().cloned().unwrap();
    assert!(asked.contains("playUri=http%3A%2F%2Fplay.test%2F%40%2Facme%2Fworld%2Flobby"), "{asked}");
    assert!(asked.contains("characterTextureIds%5B%5D=male1"), "{asked}");

    // An error of the admin (a ban, a full world) is the error screen the user sees.
    let refused = Bot::connect(Options {
        server: server.clone(),
        room_url: "http://play.test/@/acme/world/banned".into(),
        name: "Eve".into(),
        x: 0,
        y: 0,
        viewport: SCREEN,
        availability: 1,
        token: None,
        tab_id: None,
        connection_id: None,
    })
    .await;
    let Err(e) = refused else { panic!("a refused user must not enter") };
    assert!(format!("{e:?}").contains("You were banned") || format!("{e:?}").contains("closed"), "{e:?}");
}

#[tokio::test]
async fn each_tenant_has_its_own_maps_under_the_same_paths() {
    let dir = std::env::temp_dir().join(format!("wa-rust-tenants-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (_server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("USE_DOMAIN_NAME_IN_PATH", "true"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "admin-token"),
    ])
    .await;
    let http = reqwest::Client::new();
    let wam = |name: &str| {
        format!(
            r#"{{"version":"2.1.0","mapUrl":"./m.tmj","areas":[],"entities":{{}},"entityCollections":[],"metadata":{{"name":"{name}"}}}}"#
        )
    };
    // The admin writes for a tenant with X-Forwarded-Host (or X-Map-Storage-Host).
    for (host, header, name) in
        [("acme.maps.test", "x-forwarded-host", "Acme"), ("globex.maps.test", "x-map-storage-host", "Globex")]
    {
        let r = http
            .put(format!("{maps}/maps/m.wam"))
            .bearer_auth("admin-token")
            .header(header, host)
            .header("content-type", "application/octet-stream")
            .body(wam(name))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success(), "{host}: {}", r.status());
    }
    assert!(dir.join("acme.maps.test/maps/m.wam").exists() && dir.join("globex.maps.test/maps/m.wam").exists());
    // Each one reads its own, by its host.
    for (host, name) in [("acme.maps.test", "Acme"), ("globex.maps.test:443", "Globex")] {
        let got: serde_json::Value =
            http.get(format!("{maps}/maps/m.wam")).header("host", host).send().await.unwrap().json().await.unwrap();
        assert_eq!(got["metadata"]["name"], name, "{host}");
        let list: serde_json::Value =
            http.get(format!("{maps}/maps")).header("host", host).send().await.unwrap().json().await.unwrap();
        assert_eq!(list["maps"].as_object().unwrap().keys().collect::<Vec<_>>(), ["maps/m.wam"], "{host}");
        assert_eq!(list["maps"]["maps/m.wam"]["metadata"]["name"], name);
    }
    // Nothing of a tenant for a host without maps, and no way out of a tenant's folder.
    let other = http.get(format!("{maps}/maps/m.wam")).header("host", "initech.maps.test").send().await.unwrap();
    assert_eq!(other.status(), 404);
    let escape =
        http.get(format!("{maps}/maps/m.wam")).header("x-forwarded-host", "acme.maps.test/..").send().await.unwrap();
    assert_eq!(escape.status(), 400);
    let _ = std::fs::remove_dir_all(&dir);
}

async fn watch_rooms(
    server: &str,
    rooms: &[&str],
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    let url = format!("{}/ws/admin/rooms", server.replacen("http", "ws", 1));
    let (mut admin, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    let jwt = wa_server::jwt::sign("sockets-secret", &serde_json::json!({"authorizedRoomIds":rooms}));
    let listen = serde_json::json!({"event":"listen","roomIds":rooms,"jwt":jwt});
    admin.send(Message::Text(listen.to_string().into())).await.unwrap();
    admin
}

#[tokio::test]
async fn admin_socket_requires_a_fresh_snapshot_after_losing_a_room() {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    let (server, _, state) = start_state(&[("SECRET_KEY", "test"), ("ADMIN_SOCKETS_TOKEN", "sockets-secret")]).await;
    let room = "http://play.test/@/acme/world/lobby";
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let _room = state.rooms.get_or_spawn(room, || tx);
    let busy = "http://play.test/@/acme/world/busy";
    let (busy_tx, _busy_rx) = tokio::sync::mpsc::channel(1);
    busy_tx.try_send(wa_server::room_actor::RoomCmd::Refresh).unwrap();
    let _busy_room = state.rooms.get_or_spawn(busy, || busy_tx);
    let mut admin = watch_rooms(&server, &[busy, room]).await;
    let _subscription = tokio::time::timeout(WAIT, rx.recv()).await.unwrap().unwrap();
    drop(rx);
    let close = tokio::time::timeout(WAIT, admin.next()).await.unwrap();
    assert!(matches!(close, Some(Ok(Message::Close(Some(f)))) if u16::from(f.code) == 1011));
}

#[tokio::test]
async fn admin_socket_closes_when_a_snapshot_exceeds_the_byte_limit() {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    let server = start_with(&[
        ("SECRET_KEY", "test"),
        ("ADMIN_SOCKETS_TOKEN", "sockets-secret"),
        ("PUSHER_ADMIN_WS_MAX_BACKPRESSURE_BYTES", "16"),
    ])
    .await
    .0;
    let room = "http://play.test/@/acme/world/lobby";
    let (_alice, _inbox) = bot(&server, room, "Alice", 100, 100).await;
    let mut healthy = watch_rooms(&server, &[room]).await;
    assert_eq!(next(&mut healthy).await["type"], "MemberJoin");
    let (_bob, _bob_inbox) = bot(&server, room, "Bob", 300, 300).await;
    assert_eq!(next(&mut healthy).await["data"]["name"], "Bob");
    let mut admin = watch_rooms(&server, &[room]).await;
    let mut event = next(&mut admin).await;
    if event["type"] == "MemberJoin" {
        event = next(&mut admin).await;
    }
    assert_eq!(event["type"], "Error");
    let close = tokio::time::timeout(WAIT, admin.next()).await.unwrap();
    assert!(matches!(close, Some(Ok(Message::Close(Some(f)))) if u16::from(f.code) == 1013));
}

#[tokio::test]
async fn admin_socket_rejects_incomplete_commands_and_invalid_room_claims() {
    use futures_util::{SinkExt, StreamExt};
    use serde_json::json;
    use tokio_tungstenite::tungstenite::Message;
    let server = start_with(&[("SECRET_KEY", "test"), ("ADMIN_SOCKETS_TOKEN", "sockets-secret")]).await.0;
    let url = format!("{}/ws/admin/rooms", server.replacen("http", "ws", 1));
    let room = "http://play.test/@/acme/world/lobby";
    let listen = json!({"event":"listen","roomIds":[room]});
    let valid = json!({"authorizedRoomIds":[room]});
    let incomplete = json!({"event":"banned","world":"world","message":{"userUuid":"bob"}});
    for (claims, mut command, code) in [
        (valid, incomplete, 1007),
        (json!({"authorizedRoomIds":[room, 7]}), listen.clone(), 1008),
        (json!({"authorizedRoomIds":[room],"exp":"invalid"}), listen.clone(), 1008),
        (json!({"authorizedRoomIds":[room],"nbf":4_000_000_000u64}), listen, 1008),
    ] {
        command["jwt"] = json!(wa_server::jwt::sign("sockets-secret", &claims));
        let (mut admin, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
        admin.send(Message::Text(command.to_string().into())).await.unwrap();
        assert_eq!(next(&mut admin).await["type"], "Error");
        let close = tokio::time::timeout(WAIT, admin.next()).await.unwrap();
        assert!(matches!(close, Some(Ok(Message::Close(Some(f)))) if u16::from(f.code) == code));
    }
}

#[tokio::test]
async fn admin_observes_balanced_membership_when_a_tab_reconnects() {
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    let server = start_with(&[
        ("SECRET_KEY", "test"),
        ("ADMIN_SOCKETS_TOKEN", "sockets-secret"),
        ("CLIENT_DISCONNECTION_RETENTION_MS", "0"),
    ])
    .await
    .0;
    let room = "http://play.test/@/acme/world/lobby";
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    let (old, _) = bot_with_ids(&server, room, "Old", 50, 50, token.clone(), "tab", "first").await;
    let ws = format!("{}/ws/admin/rooms", server.replacen("http", "ws", 1));
    let (mut admin, _) = tokio_tungstenite::connect_async(&ws).await.unwrap();
    let jwt = wa_server::jwt::sign("sockets-secret", &serde_json::json!({"authorizedRoomIds": [room]}));
    let listen = serde_json::json!({"event": "listen", "roomIds": [room], "jwt": jwt}).to_string();
    admin.send(Message::Text(listen.into())).await.unwrap();
    let first = next(&mut admin).await;
    assert_eq!(first["type"], "MemberJoin");
    assert_eq!(first["data"]["name"], "Old");
    let (new, _) = bot_with_ids(&server, room, "New", 50, 50, token, "tab", "second").await;
    let left = next(&mut admin).await;
    assert_eq!(left["type"], "MemberLeave");
    assert_eq!(left["data"]["uuid"], first["data"]["uuid"]);
    let second = next(&mut admin).await;
    assert_eq!(second["type"], "MemberJoin");
    assert_eq!(second["data"]["name"], "New");
    assert_eq!(second["data"]["uuid"], first["data"]["uuid"]);
    old.close().await;
    new.close().await;
    assert_eq!(next(&mut admin).await, left);
}

#[tokio::test]
async fn admin_bans_reach_only_authorized_remote_rooms_in_the_requested_world_once() {
    use futures_util::SinkExt;
    use serde_json::json;
    use tokio_tungstenite::tungstenite::Message;
    use wa_server::room_actor::RoomCmd;

    let shared =
        [("SECRET_KEY", "test"), ("SERVER_MODERATION_TOKEN", "reader"), ("SERVER_MODERATION_BAN_TOKEN", "writer")];
    let (_, _, peer) = start_state(&shared).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let routes = wa_server::moderation_peers::listener(&peer).unwrap().1;
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let mut vars = shared.to_vec();
    vars.extend([("SERVER_MODERATION_PEERS", address.as_str()), ("ADMIN_SOCKETS_TOKEN", "admin")]);
    let (server, _, state) = start_state(&vars).await;
    let target = "https://play.test/@/org/world/remote";
    let sibling = "https://play.test/@/org/other/remote";
    let unlisted = "https://play.test/@/org/world/unlisted";
    let mailbox = |id| {
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        (peer.rooms.get_or_spawn(id, || tx), rx)
    };
    let (_target, mut actions) = mailbox(target);
    let (_sibling, other) = mailbox(sibling);
    let (_unlisted, hidden) = mailbox(unlisted);
    let url = format!("{}/ws/admin/rooms", server.replacen("http", "ws", 1));
    let (mut admin, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    // The seventeenth target must still receive the action when the first mailbox is full.
    let blocked = "https://play.test/@/org/world/blocked";
    let (tx, _busy) = tokio::sync::mpsc::channel(1);
    tx.try_send(RoomCmd::Refresh).unwrap();
    let _busy_room = peer.rooms.get_or_spawn(blocked, || tx);
    let mut authorized = vec![blocked.to_owned()];
    authorized.extend((1..16).map(|i| format!("https://play.test/@/org/world/empty-{i}")));
    authorized.extend([target.to_owned(), target.to_owned(), sibling.to_owned()]);
    let jwt = wa_server::jwt::sign("admin", &json!({"authorizedRoomIds":authorized}));
    let ban = json!({"event":"banned", "jwt":jwt, "world":"world", "message":{"userUuid":"bob","message":"Spam"}});
    admin.send(Message::Text(ban.to_string().into())).await.unwrap();
    // The socket reads the next command only after all deliveries have completed.
    admin.send(Message::Text("{}".into())).await.unwrap();
    assert_eq!(next(&mut admin).await["type"], "Error");
    assert!(matches!(actions.try_recv(), Ok(RoomCmd::Kick { uuid, reason, banned: true })
        if uuid == "bob" && reason == "Spam"));
    assert!(actions.is_empty() && other.is_empty() && hidden.is_empty());
    assert_eq!(state.rooms.count(), 0);
}

#[tokio::test]
async fn the_admin_socket_watches_rooms_and_bans_from_a_whole_world() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let server = start_with(&[("SECRET_KEY", "test"), ("ADMIN_SOCKETS_TOKEN", "sockets-secret")]).await.0;
    let room = "http://play.test/@/acme/world/lobby";
    let (_alice, _ia) = bot(&server, room, "Alice", 100, 100).await;

    let ws = format!("{}/ws/admin/rooms", server.replacen("http", "ws", 1));
    let (mut admin, _) = tokio_tungstenite::connect_async(&ws).await.unwrap();
    let jwt = wa_server::jwt::sign("sockets-secret", &serde_json::json!({"authorizedRoomIds": [room]}));
    let listen = serde_json::json!({"event": "listen", "roomIds": [room], "jwt": jwt}).to_string();
    admin.send(Message::Text(listen.clone().into())).await.unwrap();
    // Who is there already, then who comes.
    let first = next(&mut admin).await;
    assert_eq!(
        (first["type"].as_str(), first["data"]["name"].as_str(), first["data"]["roomId"].as_str()),
        (Some("MemberJoin"), Some("Alice"), Some(room))
    );
    // A repeated listen refreshes the snapshot but must leave only one live subscription.
    admin.send(Message::Text(listen.into())).await.unwrap();
    assert_eq!(next(&mut admin).await, first);
    let (_bob, mut ib) = bot(&server, room, "Bob", 3000, 3000).await;
    let second = next(&mut admin).await;
    assert_eq!(second["data"]["name"], "Bob");
    let bob_uuid = second["data"]["uuid"].as_str().unwrap().to_owned();

    // A ban for the world reaches the rooms of that world the token covers.
    let ban = serde_json::json!({"event": "banned", "world": "world", "message": {"userUuid": bob_uuid, "message": "Spam"}, "jwt": jwt});
    admin.send(Message::Text(ban.to_string().into())).await.unwrap();
    let banned = ib
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::BanUserMessage(b)) => Some((b.r#type.clone(), b.message.clone())),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(banned, ("banned".to_owned(), "Spam".to_owned()));
    assert_eq!(next(&mut admin).await["type"], "MemberLeave");

    // A room the token does not cover: refused, the socket closed (1008).
    let other = serde_json::json!({"event": "listen", "roomIds": ["http://play.test/@/other/w/r"], "jwt": jwt});
    admin.send(Message::Text(other.to_string().into())).await.unwrap();
    assert_eq!(next(&mut admin).await["type"], "Error");
    let closed = tokio::time::timeout(WAIT, admin.next()).await.unwrap();
    assert!(matches!(closed, Some(Ok(Message::Close(Some(ref f)))) if u16::from(f.code) == 1008), "{closed:?}");
}

/// An admin that takes analytics: each batch's events are kept, and a batch with an event marked "bad" is
/// refused (422), as the admin's validation would.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn analytics_reach_the_admin_signed_checked_and_with_the_connection_session() {
    use pb::client_to_server_message::Message as M;
    let vars =
        [("SECRET_KEY", "test"), ("ANALYTICS_FLUSH_INTERVAL_MS", "100"), ("CLIENT_DISCONNECTION_RETENTION_MS", "0")];
    let config = Config::load(Env::new(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())).unwrap();
    let mut state = AppState::new(config);
    let (admin_url, got) = analytics_admin().await;
    let caps = serde_json::json!({"api/analytics/events-batch": "v1"});
    let admin = wa_server::admin_api::AdminApi::with(&admin_url, "tok", caps, reqwest::Client::new());
    state.analytics = wa_server::analytics::Analytics::new(&state.config, &admin, reqwest::Client::new());
    state.analytics.as_ref().unwrap().spawn(&state.config);
    state.admin = Some(admin);
    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(play, router(state)).await });

    let (mut alice, _ia) = bot(&server, "http://play.test/@/acme/world/lobby", "Alice", 100, 100).await;
    tokio::time::timeout(WAIT, async {
        while !got.lock().iter().any(|e| e["eventName"] == "user.connected") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("an idle player must be counted at join");
    let event = |name: &str, source: &str, id: &str, props: serde_json::Value| pb::AnalyticsEventMessage {
        event_name: name.into(),
        source: source.into(),
        client_event_time_ms: 1_760_000_000_000,
        event_id: id.into(),
        properties: Some(wa_server::wire::json_to(&props)),
    };
    let events = vec![
        event("onboarding.woka_validated", "front", "e1", serde_json::json!({"scene": "woka"})),
        // Signed by the server only, unknown, refused by the admin: none of them is stored.
        event("user.connected", "front", "e2", serde_json::json!({})),
        event("no.such.event", "front", "e3", serde_json::json!({})),
        event("onboarding.woka_validated", "front", "e4", serde_json::json!({"scene": "x", "bad": true})),
        event(
            "timed_event.open",
            "front",
            "o",
            serde_json::json!({
                "handle": "h1",
                "eventName": "cowebsite.closed",
                "properties": {
                    "kind": "website", "url": "https://example.org", "targetUrl": "https://example.org",
                    "mediaKind": "website", "triggerProperty": "openWebsite", "schemaVersion": 1
                }
            }),
        ),
        // A client interval cannot end the server-owned connection session.
        event("timed_event.close", "front", "early", serde_json::json!({"handle":"connection"})),
        event("timed_event.close", "front", "c", serde_json::json!({"handle": "h1", "endReason": "left_area"})),
    ];
    alice.send(M::AnalyticsEventReportMessage(pb::AnalyticsEventReportMessage { events })).await.unwrap();
    alice.close().await;

    let names =
        || got.lock().iter().map(|e| e["eventName"].as_str().unwrap_or_default().to_owned()).collect::<Vec<_>>();
    let deadline = std::time::Instant::now() + WAIT;
    while !names().contains(&"user.disconnected".to_owned()) && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut seen = names();
    seen.sort();
    assert_eq!(
        seen,
        ["cowebsite.closed", "cowebsite.opened", "onboarding.woka_validated", "user.connected", "user.disconnected"]
    );
    let all = got.lock().clone();
    let by = |n: &str| all.iter().find(|e| e["eventName"] == n).unwrap().clone();
    let front = by("onboarding.woka_validated");
    assert_eq!(
        (front["source"].as_str(), front["userUuid"].as_str(), front["world"].as_str()),
        (Some("front"), Some("uuid-a"), Some("acme"))
    );
    assert_eq!(front["clientEventTime"], "2025-10-09T08:53:20.000Z");
    assert_eq!(front["spaceUserId"], format!("{}_{}", front["roomId"].as_str().unwrap(), front["userId"]));
    let closed = by("cowebsite.closed");
    assert_eq!(
        (closed["source"].as_str(), closed["properties"]["endReason"].as_str()),
        (Some("pusher"), Some("closed_by_client"))
    );
    assert_eq!(closed["properties"]["kind"], "website");
    let session = by("user.disconnected");
    assert_eq!(session["properties"]["disconnectReason"], "socket_closed");
    assert!(
        session["properties"]["durationSeconds"].is_u64() && session["properties"]["connectedAt"].is_string(),
        "{session}"
    );
}

#[tokio::test]
async fn an_admin_speaks_to_the_room_and_previews_a_ban_by_ip() {
    let config =
        Config::load(Env::new([("SECRET_KEY", "test")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()))
            .unwrap();
    let mut state = AppState::new(config);
    let (admin_url, _) = fake_admin().await;
    state.admin =
        Some(wa_server::admin_api::AdminApi::with(&admin_url, "tok", serde_json::json!({}), reqwest::Client::new()));
    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(play, router(state)).await });
    let room = "http://play.test/@/acme/world/lobby";
    // The fake admin tags everyone "admin".
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut ib) = bot(&server, room, "Bob", 3000, 3000).await;

    // The announcement names its sender and leads to a place of the same site, or to none.
    for (content, join_url, received) in [
        ("{\"ops\":[]}", "#moveTo=stage", "http://play.test/@/acme/world/lobby#moveTo=stage"),
        ("elsewhere", "https://evil.test/#moveTo=stage", ""),
    ] {
        let global = pb::PlayGlobalMessage {
            r#type: "message".into(),
            content: content.into(),
            broadcast_to_world: false,
            join_url: join_url.into(),
        };
        alice.send(pb::client_to_server_message::Message::PlayGlobalMessage(global)).await.unwrap();
        let got = ib
            .expect(WAIT, |m| match m {
                Incoming::Top(Top::SendUserMessage(s)) if s.message == content => Some(s.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(
            (got.r#type.as_str(), got.sender_name.as_str(), got.join_url.as_str()),
            ("message", "Alice", received)
        );
        assert!(!got.broadcast_to_world);
    }

    // Without a forwarded address the server does not know Bob's IP: nothing to ban by IP.
    let q = alice
        .query(pb::query_message::Query::BanIpPreviewQuery(pb::BanIpPreviewQuery {
            ban_user_uuid: "admin-uuid-1".into(),
        }))
        .await
        .unwrap();
    let answer = ia.expect(WAIT, answer_to(q)).await.unwrap();
    assert!(
        matches!(
            answer,
            pb::answer_message::Answer::BanIpPreviewAnswer(pb::BanIpPreviewAnswer { ip_known: false, .. })
        ),
        "{answer:?}"
    );
}

#[tokio::test]
async fn the_debug_routes_of_the_back_answer_with_its_token() {
    let server = start_with(&[("SECRET_KEY", "test"), ("ADMIN_API_TOKEN", "t")]).await.0;
    let (_alice, _ia) = bot(&server, "http://play.test/_/global/maps.test/e2e.json", "Alice", 100, 100).await;
    let http = reqwest::Client::new();
    let dump = http.get(format!("{server}/dump?token=t")).send().await.unwrap().text().await.unwrap();
    assert!(dump.contains("\"name\":\"Alice\"") && dump.contains("\"roomUrl\""), "{dump}");
    for query in ["token=no", "token=t&token=t", "token=t&token=no", "token=no&token=t"] {
        assert_eq!(http.get(format!("{server}/dump?{query}")).send().await.unwrap().status(), 401);
    }
    let close = |q: &str| http.post(format!("{server}/debug/close-space-connection?token=t{q}")).send();
    assert_eq!(close("&token=t").await.unwrap().status(), 401);
    assert_eq!(close("").await.unwrap().status(), 400);
    assert_eq!(close("&spaceName=one&spaceName=two").await.unwrap().status(), 400);
    assert_eq!(close("&spaceName=nowhere.none").await.unwrap().status(), 500);
}

#[tokio::test]
async fn a_message_of_the_admin_api_is_one_the_front_displays() {
    let server = start_with(&[("SECRET_KEY", "test"), ("ADMIN_API_TOKEN", "t")]).await.0;
    let room = "http://play.test/_/global/maps.test/e2e.json";
    let (_alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let body = serde_json::json!({"text": "Closing in 5 minutes", "type": "message", "targets": [room]});
    let sent = reqwest::Client::new()
        .post(format!("{server}/message"))
        .header("Authorization", "t")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 200);
    let got = ia
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::SendUserMessage(s)) => Some(s.clone()),
            _ => None,
        })
        .await
        .unwrap();
    // The type the front shows; no sender and no place, since no player sent it.
    assert_eq!((got.r#type.as_str(), got.message.as_str()), ("message", "Closing in 5 minutes"));
    assert!(got.sender_name.is_empty() && got.sender_textures.is_empty() && got.join_url.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn map_replaced_load_does_not_steal_pending_refresh_load() {
    use tokio::sync::Notify;

    async fn group(actor: &wa_server::room_actor::RoomHandle) -> Option<String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor.send(wa_server::room_actor::RoomCmd::Group(reply)).await.ok()?;
        answer.await.ok().flatten()
    }
    async fn moderator_tag(actor: &wa_server::room_actor::RoomHandle, space: String) -> Option<String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor.send(wa_server::room_actor::RoomCmd::ModeratorTag { space, reply }).await.ok()?;
        answer.await.ok().flatten()
    }

    let dir = std::env::temp_dir().join(format!("wa-rust-replaced-vs-refresh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let wam = |tag: &str| {
        format!(
            r#"{{"version":"2.1.0","mapUrl":"./a.tmj","areas":[{{"id":"meeting","name":"","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":[{{"id":"moderation","type":"livekitRoomProperty","roomName":"Board","livekitRoomAdminTag":"{tag}"}}]}}],"entities":{{}},"entityCollections":[]}}"#
        )
    };
    std::fs::write(dir.join("maps/a.wam"), wam("old-chair")).unwrap();
    std::fs::write(dir.join("maps/a.tmj"), r#"{"layers":[]}"#).unwrap();

    let details = std::sync::Arc::new(parking_lot::Mutex::new(serde_json::json!({
        "group": "old-world",
        "wamUrl": "http://maps.test/maps/a.wam",
    })));
    let next_details = details.clone();
    let map_requested = std::sync::Arc::new(Notify::new());
    let map_requested_admin = map_requested.clone();
    let admin_app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "status": "ok", "email": null, "userUuid": "refresh-user", "tags": ["member"],
                    "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                    "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": true,
                }))
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(move || {
                map_requested_admin.notify_one();
                let details = next_details.clone();
                async move { axum::Json(details.lock().clone()) }
            }),
        );
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    let (stop_admin, admin_stopped) = tokio::sync::oneshot::channel();
    let admin_server = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async {
                let _ = admin_stopped.await;
            })
            .await
            .unwrap();
    });

    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("STORAGE_DIRECTORY".to_owned(), dir.to_str().unwrap().to_owned()),
            ("ADMIN_API_TOKEN".to_owned(), "refresh-token".to_owned()),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "remote-admin-token",
        serde_json::json!({}),
        reqwest::Client::new(),
    ));
    let play_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play_listener.local_addr().unwrap());
    let (stop_play, play_stopped) = tokio::sync::oneshot::channel();
    let play_app = router(state.clone());
    let play_server = tokio::spawn(async move {
        axum::serve(play_listener, play_app)
            .with_graceful_shutdown(async {
                let _ = play_stopped.await;
            })
            .await
            .unwrap();
    });

    let room_url = "http://play.test/@/acme/world/lobby";
    let (alice, mut inbox) = bot(&server, room_url, "Alice", 100, 100).await;
    let actor = state.rooms.get(room_url).expect("the connected room should be active");
    assert_eq!(group(&actor).await.as_deref(), Some("old-world"));
    inbox.clear();

    // Hold storage writes so MapChange::Replaced's Pending::Load stays in flight while Refresh queues its load.
    let held = state.storage.hold_writes().await;
    actor
        .send(wa_server::room_actor::RoomCmd::MapFiles(wa_server::map_storage::MapChange::Replaced(
            "maps/a.wam".into(),
        )))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    std::fs::write(dir.join("maps/a.wam"), wam("new-chair")).unwrap();
    *details.lock() = serde_json::json!({
        "group": "refreshed-world",
        "wamUrl": "http://maps.test/maps/a.wam",
    });
    let response = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    tokio::time::timeout(WAIT, map_requested.notified()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(held);

    inbox
        .expect(WAIT, {
            let mut count = 0;
            move |m| {
                if matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))) {
                    count += 1;
                }
                (count == 2).then_some(())
            }
        })
        .await
        .unwrap();
    let refreshes: Vec<_> = inbox
        .seen()
        .iter()
        .filter_map(|m| match m {
            Incoming::Top(Top::RefreshRoomMessage(r)) => Some((r.version_number, r.time_to_refresh)),
            _ => None,
        })
        .collect();
    assert_eq!(
        refreshes,
        [(0, Some(30)), (2, None)],
        "MapChange::Replaced load must emit Outcome::Reloaded before admin refresh emits version 2"
    );
    assert_eq!(group(&actor).await.as_deref(), Some("refreshed-world"));
    let meeting = wa_core::wam::slugify_jitsi_room_name("Board", room_url);
    assert_eq!(moderator_tag(&actor, meeting).await.as_deref(), Some("new-chair"));

    drop(actor);
    alice.close().await;
    let _ = stop_play.send(());
    let _ = stop_admin.send(());
    play_server.await.unwrap();
    admin_server.await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn map_deleted_clears_pending_refresh_load_and_triggers_queued_refresh() {
    use pb::edit_map_message::Message as E;
    use tokio::sync::{Notify, Semaphore};

    async fn group(actor: &wa_server::room_actor::RoomHandle) -> Option<String> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor.send(wa_server::room_actor::RoomCmd::Group(reply)).await.ok()?;
        answer.await.ok().flatten()
    }

    let dir = std::env::temp_dir().join(format!("wa-rust-deleted-refresh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let wam = |map: &str| {
        format!(r#"{{"version":"2.1.0","mapUrl":"./{map}.tmj","areas":[],"entities":{{}},"entityCollections":[]}}"#)
    };
    std::fs::write(dir.join("maps/a.wam"), wam("a")).unwrap();
    std::fs::write(dir.join("maps/b.wam"), wam("b")).unwrap();
    std::fs::write(dir.join("maps/a.tmj"), r#"{"layers":[]}"#).unwrap();
    std::fs::write(dir.join("maps/b.tmj"), r#"{"layers":[]}"#).unwrap();

    let hook_started = std::sync::Arc::new(Notify::new());
    let hook_started_admin = hook_started.clone();
    let hook_release = std::sync::Arc::new(Semaphore::new(0));
    let hook_release_admin = hook_release.clone();
    let map_requested = std::sync::Arc::new(Notify::new());
    let map_requested_admin = map_requested.clone();
    let details = std::sync::Arc::new(parking_lot::Mutex::new(serde_json::json!({
        "group": "old-world",
        "wamUrl": "http://maps.test/maps/a.wam",
    })));
    let next_details = details.clone();

    let admin_app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "status": "ok", "email": null, "userUuid": "refresh-user", "tags": ["member"],
                    "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                    "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": true,
                }))
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(move || {
                map_requested_admin.notify_one();
                let details = next_details.clone();
                async move { axum::Json(details.lock().clone()) }
            }),
        )
        .route(
            "/roomArea",
            axum::routing::post(move || {
                let started = hook_started_admin.clone();
                let release = hook_release_admin.clone();
                async move {
                    started.notify_one();
                    let permit = release.acquire().await.unwrap();
                    permit.forget();
                    axum::Json(serde_json::json!({}))
                }
            }),
        );
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    let (stop_admin, admin_stopped) = tokio::sync::oneshot::channel();
    let admin_server = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async {
                let _ = admin_stopped.await;
            })
            .await
            .unwrap();
    });

    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("STORAGE_DIRECTORY".to_owned(), dir.to_str().unwrap().to_owned()),
            ("ADMIN_API_TOKEN".to_owned(), "refresh-token".to_owned()),
            ("ENABLE_MAP_EDITOR".to_owned(), "true".to_owned()),
            ("WHITELISTED_RESOURCE_URLS".to_owned(), admin_url.clone()),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "remote-admin-token",
        serde_json::json!({}),
        reqwest::Client::new(),
    ));
    let play_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play_listener.local_addr().unwrap());
    let (stop_play, play_stopped) = tokio::sync::oneshot::channel();
    let play_app = router(state.clone());
    let play_server = tokio::spawn(async move {
        axum::serve(play_listener, play_app)
            .with_graceful_shutdown(async {
                let _ = play_stopped.await;
            })
            .await
            .unwrap();
    });

    let room_url = "http://play.test/@/acme/world/lobby";
    let (mut alice, mut inbox) = bot(&server, room_url, "Alice", 100, 100).await;
    let actor = state.rooms.get(room_url).expect("the connected room should be active");
    assert_eq!(group(&actor).await.as_deref(), Some("old-world"));

    // Start an async edit so Refresh's Pending::Load sits in MapFile.queue.
    let prop = serde_json::json!({
        "id": "hook-prop",
        "type": "matrixRoomPropertyData",
        "shouldOpenAutomatically": true,
        "displayName": "Hook",
        "resourceUrl": format!("{admin_url}/roomArea"),
        "serverData": {}
    });
    let area = pb::CreateAreaMessage {
        id: "held-area".into(),
        width: 32,
        height: 32,
        properties: vec![wa_server::wire::json_to(&prop)],
        ..Default::default()
    };
    alice.send(edit("cmd-hold", E::CreateAreaMessage(area))).await.unwrap();
    tokio::time::timeout(WAIT, hook_started.notified()).await.unwrap();

    // First refresh sets pending_refresh_load while its Pending::Load waits in queue behind the edit.
    *details.lock() = serde_json::json!({
        "group": "first-refresh-world",
        "wamUrl": "http://maps.test/maps/a.wam",
    });
    let r1 = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), reqwest::StatusCode::OK);
    tokio::time::timeout(WAIT, map_requested.notified()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Second refresh queues refresh_again while pending_refresh_load is active.
    *details.lock() = serde_json::json!({
        "group": "recovered-world",
        "wamUrl": "http://maps.test/maps/b.wam",
    });
    let r2 = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), reqwest::StatusCode::OK);

    // Deleting the map clears the queue (dropping the first Pending::Load); refresh must not wedge.
    actor
        .send(wa_server::room_actor::RoomCmd::MapFiles(wa_server::map_storage::MapChange::Deleted("maps/a.wam".into())))
        .await
        .unwrap();
    hook_release.add_permits(1);

    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::DeleteMapMessage(_))).then_some(())).await.unwrap();
    tokio::time::timeout(WAIT, async {
        while group(&actor).await.as_deref() != Some("recovered-world") {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("MapChange::Deleted must clear pending_refresh_load and trigger refresh_again");

    drop(actor);
    alice.close().await;
    let _ = stop_play.send(());
    let _ = stop_admin.send(());
    play_server.await.unwrap();
    admin_server.await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn debug_dump_tracks_space_membership_per_tab_without_exposing_session_data() {
    use serde_json::{Value, json};
    let server = start_with(&[("SECRET_KEY", "test"), ("ADMIN_API_TOKEN", "t")]).await.0;
    let room = "http://play.test/meeting";
    let (mut alice, mut inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (bob, _) = bot(&server, room, "Bob", 500, 100).await;
    let http = reqwest::Client::new();
    let dump = async || {
        let response = http.get(format!("{server}/dump?token=t")).send().await.unwrap();
        assert_eq!(response.headers()["content-type"], "text/plain; charset=utf-8");
        let rooms = response.json::<Value>().await.unwrap();
        assert_eq!(rooms[0]["spacesComplete"], true);
        let mut users = rooms[0]["users"].as_array().unwrap().clone();
        users.sort_by_key(|u| u["name"].as_str().unwrap().to_owned());
        assert_eq!(users.len(), 2);
        for user in &users {
            assert!(
                user.as_object()
                    .unwrap()
                    .keys()
                    .all(|k| matches!(k.as_str(), "uuid" | "name" | "spaceUserId" | "spaces"))
            );
        }
        users
    };
    for name in ["stage", "hall"] {
        let query = alice.join_space(name, &[]).await.unwrap();
        assert!(matches!(
            inbox.expect(WAIT, answer_to(query)).await.unwrap(),
            pb::answer_message::Answer::JoinSpaceAnswer(_)
        ));
    }
    let users = dump().await;
    assert_eq!(users[0]["spaceUserId"], alice.space_user_id());
    assert_eq!(users[0]["spaces"], json!(["http://play.test.hall", "http://play.test.stage"]));
    assert_eq!(users[1]["spaceUserId"], bob.space_user_id());
    assert_eq!(users[1]["spaces"], json!([]));
    let query = alice
        .query(pb::query_message::Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "stage".into() }))
        .await
        .unwrap();
    assert!(matches!(
        inbox.expect(WAIT, answer_to(query)).await.unwrap(),
        pb::answer_message::Answer::LeaveSpaceAnswer(_)
    ));
    assert_eq!(dump().await[0]["spaces"], json!(["http://play.test.hall"]));
}

#[tokio::test]
async fn global_admin_requests_share_one_deadline_across_full_room_mailboxes() {
    use serde_json::{Value, json};
    use wa_server::room_actor::RoomCmd;
    let (server, _, state) = start_state(&[("SECRET_KEY", "test"), ("ADMIN_API_TOKEN", "t")]).await;
    let room = "http://play.test/available";
    let (_player, mut inbox) = bot(&server, room, "Available", 100, 100).await;
    let (full, _space_inbox) = tokio::sync::mpsc::channel(1);
    let busy_space = state.spaces.get_or_spawn("busy", || full);
    assert!(busy_space.try_send(wa_server::space_actor::SpaceCmd::Watch { id: "busy".into() }).is_ok());
    let mut stalled = Vec::new();
    for index in 0..3 {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let handle = state.rooms.get_or_spawn(&format!("stalled-{index}"), || tx);
        assert!(handle.try_send(RoomCmd::WorldFull).is_ok());
        stalled.push((handle, rx));
    }

    let http = reqwest::Client::new();
    let broadcast = http
        .post(format!("{server}/global/event"))
        .header("Authorization", "t")
        .json(&json!({"name":"notice","data":{"text":"ready"}}))
        .send();
    let count = http.get(format!("{server}/rooms")).header("Authorization", "t").send();
    let dump = http.get(format!("{server}/dump?token=t")).send();
    let (sent, counts, users) =
        tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(broadcast, count, dump) })
            .await
            .expect("full room mailboxes must not extend the one-second deadline");
    assert_eq!(sent.unwrap().text().await.unwrap(), "ok");
    assert_eq!(counts.unwrap().json::<Value>().await.unwrap(), json!({(room):1}));
    let users = users.unwrap().json::<Value>().await.unwrap();
    assert_eq!(users.as_array().unwrap().len(), 1);
    assert_eq!(users[0]["users"][0]["name"], "Available");
    assert_eq!(users[0]["spacesComplete"], false);
    assert_eq!(busy_space.capacity(), 0);
    let event = inbox
        .expect(WAIT, |m| match m {
            Incoming::Sub(Sub::ReceivedEventMessage(e)) if e.name == "notice" => Some(e.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(event.sender_id, None);
    assert_eq!(event.data.as_ref().map(wa_server::wire::json_from), Some(json!({"text":"ready"})));
    for (handle, mut rx) in stalled {
        assert!(matches!(rx.try_recv(), Ok(RoomCmd::WorldFull)));
        assert_eq!(handle.capacity(), 1);
    }
}

async fn admin_pair() -> (String, String) {
    super::admin_queries::admin_pair(&[("ADMIN_API_TOKEN", "t")], false).await
}

#[tokio::test]
async fn replica_rejection_keeps_global_delivery_best_effort_and_reports_targeted_failures() {
    use serde_json::json;
    let (server, peer) = super::admin_queries::admin_pair(&[("SERVER_ADMIN_EVENT_TOKEN", "other")], false).await;
    let room = "http://play.test/a";
    let (_local, mut first) = bot(&server, room, "Alice", 100, 100).await;
    let (_remote, mut second) = bot(&peer, room, "Bob", 100, 100).await;
    let client = reqwest::Client::new();
    for (path, body, status) in [
        ("global/event", json!({"name":"notice"}), 200),
        ("room/refresh", json!({"roomId":room}), 503),
        (
            "external-module/event",
            json!({"data":{"roomId":room,"recipientUuid":"bob","moduleId":"test","message":{}}}),
            500,
        ),
    ] {
        let response = client
            .post(format!("{server}/{path}"))
            .header("Authorization", "fixture")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if path == "external-module/event" {
            assert_eq!(
                response.json::<serde_json::Value>().await.unwrap(),
                json!({"cause":"External module delivery incomplete"})
            );
        }
    }
    let notice =
        |m: &Incoming| matches!(m,Incoming::Sub(Sub::ReceivedEventMessage(e)) if e.name=="notice").then_some(());
    first.expect(WAIT, notice).await.unwrap();
    assert!(second.expect(Duration::from_millis(200), notice).await.is_err());
}

#[tokio::test]
async fn replica_room_counts_include_all_sessions_at_the_same_url() {
    use serde_json::{Value, json};
    let (server, peer) = admin_pair().await;
    let room = "http://play.test/a";
    let other = "http://play.test/b";
    let (_a, _first) = bot(&server, room, "Alice", 100, 100).await;
    let (_b, _second) = bot(&peer, room, "Bob", 100, 100).await;
    let (_c, _third) = bot(&peer, other, "Carol", 100, 100).await;
    let counts =
        reqwest::Client::new().get(format!("{server}/rooms")).header("Authorization", "t").send().await.unwrap();
    assert_eq!(counts.json::<Value>().await.unwrap(), json!({(room):2,(other):1}));
}

#[tokio::test]
async fn replica_refresh_reaches_only_the_requested_room() {
    let (server, peer) = super::admin_queries::admin_pair(&[("ADMIN_API_TOKEN", "t")], true).await;
    let room = "http://play.test/a";
    let (_a, mut first) = bot(&server, room, "Alice", 100, 100).await;
    let (_b, mut second) = bot(&peer, room, "Bob", 100, 100).await;
    let (_c, mut other) = bot(&peer, "http://play.test/b", "Carol", 100, 100).await;
    let response = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "t")
        .json(&serde_json::json!({"roomId":room}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let refreshed = |m: &Incoming| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(());
    first.expect(WAIT, refreshed).await.unwrap();
    second.expect(WAIT, refreshed).await.unwrap();
    assert!(other.expect(Duration::from_millis(200), refreshed).await.is_err());
}

#[tokio::test]
async fn global_admin_events_preserve_null_and_report_invalid_names() {
    use serde_json::{Value, json};
    let (server, peer) = admin_pair().await;
    let (_alice, mut first) = bot(&server, "http://play.test/a", "Alice", 100, 100).await;
    let (_bob, mut second) = bot(&peer, "http://play.test/b", "Bob", 100, 100).await;
    let http = reqwest::Client::new();
    let post =
        |body: Value| http.post(format!("{server}/global/event")).header("Authorization", "t").json(&body).send();
    for body in [json!({"name":"explicit","data":null}), json!({"name":"omitted"})] {
        assert_eq!(post(body).await.unwrap().status(), 200);
    }
    for inbox in [&mut first, &mut second] {
        inbox
            .expect(WAIT, |m| {
                matches!(m, Incoming::Sub(Sub::ReceivedEventMessage(e)) if e.name == "omitted").then_some(())
            })
            .await
            .unwrap();
        let events: Vec<_> = inbox
            .seen()
            .iter()
            .filter_map(|m| match m {
                Incoming::Sub(Sub::ReceivedEventMessage(e)) => {
                    Some((e.name.as_str(), e.data.as_ref().map(wa_server::wire::json_from), e.sender_id))
                }
                _ => None,
            })
            .collect();
        assert_eq!(events, [("explicit", Some(Value::Null), None), ("omitted", None, None)]);
    }
    for (body, reason) in [
        (json!({}), "Parameter name: Required"),
        (json!({"name":42}), "Parameter name: Expected string, received number"),
        (json!([]), "Parameter : Expected object, received array"),
    ] {
        let response = post(body).await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(response.json::<Value>().await.unwrap(), json!([reason]));
    }
}

#[tokio::test]
async fn targeted_admin_requests_expire_without_delivering_late_to_full_rooms() {
    use serde_json::json;
    use wa_server::room_actor::RoomCmd;

    let (server, _, state) = start_state(&[("SECRET_KEY", "test"), ("ADMIN_API_TOKEN", "t")]).await;
    let (tx, mut busy) = tokio::sync::mpsc::channel(1);
    let handle = state.rooms.get_or_spawn("busy", || tx);
    handle.try_send(RoomCmd::WorldFull).unwrap();
    let (tx, mut ready) = tokio::sync::mpsc::channel(2);
    let _ready = state.rooms.get_or_spawn("ready", || tx);
    let http = reqwest::Client::new();
    let requests = [
        ("room/refresh", json!({"roomId":"busy"})),
        (
            "external-module/event",
            json!({"data":{"roomId":"busy","moduleId":"notes","recipientUuid":"alice","message":{}}}),
        ),
        ("message", json!({"text":"Notice","type":"message","targets":["busy","ready"]})),
        ("message", json!({"text":"","type":"capacity","targets":["ready","busy"]})),
    ];
    let sends = requests
        .into_iter()
        .map(|(path, body)| http.post(format!("{server}/{path}")).header("Authorization", "t").json(&body).send());
    let responses = tokio::time::timeout(Duration::from_secs(3), futures_util::future::join_all(sends))
        .await
        .expect("one busy room must not keep targeted Admin requests open");
    for result in responses {
        let response = result.unwrap();
        assert_eq!(response.status(), 503);
        assert_eq!(
            response.text().await.unwrap(),
            "Room delivery timed out. Some targets may have received the command."
        );
    }
    let delivered = [ready.try_recv().unwrap(), ready.try_recv().unwrap()];
    assert!(delivered.iter().any(|cmd| matches!(cmd, RoomCmd::AdminMessage(m) if m.message == "Notice")));
    assert!(delivered.iter().any(|cmd| matches!(cmd, RoomCmd::WorldFull)));
    assert!(matches!(busy.try_recv(), Ok(RoomCmd::WorldFull)));
    let retry = http
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "t")
        .json(&json!({"roomId":"busy"}))
        .send()
        .await
        .unwrap();
    assert_eq!(retry.status(), 200);
    assert!(matches!(busy.try_recv(), Ok(RoomCmd::Refresh)));
    assert_eq!(handle.capacity(), 1);
    let inactive = http
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "t")
        .json(&json!({"roomId":"inactive"}))
        .send()
        .await
        .unwrap();
    assert_eq!(inactive.status(), 200);
    assert!(state.rooms.get("inactive").is_none());
}

#[tokio::test]
async fn targeted_announcements_reach_ready_rooms_before_a_busy_target_recovers() {
    use wa_server::room_actor::RoomCmd;
    let (server, _, state) = start_state(&[("SECRET_KEY", "test"), ("ADMIN_API_TOKEN", "t")]).await;
    let (tx, mut busy) = tokio::sync::mpsc::channel(1);
    let handle = state.rooms.get_or_spawn("busy", || tx);
    let ready = "http://play.test/ready";
    let (_alice, mut inbox) = bot(&server, ready, "Alice", 100, 100).await;
    let http = reqwest::Client::new();
    for kind in ["message", "capacity"] {
        assert!(handle.try_send(RoomCmd::Refresh).is_ok());
        let post = http
            .post(format!("{server}/message"))
            .header("Authorization", "t")
            .json(&serde_json::json!({"text":"Notice", "type":kind, "targets":["busy","empty",ready,"busy"]}));
        let request = tokio::spawn(post.send());
        inbox
            .expect(WAIT, |message| match message {
                Incoming::Top(Top::SendUserMessage(m)) if kind == "message" && m.message == "Notice" => Some(()),
                Incoming::Top(Top::WorldFullWarningMessage(_)) if kind == "capacity" => Some(()),
                _ => None,
            })
            .await
            .unwrap();
        assert!(matches!(busy.try_recv(), Ok(RoomCmd::Refresh)));
        let response = tokio::time::timeout(WAIT, request).await.unwrap().unwrap().unwrap();
        assert_eq!(response.status(), 200);
        match busy.try_recv() {
            Ok(RoomCmd::AdminMessage(m)) if kind == "message" => assert_eq!(m.message, "Notice"),
            Ok(RoomCmd::WorldFull) if kind == "capacity" => {}
            _ => panic!("missing queued {kind}"),
        }
    }
}

#[tokio::test]
async fn admin_message_validates_all_targets_and_falls_back_only_for_an_empty_legacy_token() {
    use serde_json::json;
    let server = start_with(&[("SECRET_KEY", "test"), ("ADMIN_API_TOKEN", "t")]).await.0;
    let room = "http://play.test/_/global/maps.test/first.json";
    let other = "http://play.test/_/global/maps.test/second.json";
    let (_alice, mut first) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut second) = bot(&server, other, "Bob", 100, 100).await;
    let http = reqwest::Client::new();
    let post = |legacy: &str| {
        http.post(format!("{server}/message")).header("Authorization", "t").header("admin-token", legacy)
    };
    for invalid in [json!({}), json!({"roomId":42}), json!({"roomId":""})] {
        let result =
            http.post(format!("{server}/room/refresh")).header("admin-token", "t").json(&invalid).send().await.unwrap();
        assert_eq!(result.status(), 400);
    }
    let unsupported = json!({"text":"unwanted","type":"other","targets":[room]});
    assert_eq!(post("").json(&unsupported).send().await.unwrap().status(), 400);
    for target in [json!(42), json!("")] {
        let rejected = json!({"text":"unwanted","type":"message","targets":[room, target]});
        assert_eq!(post("").json(&rejected).send().await.unwrap().status(), 400);
    }

    let capacity =
        json!({"text":"","type":"capacity","targets":[room, "http://play.test/_/global/maps.test/empty.json", other]});
    assert_eq!(post("wrong").json(&capacity).send().await.unwrap().status(), 401);
    let accepted = post("").json(&capacity).send().await.unwrap();
    assert_eq!(accepted.status(), 200);
    assert_eq!(accepted.text().await.unwrap(), "ok");
    for inbox in [&mut first, &mut second] {
        inbox
            .expect(WAIT, |m| matches!(m, Incoming::Top(Top::WorldFullWarningMessage(_))).then_some(()))
            .await
            .unwrap();
        assert!(!inbox.seen().iter().any(|m| matches!(m, Incoming::Top(Top::SendUserMessage(_)))));
    }
}

#[tokio::test]
async fn external_module_events_preserve_json_and_reach_only_recipient_tabs_in_the_target_room() {
    use serde_json::json;
    use wa_server::jwt::{Claims, create};
    let (server, peer) = admin_pair().await;
    let room = "http://play.test/_/global/maps.test/first.json";
    let other = "http://play.test/_/global/maps.test/second.json";
    let token = create("test", Claims { identifier: "alice".into(), ..Default::default() });
    let (_alice, mut first) = bot_with_ids(&server, room, "Alice", 50, 50, token.clone(), "one", "first").await;
    let (_tab, mut second) = bot_with_ids(&peer, room, "Alice", 50, 50, token.clone(), "two", "second").await;
    let (_away, mut elsewhere) = bot_with_ids(&peer, other, "Alice", 50, 50, token, "three", "third").await;
    let (_bob, mut bystander) = bot(&peer, room, "Bob", 50, 50).await;
    let http = reqwest::Client::new();
    let post = || http.post(format!("{server}/external-module/event")).header("admin-token", "t");
    let mut body = json!({"data":{"roomId":room,"moduleId":"notes","recipientUuid":"alice"}});
    assert_eq!(post().json(&body).send().await.unwrap().status(), 400);
    for field in ["roomId", "recipientUuid", "moduleId"] {
        for value in [json!(42), json!("")] {
            let mut invalid = body.clone();
            invalid["data"]["message"] = json!(null);
            invalid["data"][field] = value;
            let response = post().json(&invalid).send().await.unwrap();
            assert_eq!(response.status(), 400, "invalid {field}");
        }
    }
    body["data"]["message"] = json!("invalid");
    assert_eq!(post().json(&body).send().await.unwrap().status(), 400);

    let payloads = [json!({"title":"draft"}), json!([1, {"flags":[true, null]}]), json!(null)];
    for payload in &payloads {
        body["data"]["message"] = payload.clone();
        let response = post().json(&body).send().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.text().await.unwrap(), "ok");
    }

    // An ordered room message lets every tab observe all previous deliveries.
    let marker = http
        .post(format!("{server}/message"))
        .header("Authorization", "t")
        .json(&json!({"text":"done","type":"message","targets":[room, other]}))
        .send()
        .await
        .unwrap();
    assert_eq!(marker.status(), 200);
    for (inbox, targeted) in [(&mut first, true), (&mut second, true), (&mut elsewhere, false), (&mut bystander, false)]
    {
        inbox
            .expect(WAIT, |m| matches!(m, Incoming::Top(Top::SendUserMessage(s)) if s.message == "done").then_some(()))
            .await
            .unwrap();
        let received: Vec<_> = inbox
            .seen()
            .iter()
            .filter_map(|m| match m {
                Incoming::Top(Top::ExternalModuleMessage(event)) => {
                    assert_eq!(event.module_id, "notes");
                    assert_eq!(event.recipient_uuid.as_deref(), Some("alice"));
                    assert_eq!(event.room_id.as_deref(), Some(room));
                    Some(wa_server::wire::json_from(event.message.as_ref().expect("explicit protobuf Value")))
                }
                _ => None,
            })
            .collect();
        if targeted {
            assert_eq!(received, payloads);
        } else {
            assert!(received.is_empty());
        }
    }
}

#[tokio::test]
async fn recorded_bans_and_kick_fallbacks_match_admin_access_and_player_notifications() {
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::{Value, json};
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;
    use wa_server::jwt::{Claims, create};

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    let (requests, mut posted) = tokio::sync::mpsc::unbounded_channel();
    let bans = Arc::new(parking_lot::Mutex::new(HashSet::<String>::new()));
    let recorded = bans.clone();
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let loading = Arc::new(tokio::sync::Notify::new());
    let loading_map = loading.clone();
    let finish = Arc::new(tokio::sync::Notify::new());
    let finish_map = finish.clone();
    let admin = Router::new()
        .route("/api/map", get(move |Query(q): Query<HashMap<String, String>>| async move {
            if q["playUri"].ends_with("/loading") {
                loading_map.notify_one();
                finish_map.notified().await;
            }
            Json(json!({"group":"world","mapUrl":"http://127.0.0.1/m.tmj"}))
        }))
        .route(
            "/api/room/access",
            get(move |Query(q): Query<HashMap<String, String>>| async move {
                let id = &q["userIdentifier"];
                if bans.lock().contains(id) {
                    return Json(json!({"status":"error","type":"error","code":"USER_BANNED","title":"Banned",
                    "subtitle":"","details":"You were banned"}));
                }
                let tags = if id == "moderator" { vec!["admin"] } else { vec![] };
                Json(json!({"status":"ok","email":null,"userUuid":id,"tags":tags,"visitCardUrl":null,
                "isCharacterTexturesValid":true,"characterTextures":[],"isCompanionTextureValid":true,"world":"http://play.test/@/org/world/"}))
            }),
        )
        .route(
            "/api/ban",
            post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
                let uuid = body["uuidToBan"].as_str().unwrap().to_owned();
                requests.send((headers, body)).unwrap();
                if uuid.starts_with("delayed-") {
                    gate.notified().await;
                }
                let response = match uuid.as_str() {
                    "empty" | "delayed-empty" => StatusCode::NO_CONTENT.into_response(),
                    "text" => "saved".into_response(),
                    "json" => Json(json!({})).into_response(),
                    "refused" => return Json(json!({"status":"error"})).into_response(),
                    _ => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
                };
                recorded.lock().insert(uuid);
                response
            }),
        );

    let api = wa_server::admin_api::AdminApi::with(&serve(admin).await, "fixture", json!({}), reqwest::Client::new());
    let replica = |peers: &str| {
        let config = Config::load(Env::new(HashMap::from([
            ("SECRET_KEY".into(), "test".into()),
            ("SERVER_MODERATION_TOKEN".into(), "peer-fixture".into()),
            ("SERVER_MODERATION_BAN_TOKEN".into(), "action-fixture".into()),
            ("SERVER_MODERATION_PEERS".into(), peers.into()),
        ])))
        .unwrap();
        let mut state = AppState::new(config);
        state.admin = Some(api.clone());
        state
    };
    let peer = replica("");
    let endpoint = serve(wa_server::moderation_peers::listener(&peer).unwrap().1).await;
    let state = replica(endpoint.strip_prefix("http://").unwrap());
    let proxy = |state: &AppState, address: &'static str| {
        router(state.clone()).layer(axum::middleware::map_request(
            move |mut request: axum::extract::Request| async move {
                request.headers_mut().insert("x-forwarded-for", address.parse().unwrap());
                request
            },
        ))
    };
    let server = serve(proxy(&state, "192.0.2.1")).await;
    let other_server = serve(proxy(&peer, "192.0.2.2")).await;
    let remote = serve(proxy(&state, "192.0.2.2, 192.0.2.3")).await;
    let room = "http://play.test/@/org/world/lobby";
    let token = |id: &str| create("test", Claims { identifier: id.into(), ..Default::default() });
    let (mut moderator, _inbox) = bot_with_ids(&server, room, "Mod", 50, 50, token("moderator"), "mod", "mod").await;
    let http = reqwest::Client::new();
    for (uuid, reason, expected) in [
        ("empty", "  ", "banned"),
        ("text", "  spam  ", "banned"),
        ("json", "spam", "banned"),
        ("refused", " spam ", "kicked"),
        ("unavailable", "spam", "kicked"),
        ("kick", " spam ", "kicked"),
    ] {
        let (_target, mut inbox) = bot_with_ids(&server, room, "User", 100, 100, token(uuid), uuid, uuid).await;
        let (_peer_tab, mut peer_inbox) =
            bot_with_ids(&other_server, room, "OtherTab", 100, 100, token(uuid), "peer", uuid).await;
        let kick = uuid == "kick";
        moderator
            .send(pb::client_to_server_message::Message::BanPlayerMessage(pb::BanPlayerMessage {
                ban_user_uuid: uuid.into(),
                ban_user_name: "User".into(),
                reason: reason.into(),
                kick,
                by_ip: false,
            }))
            .await
            .unwrap();
        for receiver in [&mut inbox, &mut peer_inbox] {
            let notice = receiver
                .expect(WAIT, |event| match event {
                    Incoming::Top(Top::BanUserMessage(message)) => Some(message.clone()),
                    _ => None,
                })
                .await
                .unwrap();
            assert_eq!(notice.r#type, expected, "{uuid}");
            assert_eq!(notice.message, reason.trim(), "{uuid}");
        }
        if kick {
            assert!(posted.try_recv().is_err());
        } else {
            let (headers, body) = posted.try_recv().unwrap();
            assert_eq!(headers["authorization"], "fixture");
            let message = if uuid == "empty" { "User banned by admin moderator" } else { "spam" };
            assert_eq!(
                body,
                json!({"uuidToBan":uuid,"playUri":room,"name":"User","message":message,"byUserUuid":"moderator"})
            );
        }

        let access: Value = http
            .get(format!("{server}/me"))
            .query(&[("playUri", room), ("token", &token(uuid))])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if expected == "banned" {
            assert_eq!(access["code"], "USER_BANNED");
        } else {
            assert_eq!(access["status"], "ok");
        }
    }

    // A moderator may leave while Admin is deciding whether the ban was stored.
    moderator.close().await;
    let (_blocked, _mailbox) = {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        (state.rooms.get_or_spawn("http://other.test/lobby", || tx), rx)
    };
    // A sibling waiting for its initial map cannot have admitted any sessions.
    let _pending_room = wa_server::room_actor::get_or_spawn(&state, "http://play.test/@/org/world/loading");
    tokio::time::timeout(WAIT, loading.notified()).await.unwrap();
    for (uuid, expected) in [("delayed-empty", "banned"), ("delayed-unavailable", "kicked")] {
        let (mut admin, mut admin_inbox) =
            bot_with_ids(&server, room, "Mod", 50, 50, token("moderator"), uuid, "mod").await;
        let shared = uuid == "delayed-unavailable";
        let origin = if shared { &server } else { &remote };
        let (_target, mut inbox) = bot_with_ids(origin, room, "User", 100, 100, token(uuid), "target", uuid).await;
        let query = admin
            .query(pb::query_message::Query::BanIpPreviewQuery(pb::BanIpPreviewQuery { ban_user_uuid: uuid.into() }))
            .await
            .unwrap();
        let preview = admin_inbox.expect(WAIT, answer_to(query)).await.unwrap();
        let pb::answer_message::Answer::BanIpPreviewAnswer(preview) = preview else {
            panic!("unexpected preview: {preview:?}")
        };
        assert!(preview.ip_known);
        assert_eq!(preview.includes_moderator, shared);
        admin
            .send(pb::client_to_server_message::Message::BanPlayerMessage(pb::BanPlayerMessage {
                ban_user_uuid: uuid.into(),
                reason: "spam".into(),
                by_ip: true,
                ..Default::default()
            }))
            .await
            .unwrap();
        let (_, body) = tokio::time::timeout(WAIT, posted.recv()).await.unwrap().unwrap();
        assert_eq!(body["uuidToBan"], uuid);
        assert_eq!(body.get("ipAddress"), (!shared).then(|| json!("192.0.2.2")).as_ref());
        admin.close().await;
        tokio::time::timeout(WAIT, async {
            loop {
                let users = wa_server::room_actor::world_users(&state, "http://play.test/@/org/world/").await.unwrap();
                if users.len() == 1 && users[0].uuid == uuid {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        release.notify_one();
        let notice = inbox
            .expect(WAIT, |event| match event {
                Incoming::Top(Top::BanUserMessage(message)) => Some(message.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(notice.r#type, expected);
        assert_eq!(notice.message, "spam");
    }

    finish.notify_one();
    let (mut admin, mut inbox) = bot_with_ids(&server, room, "Mod", 50, 50, token("moderator"), "last", "last").await;
    let (_first, _first_inbox) = bot_with_ids(&remote, room, "First", 100, 100, token("multi"), "one", "one").await;
    let other = "http://play.test/@/org/world/other";
    let peer_different = serve(proxy(&peer, "192.0.2.4")).await;
    let _bystander = bot_with_ids(&other_server, other, "Neighbor", 80, 80, token("neighbor"), "n", "n").await;
    let query = admin
        .query(pb::query_message::Query::BanIpPreviewQuery(pb::BanIpPreviewQuery { ban_user_uuid: "multi".into() }))
        .await
        .unwrap();
    let preview = inbox.expect(WAIT, answer_to(query)).await.unwrap();
    assert!(matches!(preview, pb::answer_message::Answer::BanIpPreviewAnswer(answer)
        if answer.ip_known && !answer.includes_moderator && answer.users == [pb::BanIpPreviewUser { name: "Neighbor".into() }]));

    // A second session on a different replica makes the IP ambiguous.
    let _second = bot_with_ids(&peer_different, other, "Second", 100, 100, token("multi"), "two", "two").await;
    let query = admin
        .query(pb::query_message::Query::BanIpPreviewQuery(pb::BanIpPreviewQuery { ban_user_uuid: "multi".into() }))
        .await
        .unwrap();
    let preview = inbox.expect(WAIT, answer_to(query)).await.unwrap();
    assert!(matches!(preview, pb::answer_message::Answer::Error(error)
        if error.message == "Cannot confirm a single address for this account"));
    admin
        .send(pb::client_to_server_message::Message::BanPlayerMessage(pb::BanPlayerMessage {
            ban_user_uuid: "multi".into(),
            by_ip: true,
            ..Default::default()
        }))
        .await
        .unwrap();
    let (_, body) = tokio::time::timeout(WAIT, posted.recv()).await.unwrap().unwrap();
    assert_eq!(body["uuidToBan"], "multi");
    assert!(body.get("ipAddress").is_none());
}

#[tokio::test]
async fn world_user_queries_stop_at_host_and_path_boundaries() {
    let (server, _, state) = start_state(&[("SECRET_KEY", "test")]).await;
    let mut sessions = Vec::new();
    for (host, path, name) in [
        ("play.test", "team", "Alice"),
        ("play.test", "team-2", "Bob"),
        ("play.test.extra", "team", "Carol"),
        ("play.test:8443", "team", "Dan"),
    ] {
        let room = format!("http://{host}/_/{path}/maps.test/office.json");
        sessions.push(bot(&server, &room, name, 100, 100).await);
    }
    // A stalled sibling must not consume the moderation deadline.
    let (tx, _stalled) = tokio::sync::mpsc::channel(1);
    let _handle = state.rooms.get_or_spawn("http://play.test.other/lobby", || tx);
    for (world, expected) in [
        ("http://play.test", vec!["Alice", "Bob"]),
        ("http://play.test/_/team/maps.test/office.json", vec!["Alice"]),
        ("http://play.test/_/team", vec!["Alice"]),
        ("http://play.test/_/team/", vec!["Alice"]),
        ("http://play.test:8443", vec!["Dan"]),
        ("", vec![]),
        ("http://", vec![]),
    ] {
        let users = wa_server::room_actor::world_users(&state, world).await.unwrap();
        let mut names: Vec<_> = users.into_iter().map(|user| user.name).collect();
        names.sort();
        assert_eq!(names, expected, "{world}");
    }
}
