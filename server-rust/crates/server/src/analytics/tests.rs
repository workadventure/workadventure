use super::*;

fn test_config(pairs: &[(&str, &str)]) -> Config {
    let mut vars = HashMap::from([("SECRET_KEY".to_owned(), "test-secret".to_owned())]);
    vars.extend(pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())));
    Config::load(crate::config::Env::new(vars)).expect("valid analytics test config")
}

fn analytics_for(pairs: &[(&str, &str)]) -> Arc<Analytics> {
    let config = test_config(pairs);
    let admin = AdminApi::with(
        "http://127.0.0.1:1",
        "test-token",
        json!({"api/analytics/events-batch": "v1"}),
        reqwest::Client::new(),
    );
    Analytics::new(&config, &admin, reqwest::Client::new()).expect("analytics capability enabled")
}

fn meeting() -> wa_core::meetings::Row {
    wa_core::meetings::Row {
        event_name: "meeting.ended",
        at_ms: 1_700_000_000_000,
        id_parts: "space:session".into(),
        member: None,
        room_id: "room-1".into(),
        properties: json!({"durationSeconds": 40}),
    }
}

#[tokio::test]
async fn shutdown_sends_late_meetings_and_retries_truncated_success_responses() {
    use axum::{Json, Router, body::Body, response::Response, routing::post};
    use std::sync::atomic::{AtomicBool, Ordering};

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let first = Arc::new(AtomicBool::new(true));
    let sink = Router::new().route(
        "/api/analytics/events-batch",
        post(move |Json(batch): Json<Value>| async move {
            tx.send(batch).unwrap();
            if first.swap(false, Ordering::Relaxed) {
                let short = futures_util::stream::once(async {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    Ok::<_, std::io::Error>("x")
                });
                return Response::builder().header("content-length", "10").body(Body::from_stream(short)).unwrap();
            }
            Response::builder().status(204).body(Body::empty()).unwrap()
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
    let config = test_config(&[("ANALYTICS_FLUSH_INTERVAL_MS", "0")]);
    let admin = AdminApi::with(&base, "fixture", json!({}), reqwest::Client::new());
    let analytics = Analytics::new(&config, &admin, reqwest::Client::new()).unwrap();
    let producer = analytics.meeting_producer();
    let drain = analytics.drain_until(Instant::now() + Duration::from_secs(5));
    tokio::pin!(drain);
    tokio::select! {
        biased;
        () = &mut drain => panic!("drain returned before the meeting closed"),
        () = std::future::ready(()) => {}
    }
    analytics.meeting_rows("world-1", vec![meeting()]);
    let received = async {
        let batch = rx.recv().await.unwrap();
        assert_eq!(batch["events"][0]["eventName"], "meeting.ended");
        assert_eq!(rx.recv().await.unwrap(), batch);
        drop(producer);
    };
    tokio::time::timeout(Duration::from_secs(4), async { tokio::join!(drain, received) }).await.unwrap();
    assert!(rx.try_recv().is_err());
    task.abort();
}

#[tokio::test]
async fn meeting_batches_drain_independently_of_the_pusher_capability() {
    use axum::{Json, Router, http::StatusCode, routing::post};
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let sink = Router::new().route(
        "/api/analytics/events-batch",
        post(move |Json(batch): Json<Value>| async move {
            tx.send(batch).unwrap();
            StatusCode::ACCEPTED
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
    let config = test_config(&[("HOSTNAME", "host-1"), ("ANALYTICS_FLUSH_INTERVAL_MS", "0")]);
    for enabled in [false, true] {
        let caps = if enabled { json!({"api/analytics/events-batch": "v1"}) } else { json!({}) };
        let admin = AdminApi::with(&base, "fixture", caps, reqwest::Client::new());
        let analytics = Analytics::new(&config, &admin, reqwest::Client::new()).unwrap();
        assert_eq!(analytics.pusher_enabled(), enabled);
        let info = analytics_session("tab-1");
        Timed::default().connected(&analytics, &analytics_context(&info), 1_700_000_000_000);
        analytics.meeting_rows("world-1", vec![meeting()]);
        analytics.drain_until(Instant::now() + Duration::from_secs(5)).await;
        assert!(analytics.is_empty());
        let mut batches = Vec::new();
        while let Ok(batch) = rx.try_recv() {
            assert_eq!(batch["events"].as_array().unwrap().len(), 1);
            batches.push((batch["pusherInstanceId"].as_str().unwrap().to_owned(), batch["events"][0].clone()));
        }
        batches.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(batches.len(), if enabled { 2 } else { 1 });
        assert_eq!(batches[0].0, "back:host-1");
        assert_eq!(batches[0].1["eventName"], "meeting.ended");
        assert_eq!(batches[0].1["source"], "pusher");
        if enabled {
            assert_eq!(batches[1].0, "host-1");
            assert_eq!(batches[1].1["eventName"], "user.connected");
        }
    }
    task.abort();
}

#[test]
fn backend_queue_keeps_its_own_limits_and_requires_admin_configuration() {
    let config = test_config(&[
        ("SERVER_NAME", "node"),
        ("ANALYTICS_MAX_QUEUE_SIZE", "0"),
        ("ANALYTICS_MAX_BATCH_SIZE", "0"),
        ("ANALYTICS_TIMEOUT_MS", "27"),
    ]);
    let analytics = |base: &str, token: &str| {
        let admin =
            AdminApi::with(base, token, json!({"api/analytics/events-batch": "v1"}), reqwest::Client::new());
        Analytics::new(&config, &admin, reqwest::Client::new())
    };
    assert!(analytics("", "fixture").is_none());
    assert!(analytics("http://127.0.0.1", "").is_none());
    let queues = analytics("http://127.0.0.1", "fixture").unwrap();
    queues.enqueue(json!({"eventName":"user.connected"}));
    queues.meeting_rows("world-1", vec![meeting()]);
    assert_eq!(queues.len(), 1);
    assert_eq!(queues.backend.instance, "back:node");
    assert_eq!(queues.backend.timeout, Duration::from_secs(2));
    assert_eq!((queues.backend.max_queue, queues.backend.max_batch), (10_000, 1_000));
    assert_eq!(queues.backend.queue.lock()[0]["eventName"], "meeting.ended");
}

#[tokio::test]
async fn shutdown_waits_for_a_backend_batch_already_removed_by_the_timer() {
    let analytics = analytics_for(&[]);
    let in_flight = analytics.backend.flushing.lock().await;
    let drain = analytics.drain_until(Instant::now() + Duration::from_secs(5));
    tokio::pin!(drain);
    tokio::select! {
        biased;
        () = &mut drain => panic!("drain returned while a request was in flight"),
        () = std::future::ready(()) => {}
    }
    drop(in_flight);
    tokio::time::timeout(Duration::from_secs(1), drain).await.unwrap();
}

#[test]
fn a_zero_analytics_queue_limit_rejects_events() {
    let analytics = analytics_for(&[("ANALYTICS_MAX_QUEUE_SIZE", "0")]);
    analytics.enqueue(json!({"eventName": "test"}));
    assert!(analytics.is_empty());
}

#[tokio::test]
async fn a_zero_analytics_batch_limit_does_not_drain_queued_events() {
    let analytics = analytics_for(&[("ANALYTICS_MAX_BATCH_SIZE", "0")]);
    analytics.pusher.as_ref().unwrap().queue.lock().push_back(json!({"eventName": "test"}));

    analytics.flush(Some(Instant::now())).await;

    assert_eq!(analytics.len(), 1);
}

#[test]
fn zero_disables_periodic_flush_and_empty_settings_keep_defaults() {
    let disabled = test_config(&[("ANALYTICS_FLUSH_INTERVAL_MS", "0")]);
    assert_eq!(disabled.analytics.flush_interval, None);
    let config = test_config(&[
        ("ANALYTICS_FLUSH_INTERVAL_MS", ""),
        ("ANALYTICS_TIMEOUT_MS", ""),
        ("ANALYTICS_MAX_QUEUE_SIZE", ""),
        ("ANALYTICS_MAX_BATCH_SIZE", ""),
    ]);
    assert_eq!(config.analytics.flush_interval, Some(Duration::from_secs(10)));
    assert_eq!(config.analytics.timeout, Duration::from_secs(2));
    assert_eq!(config.analytics.max_queue, 10_000);
    assert_eq!(config.analytics.max_batch, 1_000);
}

#[test]
fn a_zero_analytics_timeout_keeps_its_existing_default() {
    let analytics = analytics_for(&[("ANALYTICS_TIMEOUT_MS", "0")]);
    assert_eq!(analytics.pusher.as_ref().unwrap().timeout, Duration::from_secs(2));
}

// A sender's capture size and quality setting are reported on its outbound samples only, and a size above 65535 is dropped.
#[test]
fn a_senders_setup_is_reported_only_on_its_outbound_samples() {
    let sample = |direction: pb::VideoQualityStreamDirection| pb::VideoQualitySampleMessage {
        stream_id: "s".into(),
        space_name: "meeting".into(),
        client_event_time_ms: 1_700_000_000_000,
        direction: direction as i32,
        capture_width: Some(1280),
        capture_height: Some(70_000),
        quality_setting: Some(pb::VideoQualityLevel::High as i32),
        ..Default::default()
    };

    let out = video_sample(&sample(pb::VideoQualityStreamDirection::Outbound)).expect("a valid sample");
    assert_eq!(out["captureWidth"], 1280);
    assert!(out["captureHeight"].is_null());
    assert_eq!(out["qualitySetting"], "high");

    let inbound = video_sample(&sample(pb::VideoQualityStreamDirection::Inbound)).expect("a valid sample");
    assert!(inbound["captureWidth"].is_null());
    assert!(inbound["qualitySetting"].is_null());
}

#[test]
fn video_quality_ids_use_sequence_or_timestamp_and_hash_after_255_utf16_units() {
    assert_eq!(video_quality_event_id("uuid", "stream", None, 12345), "uuid:stream:12345");
    for time in [12345, 12346] {
        assert_eq!(video_quality_event_id("uuid", "stream", Some(0), time), "uuid:stream:0");
    }
    let at_limit = video_quality_event_id(&"u".repeat(251), "s", None, 1);
    assert_eq!(at_limit.encode_utf16().count(), 255);
    assert_eq!(at_limit, format!("{}:s:1", "u".repeat(251)));
    let over_limit = video_quality_event_id(&"u".repeat(252), "s", None, 1);
    assert_eq!(over_limit, "1ba5d2022c90e36cda55fa68ca44620740d689d077606e0cefc93560cf283425");
    let unicode_uuid = "😀".repeat(125);
    let unicode_readable = video_quality_event_id(&unicode_uuid, "s", None, 12);
    assert_eq!(unicode_readable.encode_utf16().count(), 255);
    assert_eq!(unicode_readable, format!("{unicode_uuid}:s:12"));
}

fn analytics_context(info: &SessionInfo) -> Context<'_> {
    Context { info, user_id: Some(7), space_user_id: "space-user-1".into() }
}

fn analytics_session(tab_id: &str) -> SessionInfo {
    SessionInfo {
        room_id: "room-1".into(),
        world: "world-1".into(),
        user_uuid: "user-1".into(),
        tab_id: tab_id.into(),
        analytics_enabled: true,
        ..SessionInfo::default()
    }
}

#[test]
fn a_backward_clock_adjustment_cannot_wrap_the_session_duration() {
    let analytics = analytics_for(&[]);
    let info = analytics_session("tab");
    let ctx = analytics_context(&info);
    let mut timed = Timed::default();
    timed.connected(&analytics, &ctx, now_ms() + 60_000);
    timed.close_all(&analytics, &ctx, "pusher_shutdown");
    let queue = analytics.pusher.as_ref().unwrap().queue.lock();
    let properties = &queue.back().unwrap()["properties"];
    assert_eq!(properties["durationSeconds"], 0);
    assert_eq!(properties["disconnectedAt"], properties["connectedAt"]);
}

#[test]
fn video_quality_caps_samples_at_max_events_per_report() {
    let analytics = analytics_for(&[]);
    let info = analytics_session("tab-1");
    let ctx = analytics_context(&info);
    let samples = (0..105)
        .map(|seq| pb::VideoQualitySampleMessage {
            stream_id: "stream-1".into(),
            space_name: "space".into(),
            client_event_time_ms: 1_700_000_000_000 + seq,
            sample_seq: Some(seq),
            direction: pb::VideoQualityStreamDirection::Outbound as i32,
            stream_category: pb::VideoQualityStreamCategory::Video as i32,
            transport_type: pb::VideoQualityTransportType::P2p as i32,
            ..Default::default()
        })
        .collect();

    analytics.video_quality(&ctx, pb::VideoQualityReportMessage { samples }, |_| true);

    assert_eq!(analytics.len(), MAX_EVENTS_PER_REPORT);
}

#[test]
fn catalog_limits_count_utf16_units_and_enforce_numeric_bounds() {
    let livekit = CATALOG["media.livekit.connected"].properties.as_ref().unwrap();
    let connected = |region: String| json!({"livekitServerUrl":"url","livekitRegion":region,"connectMs":0});
    assert!(livekit.accepts(&connected(format!("{}x", "😀".repeat(127)))));
    assert!(!livekit.accepts(&connected("😀".repeat(128))));
    let audio = CATALOG["media.audio_quality.sample"].properties.as_ref().unwrap();
    let sample = json!({"transportType":"SFU","windowSeconds":0.5,"streams":1,"concealedRatio":1,
        "concealmentEvents":0,"packetLossRatio":0,"maxJitterMs":0,"jitterBufferDelayMs":null});
    assert!(audio.accepts(&sample));
    for (key, bad) in [("streams", 0.5), ("windowSeconds", 0.0), ("deceleratedRatio", 1.1), ("maxJitterMs", -1.0)] {
        let mut invalid = sample.clone();
        invalid[key] = json!(bad);
        assert!(!audio.accepts(&invalid), "{key}");
    }
}

#[test]
fn catalog_fields_are_checked_before_queueing_events_and_opening_intervals() {
    let analytics = analytics_for(&[]);
    let info = analytics_session("tab");
    let ctx = analytics_context(&info);
    let mut timed = Timed::default();
    let report = |name: &str, props: Value| pb::AnalyticsEventMessage {
        event_name: name.into(),
        source: "front".into(),
        event_id: "id".into(),
        client_event_time_ms: 1_700_000_000_000,
        properties: Some(crate::wire::json_to(&props)),
    };
    let events = vec![
        report("menu.opened", Value::Null),
        report("room.visited", json!({})),
        report("room.visited", json!({"roomId":"room","roomGroup":1})),
        report("room.visited", json!({"roomId":"room","roomGroup":null,"client":"invalid"})),
        report("room.visited", json!({"roomId":"room","roomGroup":null,"extra":true})),
        report("timed_event.open", json!({"handle":"bad","eventName":"area.dwell"})),
        report(
            "timed_event.open",
            json!({"handle":"ok","eventName":"area.dwell","properties":{"areaId":"1","areaName":"Lobby"}}),
        ),
        report("timed_event.close", json!({"handle":"ok","endReason":false})),
    ];
    timed.report(&analytics, &ctx, pb::AnalyticsEventReportMessage { events });
    assert_eq!(timed.open.len(), 1);
    assert_eq!(timed.open[0].handle, "ok");
    let queue = analytics.pusher.as_ref().unwrap().queue.lock();
    assert_eq!(queue.iter().filter(|e| e["eventName"] == "room.visited").count(), 1);
    assert_eq!(queue[0]["eventName"], "menu.opened");
    assert_eq!(queue[0]["properties"], json!({}));
    assert_eq!(queue[1]["properties"]["extra"], true);
}

#[test]
fn invalid_client_ids_do_not_evict_valid_events_from_a_full_queue() {
    let analytics = analytics_for(&[("ANALYTICS_MAX_QUEUE_SIZE", "1")]);
    let info = analytics_session("tab-1");
    let ctx = analytics_context(&info);
    let mut timed = Timed::default();
    for valid in ["x".to_owned(), "r".repeat(255), format!("{}x", "😀".repeat(127))] {
        let events = [valid.clone(), String::new(), "r".repeat(256), "😀".repeat(128)]
            .into_iter()
            .map(|event_id| pb::AnalyticsEventMessage {
                event_name: "menu.opened".into(),
                source: "front".into(),
                client_event_time_ms: 1_700_000_000_000,
                event_id,
                properties: None,
            })
            .collect();
        timed.report(&analytics, &ctx, pb::AnalyticsEventReportMessage { events });
        let queue = analytics.pusher.as_ref().unwrap().queue.lock();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0]["eventId"], valid);
    }
}

#[test]
fn timed_open_and_close_hash_generated_ids_exceeding_utf16_limit() {
    let analytics = analytics_for(&[]);
    let info = analytics_session(&"t".repeat(240));
    let ctx = analytics_context(&info);
    let mut timed = Timed::default();
    let handle = "h".repeat(20);

    assert!(timed.open(&analytics, &ctx, &handle, "user.disconnected", Map::new(), 1_700_000_000_000));
    timed.close(&analytics, &ctx, &handle, "closed_by_client");

    let events: Vec<Value> = analytics.pusher.as_ref().unwrap().queue.lock().iter().cloned().collect();
    assert_eq!(events.len(), 2);
    for event in &events {
        let event_id = event["eventId"].as_str().expect("eventId string");
        assert!(
            event_id.encode_utf16().count() <= MAX_EVENT_ID_LENGTH_UTF16,
            "eventId exceeded UTF-16 limit: len={}",
            event_id.encode_utf16().count()
        );
        assert_eq!(event_id.len(), 64, "expected SHA-256 hex digest, got {event_id}");
        assert!(event_id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
    }
}
