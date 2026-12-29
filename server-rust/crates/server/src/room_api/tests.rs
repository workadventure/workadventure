use super::*;
use crate::config::{Config, Env};
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

const ROOM: &str = "http://play.test/~/maps/room-api.wam";
const WAIT: Duration = Duration::from_secs(5);

fn server() -> Api {
    server_with_retention("30000")
}

fn server_with_retention(retention: &str) -> Api {
    stored_server(retention).0
}

/// A server whose storage holds ROOM's WAM, and the directory of that file.
fn stored_server(retention: &str) -> (Api, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("wa-room-api-{}", uuid::Uuid::new_v4()));
    let maps = root.join("maps");
    std::fs::create_dir_all(&maps).unwrap();
    std::fs::write(maps.join("room-api.wam"), STORED_WAM).unwrap();
    (configured_server(retention, "http://play.test/", root.to_str().unwrap()), maps)
}

fn local_server(retention: &str, front: &str) -> Api {
    configured_server(retention, front, "")
}

fn configured_server(retention: &str, front: &str, storage: &str) -> Api {
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY", "test"),
            ("ROOM_API_SECRET_KEY", "fixture"),
            ("CLIENT_DISCONNECTION_RETENTION_MS", retention),
            ("FRONT_URL", front),
            ("STORAGE_DIRECTORY", storage),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect(),
    ))
    .unwrap();
    Api { state: AppState::new(config), private: false }
}

fn request<T>(body: T) -> Request<T> {
    let mut request = Request::new(body);
    request.metadata_mut().insert("x-api-key", "fixture".parse().unwrap());
    request
}

fn events() -> Request<api::EventRequest> {
    request(api::EventRequest { room: ROOM.into(), name: "notice".into() })
}

async fn broadcast(server: &Api, data: usize, targets: Vec<i32>) {
    server
        .broadcast_event(request(api::DispatchEventRequest {
            room: ROOM.into(),
            name: "notice".into(),
            data: Some(wire::json_to(&json!(data))),
            target_user_ids: targets,
        }))
        .await
        .unwrap();
}

#[tokio::test]
async fn broadcast_reports_a_room_closing_while_the_event_is_queued() {
    let server = server();
    let (tx, mailbox) = mpsc::channel(1);
    let room = server.state.rooms.get_or_spawn(ROOM, || tx);
    room.try_send(RoomCmd::Api(RoomApiCmd::PruneListeners { name: "notice".into() })).unwrap();
    let event = api::DispatchEventRequest { room: ROOM.into(), name: "notice".into(), ..Default::default() };
    let mut call = std::pin::pin!(server.broadcast_event(request(event)));
    tokio::select! {
        biased;
        _ = &mut call => panic!("broadcast completed before enqueueing"),
        _ = std::future::ready(()) => drop(mailbox),
    }
    assert_eq!(timeout(WAIT, call).await.unwrap().unwrap_err().code(), tonic::Code::Unavailable);
}

#[tokio::test]
async fn local_event_dispatch_respects_the_front_origin_and_path() {
    for (front, room, allowed) in [
        ("", ROOM, true),
        ("/", ROOM, true),
        ("http://play.test", ROOM, true),
        ("http://play.test", "http://play.test:8080/~/maps/a.wam", false),
        ("https://play.test:443/team", "https://play.test/team/~/maps/a.wam", true),
        ("https://play.test/team", "https://play.test/teams/~/maps/a.wam", false),
        ("https://play.test/team/", "https://play.test/team/../other/a.wam", false),
        ("/team", "/team/~/maps/a.wam", true),
        ("/team", "/teams/~/maps/a.wam", false),
        ("/team", "https://play.test/team/~/maps/a.wam", false),
        ("https://play.test/team", "https://play.test/team", true),
        ("https://play.test/team", "invalid room", false),
    ] {
        let server = local_server("0", front);
        let (tx, mut mailbox) = mpsc::channel(1);
        let _room = server.state.rooms.get_or_spawn(room, || tx);
        let event = api::DispatchEventRequest { room: room.into(), name: "notice".into(), ..Default::default() };
        let mut call = std::pin::pin!(server.broadcast_event(request(event)));
        if allowed {
            let command = tokio::select! {
                biased;
                _ = &mut call => panic!("broadcast completed before dispatch"),
                command = timeout(WAIT, mailbox.recv()) => command.unwrap(),
            };
            let Some(RoomCmd::Api(RoomApiCmd::Broadcast { reply, .. })) = command else {
                panic!("expected a broadcast");
            };
            reply.send(()).unwrap();
            timeout(WAIT, call).await.unwrap().unwrap();
        } else {
            assert_eq!(call.await.unwrap_err().code(), tonic::Code::PermissionDenied, "{front} {room}");
            assert!(matches!(mailbox.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
        }
    }
}

#[tokio::test]
async fn an_empty_admin_forbidden_response_still_denies_event_dispatch() {
    let app = axum::Router::new()
        .route("/api/room-api/authorization", axum::routing::get(|| async { axum::http::StatusCode::FORBIDDEN }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(axum::serve(listener, app).into_future());
    let mut server = server();
    server.state.admin = Some(crate::admin_api::AdminApi::with(&base, "test", json!({}), reqwest::Client::new()));
    let (room, mut mailbox) = mpsc::channel(1);
    let _handle = server.state.rooms.get_or_spawn(ROOM, || room);
    let event = api::DispatchEventRequest { room: ROOM.into(), name: "notice".into(), ..Default::default() };
    let err = server.broadcast_event(request(event)).await.unwrap_err();
    assert_eq!(err.code(), tonic::Code::PermissionDenied);
    assert_eq!(err.message(), "Room authorization failed");
    assert!(matches!(mailbox.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
    task.abort();
}

#[tokio::test]
async fn event_stream_excludes_targeted_events_and_preserves_the_sender() {
    let server = server();
    let mut stream = server.listen_to_event(events()).await.unwrap().into_inner();
    broadcast(&server, 1, vec![123]).await;
    let room = server.state.rooms.get(ROOM).unwrap();
    for (name, targets) in [("notice", vec![123]), ("unrelated", vec![]), ("notice", vec![])] {
        assert!(
            room.send(RoomCmd::Event {
                sender: Some(42),
                name: name.into(),
                data: Some(wire::json_to(&json!(name))),
                targets,
            })
            .await
            .is_ok()
        );
    }
    broadcast(&server, 2, vec![]).await;
    let player = timeout(WAIT, stream.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(player.sender_id, Some(42));
    assert_eq!(player.data, Some(wire::json_to(&json!("notice"))));
    let api = timeout(WAIT, stream.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(api.sender_id, None);
    assert_eq!(api.data, Some(wire::json_to(&json!(2))));
}

#[tokio::test]
async fn slow_event_stream_drains_then_fails_without_interrupting_other_listeners() {
    let server = server();
    let mut slow = server.listen_to_event(events()).await.unwrap().into_inner();
    let mut live = server.listen_to_event(events()).await.unwrap().into_inner();
    for i in 0..LISTENER_CAPACITY + 2 {
        broadcast(&server, i, vec![]).await;
        let item = timeout(WAIT, live.next()).await.unwrap().unwrap().unwrap();
        assert_eq!(item.data, Some(wire::json_to(&json!(i))));
    }
    for i in 0..LISTENER_CAPACITY {
        let item = timeout(WAIT, slow.next()).await.unwrap().unwrap().unwrap();
        assert_eq!(item.data, Some(wire::json_to(&json!(i))));
    }
    let error = timeout(WAIT, slow.next()).await.unwrap().unwrap().unwrap_err();
    assert_eq!(error.code(), tonic::Code::ResourceExhausted);
    assert!(timeout(WAIT, slow.next()).await.unwrap().is_none());
    drop(slow);
    assert!(server.state.rooms.get(ROOM).is_some());
    drop(live);
    assert!(server.state.rooms.get(ROOM).is_none());
}

#[tokio::test]
async fn dropping_a_variable_stream_closes_the_receiver_and_requests_cleanup_even_when_the_mailbox_is_full() {
    let server = server();
    let (room, mut mailbox) = mpsc::channel(1);
    let handle = server.state.rooms.get_or_spawn(ROOM, || room);
    let stream = server
        .listen_variable(request(api::VariableRequest { room: ROOM.into(), name: "score".into() }))
        .await
        .unwrap()
        .into_inner();
    drop(stream);
    let Some(RoomCmd::Api(RoomApiCmd::ListenVariable { tx, .. })) = mailbox.recv().await else {
        panic!("missing registration");
    };
    assert!(tx.is_closed());
    let Some(RoomCmd::Api(RoomApiCmd::PruneListeners { name })) = timeout(WAIT, mailbox.recv()).await.unwrap() else {
        panic!("missing cleanup");
    };
    assert_eq!(name, "score");
    drop(handle);
}

#[tokio::test]
async fn listener_authorization_runs_before_creating_a_room() {
    let server = server();
    let missing = Request::new(events().into_inner());
    let Err(error) = server.listen_to_event(missing).await else {
        panic!("event stream accepted missing metadata");
    };
    assert_eq!(error.code(), tonic::Code::Unauthenticated);
    let wrong_room =
        request(api::VariableRequest { room: "http://other.test/~/maps/a.wam".into(), name: "test".into() });
    let Err(error) = server.listen_variable(wrong_room).await else {
        panic!("variable stream accepted an unrelated room");
    };
    assert_eq!(error.code(), tonic::Code::PermissionDenied);
    assert_eq!(server.state.rooms.count(), 0);
}

#[tokio::test]
async fn a_queued_save_keeps_the_room_alive_after_the_rpc_is_cancelled() {
    let server = server();
    let rooms = server.state.rooms.clone();
    let (tx, mut mailbox) = mpsc::channel(1);
    let handle = rooms.get_or_spawn(ROOM, || tx);
    let call = tokio::spawn(async move {
        server
            .save_variable(request(api::SaveVariableRequest {
                name: "score".into(),
                room: ROOM.into(),
                value: Some(wire::json_to(&json!(7))),
            }))
            .await
    });
    let command = timeout(WAIT, mailbox.recv()).await.unwrap().unwrap();
    assert!(matches!(command, RoomCmd::Api(RoomApiCmd::Save { .. })));
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    drop(handle);
    assert!(rooms.get(ROOM).is_some(), "the accepted save still needs its original room");
    drop(command);
    assert!(rooms.get(ROOM).is_none());
}

#[tokio::test]
async fn dropping_a_listener_does_not_shorten_the_api_save_retention() {
    for subscribe_before_save in [true, false] {
        let server = server_with_retention("500");
        let score = || request(api::VariableRequest { room: ROOM.into(), name: "score".into() });
        let mut listener = None;
        if subscribe_before_save {
            listener = Some(server.listen_variable(score()).await.unwrap());
        }
        let value = wire::json_to(&json!(7));
        server
            .save_variable(request(api::SaveVariableRequest {
                name: "score".into(),
                room: ROOM.into(),
                value: Some(value.clone()),
            }))
            .await
            .unwrap();
        if !subscribe_before_save {
            listener = Some(server.listen_variable(score()).await.unwrap());
        }
        drop(listener);
        assert_eq!(server.read_variable(score()).await.unwrap().into_inner(), value);
        timeout(WAIT, async {
            while server.state.rooms.count() != 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("subscription cleanup must not leak the room");
    }
}

#[tokio::test]
async fn standalone_save_survives_the_rpc_and_releases_the_idle_room() {
    let server = server_with_retention("500");
    let value = wire::json_to(&json!("saved"));
    server
        .save_variable(request(api::SaveVariableRequest {
            name: "score".into(),
            room: ROOM.into(),
            value: Some(value.clone()),
        }))
        .await
        .unwrap();
    let read =
        server.read_variable(request(api::VariableRequest { room: ROOM.into(), name: "score".into() })).await.unwrap();
    assert_eq!(read.into_inner(), value);

    timeout(WAIT, async {
        while server.state.rooms.count() != 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("an idle RPC-only room must be released");
}

const STORED_WAM: &str =
    r#"{"version":"2.1.0","mapUrl":"./room-api.tmj","areas":[],"entities":{},"entityCollections":[]}"#;

fn variable(name: &str) -> Request<api::VariableRequest> {
    request(api::VariableRequest { room: ROOM.into(), name: name.into() })
}

async fn save(server: &Api, name: &str, value: serde_json::Value) -> Result<(), tonic::Code> {
    let save = api::SaveVariableRequest { room: ROOM.into(), name: name.into(), value: Some(wire::json_to(&value)) };
    timeout(WAIT, server.save_variable(request(save))).await.unwrap().map(|_| ()).map_err(|status| status.code())
}

/// Every variable call reports that the room could not be loaded.
async fn assert_variables_unavailable(server: &Api, case: &str) {
    assert_eq!(save(server, "score", json!(7)).await, Err(tonic::Code::Unknown), "{case}");
    let read = timeout(WAIT, server.read_variable(variable("score"))).await.unwrap();
    assert_eq!(read.map(|_| ()).map_err(|status| status.code()), Err(tonic::Code::Unknown), "{case}");
    let mut variables = server.listen_variable(variable("score")).await.unwrap().into_inner();
    let update = timeout(WAIT, variables.next()).await.expect("a refused variable stream must not stay open");
    assert_eq!(update.unwrap().unwrap_err().code(), tonic::Code::Unknown, "{case}");
    assert!(timeout(WAIT, variables.next()).await.unwrap().is_none(), "{case}");
    let mut notices = server.listen_to_event(events()).await.unwrap().into_inner();
    let event = timeout(WAIT, notices.next()).await.expect("a refused event stream must not stay open");
    assert_eq!(event.unwrap().unwrap_err().code(), tonic::Code::Unknown, "{case}");
}

/// The next calls load the room again, even when something else kept it registered.
async fn assert_variables_recover(server: &Api, case: &str) {
    timeout(WAIT, async {
        while save(server, "score", json!(7)).await.is_err() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{case}: the room did not recover"));
    let read = server.read_variable(variable("score")).await.unwrap();
    assert_eq!(read.into_inner(), wire::json_to(&json!(7)), "{case}");
}

#[tokio::test]
async fn variables_are_refused_until_the_admin_can_describe_the_room() {
    use axum::response::IntoResponse;
    let answer = std::sync::Arc::new(parking_lot::Mutex::new((axum::http::StatusCode::OK, json!(null))));
    let current = answer.clone();
    let app = axum::Router::new()
        .route("/api/room-api/authorization", axum::routing::get(|| async { axum::Json(json!({"success": true})) }))
        .route(
            "/api/map",
            axum::routing::get(move || {
                let (status, body) = current.lock().clone();
                async move { (status, axum::Json(body)).into_response() }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, app).into_future());
    let refused = json!({"status":"error","type":"error","title":"Closed","subtitle":"","code":"CLOSED","details":""});
    for (case, status, body) in [
        ("outage", 503, json!({})),
        ("invalid details", 200, json!({"mapUrl": 7})),
        ("error data", 200, refused),
        ("redirect", 200, json!({"redirectUrl": "http://play.test/other"})),
    ] {
        for held in [false, true] {
            let mut server = server();
            server.state.admin =
                Some(crate::admin_api::AdminApi::with(&base, "test", json!({}), reqwest::Client::new()));
            *answer.lock() = (axum::http::StatusCode::from_u16(status).unwrap(), body.clone());
            let _holder = held.then(|| room_actor::get_or_spawn(&server.state, ROOM));
            assert_variables_unavailable(&server, case).await;
            *answer.lock() = (axum::http::StatusCode::OK, json!({"group": null, "mapUrl": "http://127.0.0.1/map.tmj"}));
            assert_variables_recover(&server, case).await;
        }
    }
}

#[tokio::test]
async fn variables_are_refused_until_the_stored_wam_can_be_read() {
    let tmj = json!({"layers":[{"type":"objectgroup","objects":[{"class":"variable","name":"score"}]}]});
    for (case, broken) in [("missing", None), ("malformed", Some("{")), ("without a map", Some("{}"))] {
        for held in [false, true] {
            let (server, maps) = stored_server("30000");
            std::fs::write(maps.join("room-api.tmj"), tmj.to_string()).unwrap();
            std::fs::remove_file(maps.join("room-api.wam")).unwrap();
            if let Some(broken) = broken {
                std::fs::write(maps.join("room-api.wam"), broken).unwrap();
            }
            let _holder = held.then(|| room_actor::get_or_spawn(&server.state, ROOM));
            assert_variables_unavailable(&server, case).await;
            // The file becomes readable again without a storage notification.
            std::fs::write(maps.join("room-api.wam"), STORED_WAM).unwrap();
            assert_variables_recover(&server, case).await;
            assert_eq!(save(&server, "undeclared", json!(1)).await, Err(tonic::Code::Unknown), "{case}");
        }
    }
}

#[tokio::test]
async fn direct_tmj_rooms_use_stored_variable_declarations() {
    let root = std::env::temp_dir().join(format!("wa-direct-tmj-{}", uuid::Uuid::new_v4()));
    for (scoped, folder) in [("false", "maps"), ("true", "storage.test/maps")] {
        let path = root.join(folder);
        std::fs::create_dir_all(&path).unwrap();
        let map = json!({"layers":[{"type":"objectgroup","objects":[{
            "class":"variable","name":"score","properties":[{"name":"default","value":7}]
        }]}]});
        std::fs::write(path.join("Office A.tmj"), map.to_string()).unwrap();
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY", "test"),
                ("ROOM_API_SECRET_KEY", "fixture"),
                ("FRONT_URL", "http://play.test"),
                ("PUBLIC_MAP_STORAGE_URL", "https://storage.test/assets/"),
                ("USE_DOMAIN_NAME_IN_PATH", scoped),
                ("STORAGE_DIRECTORY", root.to_str().unwrap()),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
        ))
        .unwrap();
        let room = "http://play.test/~/maps/Office%20A.tmj";
        assert_eq!(
            crate::local_admin::map_details(&config, room)["redirectUrl"],
            "http://play.test/~/maps/Office%20A.wam"
        );
        let server = Api { state: AppState::new(config), private: false };
        let read = server
            .read_variable(request(api::VariableRequest { room: room.into(), name: "score".into() }))
            .await
            .unwrap();
        assert_eq!(read.into_inner(), wire::json_to(&json!(7)));
        let save = api::SaveVariableRequest {
            room: room.into(),
            name: "undeclared".into(),
            value: Some(wire::json_to(&json!(1))),
        };
        assert_eq!(rpc_status(server.state, "saveVariable", save).await, tonic::Code::Unknown);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

fn limited_server(limit: usize) -> AppState {
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "test".into()),
            ("ROOM_API_SECRET_KEY".into(), "fixture".into()),
            ("GRPC_MAX_MESSAGE_SIZE".into(), limit.to_string()),
        ]
        .into(),
    ))
    .unwrap();
    AppState::new(config)
}

// Exercise the generated gRPC codec too. Direct calls to Api skip the wire limit.
async fn rpc_status(state: AppState, method: &str, message: impl prost::Message) -> tonic::Code {
    use tonic::codegen::{Body, Service};
    let mut frame = vec![0];
    frame.extend_from_slice(&(message.encoded_len() as u32).to_be_bytes());
    message.encode(&mut frame).unwrap();
    let request = axum::http::Request::post(format!("/roomApi.RoomApi/{method}"))
        .header("content-type", "application/grpc")
        .header("x-api-key", "fixture")
        .body(axum::body::Body::from(frame))
        .unwrap();
    let response = service(state).call(request).await.unwrap();
    if let Some(status) = Status::from_header_map(response.headers()) {
        return status.code();
    }
    let mut body = response.into_body();
    while let Some(frame) = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        if let Some(status) = frame.unwrap().trailers_ref().and_then(Status::from_header_map) {
            return status.code();
        }
    }
    panic!("missing gRPC status")
}

#[tokio::test]
async fn grpc_distinguishes_an_undeclared_variable_from_a_missing_room_reply() {
    for (refused, expected) in [(true, tonic::Code::Unknown), (false, tonic::Code::Internal)] {
        let state = limited_server(256);
        let (tx, mut mailbox) = mpsc::channel(1);
        let _room = state.rooms.get_or_spawn(ROOM, || tx);
        let save = api::SaveVariableRequest { room: ROOM.into(), name: "undeclared".into(), value: None };
        let task = tokio::spawn(rpc_status(state, "saveVariable", save));
        let Some(RoomCmd::Api(RoomApiCmd::Save { reply, .. })) = timeout(WAIT, mailbox.recv()).await.unwrap() else {
            panic!("expected a variable write");
        };
        if refused {
            reply.send(Err("Variable is not defined in the map".into())).unwrap();
        } else {
            drop(reply);
        }
        assert_eq!(timeout(WAIT, task).await.unwrap().unwrap(), expected);
    }
}

#[tokio::test]
async fn grpc_request_limit_counts_only_the_protobuf_payload() {
    use prost::Message;
    let event = api::DispatchEventRequest { room: ROOM.into(), name: "notice".into(), ..Default::default() };
    let size = event.encoded_len();
    assert_eq!(rpc_status(limited_server(size), "broadcastEvent", event.clone()).await, tonic::Code::Ok);
    let state = limited_server(size - 1);
    let (tx, mut mailbox) = mpsc::channel(1);
    let _room = state.rooms.get_or_spawn(ROOM, || tx);
    assert_eq!(rpc_status(state, "broadcastEvent", event).await, tonic::Code::OutOfRange);
    assert!(matches!(mailbox.try_recv(), Err(mpsc::error::TryRecvError::Empty)));
}

#[tokio::test]
async fn grpc_response_limit_applies_to_room_variable_values() {
    let state = limited_server(128);
    let (tx, mut mailbox) = mpsc::channel(1);
    let _room = state.rooms.get_or_spawn(ROOM, || tx);
    let read = api::VariableRequest { room: ROOM.into(), name: "description".into() };
    let task = tokio::spawn(rpc_status(state, "readVariable", read));
    let Some(RoomCmd::Api(RoomApiCmd::Read { reply, .. })) = timeout(WAIT, mailbox.recv()).await.unwrap() else {
        panic!("expected variable read");
    };
    reply.send(Ok(Some(json!("x".repeat(128)).to_string()))).unwrap();
    assert_eq!(task.await.unwrap(), tonic::Code::OutOfRange);
}

#[tokio::test]
async fn reading_and_saving_a_structured_variable_does_not_echo_an_update() {
    let server = server();
    let state = || request(api::VariableRequest { room: ROOM.into(), name: "state".into() });
    let mut stream = server.listen_variable(state()).await.unwrap().into_inner();
    server
        .ask(ROOM, |room, reply| RoomApiCmd::Save {
            room: room.clone(),
            name: "state".into(),
            value: r#"{"level":1.0,"steps":[2.0,2.5]}"#.into(),
            reply,
        })
        .await
        .unwrap()
        .unwrap();
    let current = server.read_variable(state()).await.unwrap().into_inner();
    assert_eq!(timeout(WAIT, stream.next()).await.unwrap().unwrap().unwrap(), current);
    let next = wire::json_to(&json!({"level":1,"steps":[2,3]}));
    for value in [current, next.clone()] {
        server
            .save_variable(request(api::SaveVariableRequest {
                name: "state".into(),
                room: ROOM.into(),
                value: Some(value),
            }))
            .await
            .unwrap();
    }
    assert_eq!(timeout(WAIT, stream.next()).await.unwrap().unwrap().unwrap(), next);
}

#[tokio::test]
async fn grpc_saves_distinguish_empty_values_from_explicit_null() {
    let server = server();
    let score = || request(api::VariableRequest { room: ROOM.into(), name: "score".into() });
    let mut stream = server.listen_variable(score()).await.unwrap().into_inner();
    // SaveVariableRequest.value frames decoded by ts-proto before JSON.stringify.
    for (bytes, expected) in [
        (&[0x1a, 2, 8, 0][..], json!(null)),
        (&[0x1a, 2, 32, 0], json!(false)),
        (&[0x1a, 2, 26, 0], json!("")),
        // Struct { x: undefined } and ListValue [undefined].
        (&[0x1a, 9, 42, 7, 10, 5, 10, 1, b'x', 18, 0], json!({})),
        (&[0x1a, 4, 50, 2, 10, 0], json!([null])),
    ] {
        let save: api::SaveVariableRequest = prost::Message::decode(bytes).unwrap();
        for (value, result) in [(save.value, wire::json_to(&expected)), (Some(Default::default()), Default::default())]
        {
            let write = api::SaveVariableRequest { room: ROOM.into(), name: "score".into(), value };
            assert_eq!(rpc_status(server.state.clone(), "saveVariable", write).await, tonic::Code::Ok);
            assert_eq!(server.read_variable(score()).await.unwrap().into_inner(), result);
            assert_eq!(timeout(WAIT, stream.next()).await.unwrap().unwrap().unwrap(), result);
        }
    }
}

#[tokio::test]
async fn grpc_listeners_can_resubscribe_after_invalid_json_and_distinguish_null_from_deletion() {
    let server = server();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = tonic::transport::Endpoint::from_shared(format!("http://{}", listener.local_addr().unwrap()))
        .unwrap()
        .timeout(WAIT);
    let router = routes(&server.state).unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let mut client = api::room_api_client::RoomApiClient::new(endpoint.connect().await.unwrap());
    let score = || request(api::VariableRequest { room: ROOM.into(), name: "score".into() });
    let mut stream = client.listen_variable(score()).await.unwrap().into_inner();
    for (raw, expected) in [("{", None), ("null", Some(wire::json_to(&json!(null)))), ("", Some(Default::default()))] {
        server
            .ask(ROOM, |room, reply| RoomApiCmd::Save {
                room: room.clone(),
                name: "score".into(),
                value: raw.into(),
                reply,
            })
            .await
            .unwrap()
            .unwrap();
        let read = client.read_variable(score()).await.map(Response::into_inner);
        let update = timeout(WAIT, stream.message()).await.unwrap();
        if let Some(value) = expected {
            assert_eq!(read.unwrap(), value);
            assert_eq!(update.unwrap(), Some(value));
        } else {
            assert_eq!(read.unwrap_err().code(), tonic::Code::DataLoss);
            assert_eq!(update.unwrap_err().code(), tonic::Code::DataLoss);
            assert!(timeout(WAIT, stream.message()).await.unwrap().unwrap().is_none());
            stream = client.listen_variable(score()).await.unwrap().into_inner();
        }
    }
    task.abort();
}
