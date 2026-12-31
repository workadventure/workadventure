use crate::harness::*;
use wa_bot::{Incoming, Top};
use wa_proto::messages::{self as pb, answer_message::Answer, query_message::Query};
use wa_server::room_actor::{MeetingProvider, RoomCmd};

#[tokio::test]
async fn bbb_distinguishes_sessions_with_the_same_local_id_in_different_rooms() {
    async fn participant(client: &mut wa_bot::Bot, inbox: &mut wa_bot::Inbox) -> String {
        let id = client
            .query(Query::JoinBbbMeetingQuery(pb::JoinBbbMeetingQuery {
                meeting_id: "shared".into(),
                local_meeting_id: "board".into(),
                meeting_name: "Board".into(),
            }))
            .await
            .unwrap();
        let Answer::JoinBbbMeetingAnswer(reply) = inbox.expect(WAIT, answer_to(id)).await.unwrap() else {
            panic!("expected BBB join URL")
        };
        reqwest::Url::parse(&reply.client_url)
            .unwrap()
            .query_pairs()
            .find(|(key, _)| key == "userID")
            .unwrap()
            .1
            .into_owned()
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let api = axum::Router::new()
        .route("/api/create", axum::routing::get(|| async { "<response><returncode>SUCCESS</returncode></response>" }));
    let service = tokio::spawn(async move { axum::serve(listener, api).await });
    let (server, _, _state) =
        start_state(&[("SECRET_KEY", "test"), ("BBB_URL", &base), ("BBB_SECRET", "example")]).await;
    let (mut alice, mut a) = bot(&server, "http://play.test/_/global/127.0.0.1/a.json", "Alice", 100, 100).await;
    let (mut bob, mut b) = bot(&server, "http://play.test/_/global/127.0.0.1/b.json", "Bob", 100, 100).await;
    assert_eq!(alice.user_id, bob.user_id);
    let first = participant(&mut alice, &mut a).await;
    assert!(!first.is_empty());
    assert_eq!(first, participant(&mut alice, &mut a).await);
    assert_ne!(first, participant(&mut bob, &mut b).await);
    service.abort();
}

#[tokio::test]
async fn meeting_queries_return_correlated_answers_without_granting_roles_on_unreadable_maps() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let api = axum::Router::new().route(
        "/api/create",
        axum::routing::get(|uri: axum::http::Uri| async move {
            let query = uri.query().unwrap_or_default();
            if query.contains("&name=abc&meetingID=abc&") {
                "<response><returncode>SUCCESS</returncode></response>"
            } else {
                "<response><returncode>FAILED</returncode><message>private details</message></response>"
            }
        }),
    );
    let service = tokio::spawn(async move { axum::serve(listener, api).await });
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("JITSI_URL", "meet.test"),
        ("SECRET_JITSI_KEY", "conference"),
        ("BBB_URL", &base),
        ("BBB_SECRET", "example"),
    ])
    .await;
    let room = "http://play.test/_/global/127.0.0.1/map.json";
    let (mut client, mut inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (peer, mut peer_inbox) = bot(&server, room, "Bob", 500, 500).await;
    let jitsi = client.query(Query::JitsiJwtQuery(pb::JitsiJwtQuery { jitsi_room: "board".into() })).await.unwrap();
    let Answer::JitsiJwtAnswer(reply) = inbox.expect(WAIT, answer_to(jitsi)).await.unwrap() else {
        panic!("expected Jitsi token")
    };
    let claims = wa_server::jwt::open("conference", &reply.jwt).unwrap();
    assert_eq!(claims["context"]["user"]["name"], "Alice");
    assert_eq!(claims["moderator"], false);
    assert_eq!(claims["room"], "board");
    let bbb = client
        .query(Query::JoinBbbMeetingQuery(pb::JoinBbbMeetingQuery {
            meeting_id: "abc".into(),
            local_meeting_id: "board".into(),
            meeting_name: String::new(),
        }))
        .await
        .unwrap();
    let Answer::JoinBbbMeetingAnswer(reply) = inbox.expect(WAIT, answer_to(bbb)).await.unwrap() else {
        panic!("expected BBB join URL")
    };
    assert_eq!(reply.meeting_id, "abc");
    assert!(reply.client_url.starts_with(&format!("{base}/api/join?")));
    assert!(reply.client_url.contains("password=660f0f31dfe26ae7fcd6796545f48858b089a65b1b120fb9fc&"));
    let rejected = client
        .query(Query::JoinBbbMeetingQuery(pb::JoinBbbMeetingQuery {
            meeting_id: "refused".into(),
            local_meeting_id: "board".into(),
            meeting_name: "Board".into(),
        }))
        .await
        .unwrap();
    assert!(
        matches!(inbox.expect(WAIT,answer_to(rejected)).await.unwrap(),Answer::Error(e) if e.message=="Unable to create BigBlueButton meeting")
    );
    let warning = |field: &'static str| {
        move |message: &Incoming| match message {
            Incoming::Top(Top::ErrorMessage(error)) if error.message.contains(field) => Some(()),
            _ => None,
        }
    };
    for field in ["jitsiRoomAdminTag", "bbbMeetingAdminTag"] {
        peer_inbox.expect(WAIT, warning(field)).await.unwrap();
        inbox.expect(WAIT, warning(field)).await.unwrap();
        assert_eq!(inbox.seen().iter().filter_map(warning(field)).count(), 1);
    }
    // A successful room refresh starts another warning cycle. A late failure from
    // the old version must not consume the new version's warning.
    let actor = state.rooms.get(room).unwrap();
    actor.send(RoomCmd::Refresh).await.unwrap();
    let version = inbox
        .expect(WAIT, |message| match message {
            Incoming::Top(Top::RefreshRoomMessage(refresh)) => Some(refresh.version_number),
            _ => None,
        })
        .await
        .unwrap();
    inbox.clear();
    actor
        .send(RoomCmd::MeetingMapUnavailable { version: version - 1, provider: MeetingProvider::Jitsi })
        .await
        .unwrap();
    actor.send(RoomCmd::MeetingMapUnavailable { version, provider: MeetingProvider::BigBlueButton }).await.unwrap();
    inbox.expect(WAIT, warning("bbbMeetingAdminTag")).await.unwrap();
    assert!(inbox.seen().iter().all(|message| warning("jitsiRoomAdminTag")(message).is_none()));
    let id = client.query(Query::JitsiJwtQuery(pb::JitsiJwtQuery { jitsi_room: "board".into() })).await.unwrap();
    inbox.expect(WAIT, answer_to(id)).await.unwrap();
    inbox.expect(WAIT, warning("jitsiRoomAdminTag")).await.unwrap();
    peer.close().await;
    client.close().await;
    service.abort();
}

#[tokio::test]
async fn a_joined_room_reuses_conference_settings_and_tags_until_refresh() {
    use axum::{Json, Router, http::StatusCode, routing::get};
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use wa_server::{
        AppState,
        admin_api::AdminApi,
        config::{Config, Env},
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let settings = json!({"group":"tenant","mapUrl":format!("{base}/board.tmj"),"thirdParty":{
        "jitsi":{"url":"meet.test","secret":"tenant-key"},
        "bbb":{"url":base,"secret":"bbb-key"}
    }});
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    let map_reads = Arc::new(AtomicUsize::new(0));
    let reads = map_reads.clone();
    let refreshed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let new_version = refreshed.clone();
    let admin_available = refreshed.clone();
    let admin = Router::new()
        .route(
            "/board.tmj",
            get(move || {
                let first = reads.fetch_add(1, Ordering::SeqCst) == 0;
                let refreshed = new_version.load(Ordering::SeqCst);
                async move {
                    if !first && !refreshed {
                        return Err(StatusCode::SERVICE_UNAVAILABLE);
                    }
                    let tag = if refreshed { "teachers" } else { "hosts" };
                    let mut map: serde_json::Value = serde_json::from_str(TILED_MAP).unwrap();
                    map["layers"][0]["objects"] = json!([{"class":"area","properties":[
                        {"name":"jitsiRoom","value":"board"},{"name":"jitsiNoPrefix","value":true},
                        {"name":"jitsiRoomAdminTag","value":tag},{"name":"bbbMeeting","value":"board"},
                        {"name":"bbbMeetingAdminTag","value":tag}
                    ]}]);
                    Ok(Json(map))
                }
            }),
        )
        .route("/api/create", get(|| async { "<response><returncode>SUCCESS</returncode></response>" }))
        .route(
            "/api/room/access",
            get(|| async {
                Json(json!({
                    "status":"ok","email":null,"userUuid":"alice","tags":["hosts"],"visitCardUrl":null,
                    "isCharacterTexturesValid":true,"characterTextures":[],"isCompanionTextureValid":true,
                    "world":"tenant","userRoomToken":"","canEdit":false
                }))
            }),
        )
        .route(
            "/api/map",
            get(move || {
                let count = seen.fetch_add(1, Ordering::SeqCst);
                let settings = settings.clone();
                let available = admin_available.load(Ordering::SeqCst);
                async move {
                    if count == 0 || available { Ok(Json(settings)) } else { Err(StatusCode::SERVICE_UNAVAILABLE) }
                }
            }),
        );
    let admin_task = tokio::spawn(async move { axum::serve(listener, admin).await });
    let mut state = AppState::new(
        Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("STORE_VARIABLES_FOR_LOCAL_MAPS".into(), "true".into())].into(),
        ))
        .unwrap(),
    );
    state.admin = Some(AdminApi::with(&base, "fixture", json!({}), state.http.clone()));
    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", play.local_addr().unwrap());
    let rooms = state.rooms.clone();
    let server = tokio::spawn(async move { axum::serve(play, wa_server::router(state)).await });
    let (mut client, mut inbox) = bot(&endpoint, "http://play.test/@/org/world/room", "Alice", 100, 100).await;
    let jitsi = client.query(Query::JitsiJwtQuery(pb::JitsiJwtQuery { jitsi_room: "board".into() })).await.unwrap();
    let Answer::JitsiJwtAnswer(reply) = inbox.expect(WAIT, answer_to(jitsi)).await.unwrap() else {
        panic!("tenant Jitsi settings lost")
    };
    assert_eq!(wa_server::jwt::open("tenant-key", &reply.jwt).unwrap()["moderator"], true);
    let bbb = client
        .query(Query::JoinBbbMeetingQuery(pb::JoinBbbMeetingQuery {
            meeting_id: "meeting".into(),
            local_meeting_id: "board".into(),
            meeting_name: "Board".into(),
        }))
        .await
        .unwrap();
    let Answer::JoinBbbMeetingAnswer(reply) = inbox.expect(WAIT, answer_to(bbb)).await.unwrap() else {
        panic!("tenant BBB settings lost")
    };
    assert!(reply.client_url.starts_with(&format!("{base}/api/join?")));
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    assert_eq!(map_reads.load(Ordering::SeqCst), 1);
    refreshed.store(true, Ordering::SeqCst);
    let actor = rooms.get("http://play.test/@/org/world/room").unwrap();
    actor.send(RoomCmd::Refresh).await.unwrap();
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
    let id = client.query(Query::JitsiJwtQuery(pb::JitsiJwtQuery { jitsi_room: "board".into() })).await.unwrap();
    let Answer::JitsiJwtAnswer(reply) = inbox.expect(WAIT, answer_to(id)).await.unwrap() else {
        panic!("expected refreshed Jitsi settings")
    };
    assert_eq!(wa_server::jwt::open("tenant-key", &reply.jwt).unwrap()["moderator"], false);
    assert_eq!(map_reads.load(Ordering::SeqCst), 2);
    client.close().await;
    server.abort();
    admin_task.abort();
}

#[tokio::test]
async fn jitsi_and_livekit_roles_follow_acknowledged_edits_before_the_wam_save_finishes() {
    use axum::{Json, Router, routing::get};
    use pb::edit_map_message::Message as E;
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use wa_server::{
        AppState,
        admin_api::AdminApi,
        config::{Config, Env},
    };

    async fn moderator(client: &mut wa_bot::Bot, inbox: &mut wa_bot::Inbox) -> bool {
        let id = client.query(Query::JitsiJwtQuery(pb::JitsiJwtQuery { jitsi_room: "board".into() })).await.unwrap();
        let Answer::JitsiJwtAnswer(reply) = inbox.expect(WAIT, answer_to(id)).await.unwrap() else {
            panic!("expected Jitsi token")
        };
        wa_server::jwt::open("tenant-key", &reply.jwt).unwrap()["moderator"].as_bool().unwrap()
    }

    let dir = std::env::temp_dir().join(format!("wa-jitsi-live-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let livekit = |tag: &str| {
        json!({
            "id":"livekit","type":"livekitRoomProperty","roomName":"Board","livekitRoomAdminTag":tag
        })
    };
    let property = |tag: &str| {
        json!({
            "id":"jitsi","type":"jitsiRoomProperty","roomName":"Board","noPrefix":true,
            "jitsiRoomAdminTag":tag,"jitsiRoomConfig":{}
        })
    };
    let wam = json!({
        "version":"2.1.0","mapUrl":"./board.tmj","entities":{},"entityCollections":[],
        "areas":[{"id":"meeting","name":"Board","x":0,"y":0,"width":32,"height":32,
            "visible":true,"properties":[property("hosts"),livekit("hosts")]}]
    });
    std::fs::write(dir.join("maps/board.wam"), wam.to_string()).unwrap();
    std::fs::write(dir.join("maps/board.tmj"), TILED_MAP).unwrap();

    let next = Arc::new(AtomicUsize::new(0));
    let admin = Router::new()
        .route(
            "/api/room/access",
            get(move || {
                let tag = if next.fetch_add(1, Ordering::SeqCst) == 0 { "hosts" } else { "teachers" };
                async move {
                    Json(json!({
                        "status":"ok","email":null,"userUuid":tag,"tags":[tag],"visitCardUrl":null,
                        "isCharacterTexturesValid":true,"characterTextures":[],"isCompanionTextureValid":true,
                        "world":"tenant","userRoomToken":"","canEdit":tag=="hosts"
                    }))
                }
            }),
        )
        .route(
            "/api/map",
            get(|| async {
                Json(json!({
                    "group":"tenant","wamUrl":"http://maps.test/maps/board.wam",
                    "thirdParty":{"jitsi":{"url":"meet.test","secret":"tenant-key"}}
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let admin_task = tokio::spawn(async move { axum::serve(listener, admin).await });
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "test".into()),
            ("STORAGE_DIRECTORY".into(), dir.to_str().unwrap().into()),
            ("ENABLE_MAP_EDITOR".into(), "true".into()),
        ]
        .into(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(AdminApi::with(&base, "fixture", json!({}), state.http.clone()));
    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", play.local_addr().unwrap());
    let storage = state.storage.clone();
    let rooms = state.rooms.clone();
    let server = tokio::spawn(async move { axum::serve(play, wa_server::router(state)).await });
    let room = "http://play.test/@/org/world/room";
    let (mut host, mut host_inbox) = bot(&endpoint, room, "Host", 100, 100).await;
    let (mut teacher, mut teacher_inbox) = bot(&endpoint, room, "Teacher", 500, 500).await;
    let alias = "http://office.test/@/org/world/room";
    let (mut guest, mut guest_inbox) = bot(&endpoint, alias, "Visiting teacher", 200, 200).await;
    let actor = rooms.get(alias).unwrap();
    let livekit_tag = || async {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let space = wa_core::wam::slugify_jitsi_room_name("Board", alias);
        actor.send(wa_server::room_actor::RoomCmd::ModeratorTag { space, reply }).await.unwrap();
        tokio::time::timeout(WAIT, answer).await.unwrap().unwrap()
    };
    assert_eq!(livekit_tag().await.as_deref(), Some("hosts"));
    assert!(!moderator(&mut guest, &mut guest_inbox).await);
    assert!(moderator(&mut host, &mut host_inbox).await);
    assert!(!moderator(&mut teacher, &mut teacher_inbox).await);

    // The current WAM already decides this room's role, even if Tiled becomes unavailable.
    std::fs::remove_file(dir.join("maps/board.tmj")).unwrap();
    assert!(moderator(&mut host, &mut host_inbox).await);
    assert!(!moderator(&mut teacher, &mut teacher_inbox).await);

    let held = storage.hold_writes().await;
    let change = pb::ModifyAreaMessage {
        id: "meeting".into(),
        modify_properties: Some(true),
        properties: vec![
            wa_server::wire::json_to(&property("teachers")),
            wa_server::wire::json_to(&livekit("teachers")),
        ],
        ..Default::default()
    };
    host.send(edit("change-role", E::ModifyAreaMessage(change))).await.unwrap();
    host_inbox
        .expect(WAIT, |message| {
            let echo = edit_echo(message).filter(|command| command.id == "change-role")?;
            assert!(matches!(echo.edit_map_message.as_ref()?.message.as_ref()?, E::ModifyAreaMessage(_)));
            Some(())
        })
        .await
        .unwrap();
    assert!(!moderator(&mut host, &mut host_inbox).await);
    assert!(moderator(&mut teacher, &mut teacher_inbox).await);
    // The second room still has its original map, but role checks must see the accepted revision.
    assert!(moderator(&mut guest, &mut guest_inbox).await);
    assert_eq!(livekit_tag().await.as_deref(), Some("teachers"));
    assert_eq!(storage.revision("maps/board.wam"), 0);
    guest.close().await;
    drop(held);
    tokio::time::timeout(WAIT, async {
        while storage.revision("maps/board.wam") == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    host.close().await;
    teacher.close().await;
    server.abort();
    admin_task.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_query_without_content_gets_an_error_under_its_own_id_and_keeps_the_session() {
    let server = start().await;
    let (mut client, mut inbox) = bot(&server, "http://play.test/_/global/maps.test/m.json", "Alice", 100, 100).await;
    let empty = pb::QueryMessage { id: 900, query: None };
    client.send(pb::client_to_server_message::Message::QueryMessage(empty)).await.unwrap();
    let answer = inbox.expect(WAIT, answer_to(900)).await.unwrap();
    assert!(matches!(answer, Answer::Error(_)), "{answer:?}");
    let next = client.query(Query::RoomTagsQuery(pb::RoomTagsQuery {})).await.unwrap();
    let answer = inbox.expect(WAIT, answer_to(next)).await.unwrap();
    assert!(matches!(answer, Answer::RoomTagsAnswer(_)), "{answer:?}");
}
