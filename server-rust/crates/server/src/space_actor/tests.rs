use super::recording::{RecordingHandoff, capture_failed};
use super::*;

#[test]
fn failed_captures_accept_both_livekit_status_encodings() {
    use livekit_protocol::EgressStatus;
    for status in [EgressStatus::EgressFailed, EgressStatus::EgressAborted] {
        assert!(capture_failed(&serde_json::json!({"status":status.as_str_name()})));
        assert!(capture_failed(&serde_json::json!({"status":status as i32})));
    }
    assert!(!capture_failed(&serde_json::json!({"status":"EGRESS_COMPLETE"})));
    assert!(!capture_failed(&serde_json::json!({})));
}

#[tokio::test]
async fn a_queued_recording_start_receives_the_rpc_result_after_the_last_member_leaves() {
    check_recording_on_leave(RecordingQueue::Start).await;
}

#[tokio::test]
async fn a_stop_queued_during_start_receives_the_same_result_after_the_last_member_leaves() {
    check_recording_on_leave(RecordingQueue::StartThenStop).await;
}

#[tokio::test]
async fn closing_a_space_rejects_a_queued_start_before_calling_livekit() {
    check_recording_on_leave(RecordingQueue::CloseThenStart).await;
}

enum RecordingQueue {
    Start,
    StartThenStop,
    CloseThenStart,
}

async fn check_recording_on_leave(queue: RecordingQueue) {
    use crate::config::{Config, Env};
    use crate::jwt::{Claims, create};
    use pb::{answer_message::Answer, query_message::Query, space_state_query::Query as State};
    use wa_bot::{Bot, Inbox, Incoming, Options, Top};

    let vars = [
        ("SECRET_KEY", "test"),
        ("PLAY_URL", "http://play.test"),
        ("LIVEKIT_HOST", "http://127.0.0.1:0"),
        ("LIVEKIT_API_KEY", "test"),
        ("LIVEKIT_API_SECRET", "fixture"),
        ("LIVEKIT_RECORDING_S3_ENDPOINT", "http://store.test"),
        ("LIVEKIT_RECORDING_S3_REGION", "us-east-1"),
        ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "key"),
        ("LIVEKIT_RECORDING_S3_SECRET_KEY", "fixture"),
        ("LIVEKIT_RECORDING_S3_BUCKET", "recordings"),
    ];
    let env = Env::new(vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect());
    let app = AppState::new(Config::load(env).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let router = crate::router(app.clone());
    let web = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let token = create(
        "test",
        Claims { identifier: "alice".into(), access_token: Some("fixture".into()), ..Default::default() },
    );
    let (mut bot, stream) = Bot::connect(Options {
        server,
        room_url: "http://play.test/record".into(),
        name: "Alice".into(),
        x: 100,
        y: 100,
        viewport: (0, 0, 1000, 1000),
        availability: 1,
        token: Some(token),
        tab_id: None,
        connection_id: None,
    })
    .await
    .unwrap();
    let mut inbox = Inbox::spawn(stream);
    let answer = |id| {
        move |m: &Incoming| match m {
            Incoming::Top(Top::AnswerMessage(a)) if a.id == id => a.answer.clone(),
            _ => None,
        }
    };
    let wait = Duration::from_secs(5);

    // Hold the actor until the socket has queued every command and released its membership.
    let key = "http://play.test.hall";
    let (tx, rx) = tokio::sync::mpsc::channel(MAILBOX);
    let handle = app.spaces.get_or_spawn(key, || tx);
    let join = bot.join_space("hall", &["cameraState", "microphoneState"]).await.unwrap();
    let state = |q| {
        Query::SpaceStateQuery(pb::SpaceStateQueryFrontToPusher {
            space_name: "hall".into(),
            query: Some(pb::SpaceStateQuery { query: Some(q) }),
        })
    };
    let closing = matches!(queue, RecordingQueue::CloseThenStart);
    let (close, closed) = tokio::sync::oneshot::channel();
    if closing {
        // A reply on an unrelated space fences the join on the same socket.
        let fence =
            bot.query(Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "other".into() })).await.unwrap();
        inbox.expect(wait, answer(fence)).await.unwrap();
        handle.send(SpaceCmd::CloseConnection(close)).await.unwrap();
    }
    let start = bot.query(state(State::StartRecording(Default::default()))).await.unwrap();
    let mut pending = vec![start];
    if matches!(queue, RecordingQueue::StartThenStop) {
        pending.push(bot.query(state(State::StopRecording(Default::default()))).await.unwrap());
    }
    let leave = |name: &str| Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: name.into() });
    let left = bot.query(leave("hall")).await.unwrap();
    let barrier = bot.query(leave("other")).await.unwrap();
    assert!(matches!(inbox.expect(wait, answer(barrier)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
    assert_eq!(rx.len(), pending.len() + 2 + usize::from(closing));
    let replies = handle.downgrade();
    drop(handle);
    let lease = app.livekit_rooms.claim(livekit::room_name(key));
    tokio::time::timeout(wait, run(key.into(), "hall".into(), rx, replies, lease, app)).await.unwrap();
    assert!(matches!(inbox.expect(wait, answer(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    assert!(matches!(inbox.expect(wait, answer(left)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
    let expected = if closing {
        closed.await.unwrap();
        "Space closed"
    } else {
        "Failed to start recording"
    };
    for id in pending {
        let result = inbox.expect(wait, answer(id)).await.unwrap();
        assert!(matches!(result, Answer::Error(ref e) if e.message.contains(expected)), "{result:?}");
    }
    bot.close().await;
    web.abort();
    let _ = web.await;
}

#[test]
fn the_initial_state_matches_empty_space_state() {
    let v = serde_json::to_value(wa_core::space_state::empty()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "annotations": {},
            "raisedHands": [],
            "floorHolders": [],
            "recording": {"recording": false, "recorder": null, "status": "idle"},
            "polls": {},
            "questions": {},
        })
    );
    assert_eq!(metadata_json([("a".to_owned(), "1".to_owned())].into_iter()), r#"{"a":1}"#);
    assert_eq!(metadata_json(std::iter::empty()), "{}");
}

#[tokio::test]
async fn world_recording_requires_an_explicit_admin_opt_in() {
    for (setting, expected) in [(None, false), (Some(false), false), (Some(true), true)] {
        let credentials = crate::admin_types::LivekitCredentials {
            auto_recording: setting,
            livekit_host: "https://media.example.test".into(),
            livekit_api_key: "key".into(),
            livekit_api_secret: "secret".into(),
            max_users_for_webrtc: std::num::NonZeroU64::new(9),
        };
        let mut media = Media {
            stops: RecordingQueries::default(),
            recording_shutdown: tokio::sync::watch::Sender::new(false),
            egress_calls: tokio::sync::watch::Sender::new(()),
            replies: tokio::sync::mpsc::channel(1).0.downgrade(),
            livekit: None,
            room: "hall".into(),
            lease: crate::livekit_room::Rooms::default().claim("hall".into()),
            opening: None,
            ready: false,
            http: reqwest::Client::new(),
        };
        let mut config = MediaConfig::default();
        let mut pending =
            AwaitingCredentials { task: tokio::spawn(async move { Ok(credentials) }), queued: VecDeque::new() };
        let result = (&mut pending.task).await;
        let (_, world_records) = pending.finish(result, &mut config, &mut media);
        assert_eq!(world_records, expected);
        assert_eq!(config.max_webrtc, 9);
        assert!(config.livekit);
        // An existing LiveKit fallback must never opt the world into recording when the admin fails.
        let mut failed =
            AwaitingCredentials { task: tokio::spawn(async { Err("offline".into()) }), queued: VecDeque::new() };
        let result = (&mut failed.task).await;
        let (_, world_records) = failed.finish(result, &mut config, &mut media);
        assert!(!world_records);
    }
}

struct SilentSink;
impl SpaceSink for SilentSink {
    fn emit(&mut self, _: &[&str], _: SpaceEvent<'_>) {}
}

fn starting_recording() -> Space {
    struct FixedClock;
    impl wa_core::room::Clock for FixedClock {
        fn now_ms(&self) -> u64 {
            1_760_000_000_000
        }
    }

    let mut space = Space::new("space".into(), FilterType::AllUsers, vec!["cameraState".into()], "instance".into());
    space.configure_media(MediaConfig { livekit: true, ..Default::default() }, Box::new(FixedClock));
    let mut sink = SilentSink;
    space
        .join(
            FilterType::AllUsers,
            SpaceUser {
                space_user_id: "space-user".into(),
                uuid: "recorder-uuid".into(),
                camera_state: true,
                ..SpaceUser::default()
            },
            &mut sink,
        )
        .unwrap();
    space.after_join("space-user", &mut sink);
    space.start_recording("space-user", "session-1".into(), &mut sink).unwrap();
    space
}

#[tokio::test]
async fn dropping_a_space_hands_off_a_pending_stop() {
    use crate::config::{Config, Env};

    let env = Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect());
    let app = AppState::new(Config::load(env).unwrap());
    let livekit = Livekit { host: "http://127.0.0.1:0".into(), key: "key".into(), secret: "fixture".into() };
    let mut space = starting_recording();
    retain_pending_recording(&app, "space", &space, Some(&livekit));
    assert!(space.stop_recording("space-user", &mut SilentSink).unwrap().is_none());
    drop(SpaceLifetime { app: &app, key: "space", space: Some(space), credentials: None });
    assert_eq!(
        app.recording_webhooks.get(&("space".into(), "session-1".into())).unwrap().handoff,
        RecordingHandoff::StopOnStart
    );
}

#[tokio::test]
async fn failed_egress_stop_returns_to_the_actor_for_retry() {
    use wa_core::space_state::RecordingStatus;

    let mut space = starting_recording();
    let mut sink = SilentSink;
    space.egress_started("session-1", Ok("EG_1".into()), &mut sink);
    space.webhook_started("session-1", "EG_1", &mut sink);
    let egress_id = space.stop_recording("space-user", &mut sink).unwrap().unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let livekit_url = format!("http://{}", listener.local_addr().unwrap());
    let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let app = axum::Router::new().fallback(move || {
        let message = if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
            "stop failed"
        } else {
            "cannot stop egress in status egress_complete"
        };
        async move {
            (
                axum::http::StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({"code":"invalid_argument","msg":message})),
            )
        }
    });
    let (shutdown, stopped) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
            .unwrap();
    });

    let livekit = Livekit { host: livekit_url, key: "devkey".into(), secret: "test-secret".into() };
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let mut media = Media {
        stops: RecordingQueries::default(),
        recording_shutdown: tokio::sync::watch::Sender::new(false),
        egress_calls: tokio::sync::watch::Sender::new(()),
        livekit: Some(livekit),
        room: "hall".into(),
        lease: crate::livekit_room::Rooms::default().claim("hall".into()),
        opening: None,
        ready: false,
        http: reqwest::Client::new(),
        replies: tx.downgrade(),
    };
    media.stop_egress(&egress_id);
    let Some(SpaceCmd::EgressStopAnswer { egress_id, success: false }) =
        tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv()).await.unwrap()
    else {
        panic!("expected a failed stop")
    };
    space.egress_stop_failed(&egress_id, &mut sink);
    assert_eq!(space.state().recording.status, RecordingStatus::Recording);
    let retry = space.stop_recording("space-user", &mut sink).unwrap().unwrap();
    assert_eq!(retry, "EG_1");
    media.stop_egress(&retry);
    assert_eq!(media.recording_shutdown.receiver_count(), 1);
    let reply = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv()).await.unwrap();
    assert!(matches!(reply, Some(SpaceCmd::EgressStopAnswer { egress_id, success: true }) if egress_id == retry));
    tokio::time::timeout(std::time::Duration::from_secs(3), media.recording_shutdown.closed()).await.unwrap();
    assert_eq!(space.state().recording.status, RecordingStatus::Stopping);
    space.webhook_ended("session-1", false, &mut sink);
    assert_eq!(space.state().recording.status, RecordingStatus::Idle);

    let _ = shutdown.send(());
    server.await.unwrap();
}

#[tokio::test]
async fn egress_before_join_replies_instead_of_dropping_oneshot() {
    let config =
        crate::config::Config::load(crate::config::Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into()))
            .unwrap();
    let state = AppState::new(config);
    let space = get_or_spawn(&state, "empty-space", "empty-space");
    let (reply, answer) = tokio::sync::oneshot::channel();
    space
        .send(SpaceCmd::Egress {
            session_id: "missing-session".into(),
            auth: String::new(),
            body: axum::body::Bytes::from_static(b"{}"),
            reply,
        })
        .await
        .unwrap();
    let status = tokio::time::timeout(std::time::Duration::from_millis(200), answer)
        .await
        .expect("egress reply should not time out")
        .expect("egress reply oneshot should not be dropped");
    assert!(status.is_client_error() || status.is_server_error() || status == axum::http::StatusCode::NO_CONTENT);
}
