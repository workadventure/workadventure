use crate::harness::*;
use wa_proto::messages::{self as pb, answer_message::Answer, query_message::Query};

#[tokio::test]
async fn meeting_queries_return_correlated_answers_without_granting_roles_on_unreadable_maps() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let api = axum::Router::new().route(
        "/api/create",
        axum::routing::get(|uri: axum::http::Uri| async move {
            if uri.query().unwrap_or_default().contains("meetingID=refused") {
                "<response><returncode>FAILED</returncode><message>private details</message></response>"
            } else {
                "<response><returncode>SUCCESS</returncode></response>"
            }
        }),
    );
    let service = tokio::spawn(async move { axum::serve(listener, api).await });
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("JITSI_URL", "meet.test"),
        ("SECRET_JITSI_KEY", "conference"),
        ("BBB_URL", &base),
        ("BBB_SECRET", "example"),
    ])
    .await;
    let (mut client, mut inbox) = bot(&server, "http://play.test/_/global/127.0.0.1/map.json", "Alice", 100, 100).await;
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
            meeting_name: "Board".into(),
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
    client.close().await;
    service.abort();
}

#[tokio::test]
async fn a_joined_room_keeps_its_conference_settings_during_an_admin_outage() {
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
    let settings = json!({"group":"tenant","mapUrl":"http://127.0.0.1/map.json","thirdParty":{
        "jitsi":{"url":"meet.test","secret":"tenant-key"},
        "bbb":{"url":base,"secret":"bbb-key"}
    }});
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    let admin = Router::new()
        .route("/api/create", get(|| async { "<response><returncode>SUCCESS</returncode></response>" }))
        .route(
            "/api/room/access",
            get(|| async {
                Json(json!({
                    "status":"ok","email":null,"userUuid":"alice","tags":["admin"],"visitCardUrl":null,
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
                async move { if count == 0 { Ok(Json(settings)) } else { Err(StatusCode::SERVICE_UNAVAILABLE) } }
            }),
        );
    let admin_task = tokio::spawn(async move { axum::serve(listener, admin).await });
    let mut state = AppState::new(Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap());
    state.admin = Some(AdminApi::with(&base, "fixture", json!({}), state.http.clone()));
    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", play.local_addr().unwrap());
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
    client.close().await;
    server.abort();
    admin_task.abort();
}
