use crate::harness::*;
use axum::{Router, http::StatusCode, routing::post};
use std::sync::Arc;
use tokio::sync::mpsc;
use wa_proto::messages::{answer_message::Answer, private_space_event::Event, space_state_query::Query};
use wa_server::jwt::{Claims, create};

fn gzip(input: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut bytes = Vec::new();
    flate2::read::GzEncoder::new(input, flate2::Compression::fast()).read_to_end(&mut bytes).unwrap();
    bytes
}

#[tokio::test]
async fn webhook_query_reports_all_missing_empty_and_repeated_fields() {
    let endpoint = format!("{}/livekit/egress/webhook", start().await);
    let http = reqwest::Client::new();
    for (query, expected) in [
        ("", ["Parameter space: Required", "Parameter recordingSessionId: Required"]),
        (
            "?space=&recordingSessionId=",
            [
                "Parameter space: String must contain at least 1 character(s)",
                "Parameter recordingSessionId: String must contain at least 1 character(s)",
            ],
        ),
        (
            "?space=&space=b&recordingSessionId=a&recordingSessionId=b",
            [
                "Parameter space: Expected string, received array",
                "Parameter recordingSessionId: Expected string, received array",
            ],
        ),
    ] {
        let response = http.post(format!("{endpoint}{query}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.json::<Vec<String>>().await.unwrap(), expected);
    }
}

#[tokio::test]
async fn webhook_limits_the_decoded_payload_before_dispatch() {
    let endpoint = format!("{}/livekit/egress/webhook?space=gone&recordingSessionId=old", start().await);
    let http = reqwest::Client::new();
    let limit = 100 * 1024;
    for (encoding, payload, expected) in [
        ("identity", vec![b' '; limit], StatusCode::NO_CONTENT),
        ("identity", vec![b' '; limit + 1], StatusCode::PAYLOAD_TOO_LARGE),
        ("gzip", gzip(&vec![b' '; limit]), StatusCode::NO_CONTENT),
        ("gzip", gzip(&vec![b' '; limit + 1]), StatusCode::PAYLOAD_TOO_LARGE),
        ("gzip", gzip(b""), StatusCode::BAD_REQUEST),
        ("gzip", b"bad gzip".to_vec(), StatusCode::BAD_REQUEST),
        ("unknown", b"{}".to_vec(), StatusCode::UNSUPPORTED_MEDIA_TYPE),
    ] {
        let response = http
            .post(&endpoint)
            .header("content-type", "application/webhook+json")
            .header("content-encoding", encoding)
            .body(payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{encoding}");
    }
}

#[tokio::test]
async fn duplicate_starts_share_room_creation_and_the_egress_failure() {
    let (events, mut requests) = mpsc::unbounded_channel();
    let list = events.clone();
    let gate = Arc::new(tokio::sync::Notify::new());
    let release = gate.clone();
    let fail_once = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let api = Router::new()
        .route(
            "/twirp/livekit.RoomService/ListRooms",
            post(move || {
                let release = release.clone();
                let first = fail_once.swap(false, std::sync::atomic::Ordering::Relaxed);
                list.send(if first { "list" } else { "retry" }).unwrap();
                async move {
                    if first {
                        release.notified().await;
                        StatusCode::SERVICE_UNAVAILABLE
                    } else {
                        StatusCode::OK
                    }
                }
            }),
        )
        .route("/twirp/livekit.RoomService/CreateRoom", post(|| async { Vec::<u8>::new() }))
        .route(
            "/twirp/livekit.Egress/StartRoomCompositeEgress",
            post(move || {
                events.send("start").unwrap();
                async { StatusCode::INTERNAL_SERVER_ERROR }
            }),
        );
    let (_, mut bot, mut inbox, fixture) = join_recordable_space(api).await;
    let start = || state_query("hall", Query::StartRecording(Default::default()));
    let first = bot.query(start()).await.unwrap();
    assert_eq!(tokio::time::timeout(WAIT, requests.recv()).await.unwrap(), Some("list"));
    let second = bot.query(start()).await.unwrap();
    // A later command proves the actor processed both queries while room creation was blocked.
    let barrier = bot
        .query(state_query("hall", Query::RaiseHand(wa_proto::messages::RaiseHandQuery { raised: true })))
        .await
        .unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(barrier)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    let invitation =
        |m: &wa_bot::Incoming| matches!(private_event(m), Some((_, Event::LivekitInvitationMessage(_)))).then_some(());
    assert!(inbox.seen().iter().find_map(invitation).is_none());
    for id in [first, second] {
        assert!(inbox.seen().iter().find_map(answer_to(id)).is_none());
    }
    gate.notify_one();
    assert_eq!(tokio::time::timeout(WAIT, requests.recv()).await.unwrap(), Some("retry"));
    assert_eq!(tokio::time::timeout(WAIT, requests.recv()).await.unwrap(), Some("start"));
    inbox.expect(WAIT, invitation).await.unwrap();
    for id in [first, second] {
        let answer = inbox.expect(WAIT, answer_to(id)).await.unwrap();
        assert!(matches!(answer, Answer::Error(ref e) if e.message.contains("Failed to start recording")));
    }
    assert!(requests.try_recv().is_err());
    bot.close().await;
    fixture.abort();
}

async fn join_recordable_space(api: Router) -> (String, wa_bot::Bot, wa_bot::Inbox, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    let fixture = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("PLAY_URL", "http://play.test"),
        ("LIVEKIT_HOST", &host),
        ("LIVEKIT_API_KEY", "test"),
        ("LIVEKIT_API_SECRET", "fixture"),
        ("LIVEKIT_RECORDING_S3_ENDPOINT", "http://store.test"),
        ("LIVEKIT_RECORDING_S3_REGION", "us-east-1"),
        ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "key"),
        ("LIVEKIT_RECORDING_S3_SECRET_KEY", "test"),
        ("LIVEKIT_RECORDING_S3_BUCKET", "recordings"),
    ])
    .await;
    let (bot, inbox) = join_recording_participant(&server, "alice").await;
    (server, bot, inbox, fixture)
}

async fn join_recording_participant(server: &str, user: &str) -> (wa_bot::Bot, wa_bot::Inbox) {
    let token =
        create("test", Claims { identifier: user.into(), access_token: Some("fixture".into()), ..Default::default() });
    let (mut bot, mut inbox) = bot_with_ids(
        server,
        "http://play.test/_/global/maps.test/space.json",
        user,
        100,
        100,
        token,
        &format!("tab-{user}"),
        &format!("conn-{user}"),
    )
    .await;
    let join = bot.join_space("hall", &MEDIA).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    (bot, inbox)
}

#[tokio::test]
async fn a_stop_during_start_waits_for_its_own_result_when_the_webhook_arrives_first() {
    use prost::Message;

    let (started, mut requests) = mpsc::unbounded_channel();
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let (stopped, mut stops) = mpsc::unbounded_channel();
    let api = Router::new()
        .route("/twirp/livekit.RoomService/ListRooms", post(|| async { Vec::<u8>::new() }))
        .route("/twirp/livekit.RoomService/CreateRoom", post(|| async { Vec::<u8>::new() }))
        .route(
            "/twirp/livekit.Egress/StartRoomCompositeEgress",
            post(move |body: axum::body::Bytes| {
                let gate = gate.clone();
                started.send(livekit_protocol::RoomCompositeEgressRequest::decode(body).unwrap()).unwrap();
                async move {
                    gate.notified().await;
                    StatusCode::INTERNAL_SERVER_ERROR
                }
            }),
        )
        .route(
            "/twirp/livekit.Egress/StopEgress",
            post(move |body: axum::body::Bytes| {
                stopped.send(livekit_protocol::StopEgressRequest::decode(body).unwrap().egress_id).unwrap();
                async { StatusCode::INTERNAL_SERVER_ERROR }
            }),
        );
    let (server, mut bot, mut inbox, fixture) = join_recordable_space(api).await;
    let start = bot.query(state_query("hall", Query::StartRecording(Default::default()))).await.unwrap();
    let request = tokio::time::timeout(WAIT, requests.recv()).await.unwrap().unwrap();
    let stop = bot.query(state_query("hall", Query::StopRecording(Default::default()))).await.unwrap();
    let duplicate = bot.query(state_query("hall", Query::StopRecording(Default::default()))).await.unwrap();
    let fence = bot
        .query(state_query("hall", Query::RaiseHand(wa_proto::messages::RaiseHandQuery { raised: true })))
        .await
        .unwrap();
    inbox.expect(WAIT, answer_to(fence)).await.unwrap();
    assert!(inbox.seen().iter().find_map(answer_to(stop)).is_none());

    confirm_started(&server, &request).await;
    assert!(matches!(inbox.expect(WAIT, answer_to(start)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    assert_eq!(tokio::time::timeout(WAIT, stops.recv()).await.unwrap().as_deref(), Some("EG_1"));
    release.notify_one();
    for id in [stop, duplicate] {
        let result = inbox.expect(WAIT, answer_to(id)).await.unwrap();
        assert!(matches!(result, Answer::Error(ref e) if e.message.contains("Failed to stop recording")), "{result:?}");
    }
    assert!(stops.try_recv().is_err());
    bot.close().await;
    fixture.abort();
}

fn webhook_token(secret: &str, body: &str) -> String {
    use base64::Engine;
    use sha2::{Digest, Sha256};

    let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(body.as_bytes()));
    wa_server::jwt::sign(
        secret,
        &serde_json::json!({"iss":"test","sha256":hash,"exp":wa_server::jwt::now_secs()+60,"nbf":wa_server::jwt::now_secs()}),
    )
}

async fn confirm_started(server: &str, request: &livekit_protocol::RoomCompositeEgressRequest) {
    let body =
        serde_json::json!({"event":"egress_started", "egressInfo":{"egressId":"EG_1","roomName":request.room_name}})
            .to_string();
    // Sign the original bytes, including insignificant whitespace, before transport compression.
    let body = format!(" {body}\n");
    let token = webhook_token("fixture", &body);
    let hook = request.webhooks[0].url.replacen("http://play.test", server, 1);
    let response = reqwest::Client::new()
        .post(hook)
        .header("authorization", token)
        .header("content-type", "application/webhook+json")
        .header("content-encoding", "gzip")
        .body(gzip(body.as_bytes()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

struct PendingStop {
    server: String,
    hook: String,
    bot: wa_bot::Bot,
    inbox: wa_bot::Inbox,
    fixture: tokio::task::JoinHandle<()>,
    requests: mpsc::UnboundedReceiver<livekit_protocol::RoomCompositeEgressRequest>,
    calls: mpsc::UnboundedReceiver<&'static str>,
    release: Arc<tokio::sync::Notify>,
}

async fn recording_with_gated_stop(stop_status: StatusCode) -> PendingStop {
    use prost::Message;

    let (started, mut requests) = mpsc::unbounded_channel();
    let (events, calls) = mpsc::unbounded_channel();
    let stopped = events.clone();
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let api = Router::new()
        .route("/twirp/livekit.RoomService/ListRooms", post(|| async { Vec::<u8>::new() }))
        .route("/twirp/livekit.RoomService/CreateRoom", post(|| async { Vec::<u8>::new() }))
        .route(
            "/twirp/livekit.Egress/StartRoomCompositeEgress",
            post(move |body: axum::body::Bytes| {
                started.send(livekit_protocol::RoomCompositeEgressRequest::decode(body).unwrap()).unwrap();
                async {
                    livekit_protocol::EgressInfo { egress_id: "EG_1".into(), ..Default::default() }.encode_to_vec()
                }
            }),
        )
        .route(
            "/twirp/livekit.Egress/StopEgress",
            post(move |body: axum::body::Bytes| {
                let gate = gate.clone();
                assert_eq!(livekit_protocol::StopEgressRequest::decode(body).unwrap().egress_id, "EG_1");
                stopped.send("stop").unwrap();
                async move {
                    gate.notified().await;
                    (stop_status, Vec::<u8>::new())
                }
            }),
        )
        .route(
            "/twirp/livekit.RoomService/DeleteRoom",
            post(move || {
                events.send("delete").unwrap();
                async { Vec::<u8>::new() }
            }),
        );
    let (server, mut bot, mut inbox, fixture) = join_recordable_space(api).await;
    let start = bot.query(state_query("hall", Query::StartRecording(Default::default()))).await.unwrap();
    let request = tokio::time::timeout(WAIT, requests.recv()).await.unwrap().unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(start)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    confirm_started(&server, &request).await;
    let hook = request.webhooks[0].url.replacen("http://play.test", &server, 1);
    PendingStop { server, hook, bot, inbox, fixture, requests, calls, release }
}

#[tokio::test]
async fn the_recorders_next_start_shares_the_pending_stop_result() {
    for status in [StatusCode::OK, StatusCode::INTERNAL_SERVER_ERROR] {
        let PendingStop { server, mut bot, mut inbox, fixture, mut requests, mut calls, release, .. } =
            recording_with_gated_stop(status).await;
        let (mut other, mut other_inbox) = join_recording_participant(&server, "bob").await;
        let stop = bot.query(state_query("hall", Query::StopRecording(Default::default()))).await.unwrap();
        assert_eq!(tokio::time::timeout(WAIT, calls.recv()).await.unwrap(), Some("stop"));
        let start = bot.query(state_query("hall", Query::StartRecording(Default::default()))).await.unwrap();
        let denied = other.query(state_query("hall", Query::StartRecording(Default::default()))).await.unwrap();
        let answer = other_inbox.expect(WAIT, answer_to(denied)).await.unwrap();
        assert!(
            matches!(answer, Answer::Error(ref e) if e.message.contains("Recording is already stopping")),
            "{answer:?}"
        );
        let fence = bot
            .query(state_query("hall", Query::RaiseHand(wa_proto::messages::RaiseHandQuery { raised: true })))
            .await
            .unwrap();
        inbox.expect(WAIT, answer_to(fence)).await.unwrap();
        assert!(inbox.seen().iter().find_map(answer_to(start)).is_none(), "start answered before StopEgress");
        release.notify_one();
        for id in [stop, start] {
            let answer = inbox.expect(WAIT, answer_to(id)).await.unwrap();
            if status.is_success() {
                assert!(matches!(answer, Answer::SpaceStateAnswer(_)), "{answer:?}");
            } else {
                assert!(
                    matches!(answer, Answer::Error(ref e) if e.message.contains("Failed to stop recording")),
                    "{answer:?}"
                );
            }
        }
        // Once the RPC finishes, a successful stop still awaits its end webhook.
        // A failed stop restores the active recording, making another start a no-op.
        let later = bot.query(state_query("hall", Query::StartRecording(Default::default()))).await.unwrap();
        let answer = inbox.expect(WAIT, answer_to(later)).await.unwrap();
        if status.is_success() {
            assert!(
                matches!(answer, Answer::Error(ref e) if e.message.contains("Recording is already stopping")),
                "{answer:?}"
            );
        } else {
            assert!(matches!(answer, Answer::SpaceStateAnswer(_)), "{answer:?}");
        }
        assert!(requests.try_recv().is_err());
        assert!(calls.try_recv().is_err());
        other.close().await;
        bot.close().await;
        fixture.abort();
    }
}

#[tokio::test]
async fn last_publisher_leaves_without_deleting_the_room_before_stop_egress_returns() {
    use wa_proto::messages as pb;

    let PendingStop { mut bot, mut inbox, fixture, mut calls, release, .. } =
        recording_with_gated_stop(StatusCode::OK).await;
    let leave = bot
        .query(pb::query_message::Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "hall".into() }))
        .await
        .unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(leave)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
    assert_eq!(tokio::time::timeout(WAIT, calls.recv()).await.unwrap(), Some("stop"));
    assert!(tokio::time::timeout(std::time::Duration::from_millis(200), calls.recv()).await.is_err());
    release.notify_one();
    assert_eq!(tokio::time::timeout(WAIT, calls.recv()).await.unwrap(), Some("delete"));
    bot.close().await;
    fixture.abort();
}

#[tokio::test]
async fn webhook_refusals_separate_an_unverified_sender_from_a_malformed_event() {
    let PendingStop { hook, bot, fixture, .. } = recording_with_gated_stop(StatusCode::OK).await;
    let http = reqwest::Client::new();
    let send = async |header: &'static str, media: &'static str, token: Option<String>, body: &str| {
        let mut request = http.post(&hook).header("content-type", media).body(body.to_owned());
        if let Some(token) = token {
            request = request.header(header, token);
        }
        request.send().await.unwrap()
    };
    let json = "application/webhook+json";
    let event = r#"{"event":"room_started"}"#;
    let signed = |body: &str| Some(webhook_token("fixture", body));
    for header in ["authorization", "authorize"] {
        assert_eq!(send(header, json, signed(event), event).await.status(), StatusCode::NO_CONTENT, "{header}");
    }
    for token in [None, Some("invalid".into()), Some(webhook_token("another", event)), signed("{}")] {
        let response = send("authorization", json, token.clone(), event).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{token:?}");
    }
    for (media, body, message) in
        [("application/json", event, "Invalid request body"), (json, "", "Missing webhook body")]
    {
        let response = send("authorization", media, signed(body), body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.text().await.unwrap(), message);
    }
    for body in ["{not json", r#"{"event":"egress_ended"}"#] {
        let response = send("authorization", json, signed(body), body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    bot.close().await;
    fixture.abort();
}
