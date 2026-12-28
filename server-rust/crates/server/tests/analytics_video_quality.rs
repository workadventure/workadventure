use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router, serve};
use serde_json::Value;
use wa_proto::messages as pb;
use wa_server::admin_api::AdminApi;
use wa_server::analytics::{Analytics, Context};
use wa_server::config::{Config, Env};
use wa_server::session::SessionInfo;

#[derive(Clone, Default)]
struct Received(Arc<Mutex<Vec<(String, Value)>>>);

async fn receive(State(received): State<Received>, headers: HeaderMap, Json(batch): Json<Value>) -> StatusCode {
    received.0.lock().unwrap().push((
        headers.get("authorization").and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned(),
        batch,
    ));
    StatusCode::ACCEPTED
}

fn sample(stream_id: String, client_ms: u64, sample_seq: Option<u64>) -> pb::VideoQualitySampleMessage {
    pb::VideoQualitySampleMessage {
        stream_id,
        space_name: "space".into(),
        client_event_time_ms: client_ms,
        sample_seq,
        direction: pb::VideoQualityStreamDirection::Outbound as i32,
        stream_category: pb::VideoQualityStreamCategory::Video as i32,
        transport_type: pb::VideoQualityTransportType::P2p as i32,
        ..Default::default()
    }
}

#[tokio::test]
async fn video_quality_analytics_reaches_admin_with_full_batch_and_deterministic_ids() {
    let received = Received::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_address = listener.local_addr().unwrap();
    let fake_admin = Router::new().route("/api/analytics/events-batch", post(receive)).with_state(received.clone());
    let admin_task = tokio::spawn(async move { serve(listener, fake_admin).await.unwrap() });

    let config = Config::load(Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect())).unwrap();
    let admin = AdminApi::with(
        &format!("http://{admin_address}"),
        "analytics-admin-token",
        serde_json::json!({"api/analytics/events-batch": "v1"}),
        reqwest::Client::new(),
    );
    let analytics = Analytics::new(&config, &admin, reqwest::Client::new()).expect("analytics capability enabled");
    let info = SessionInfo {
        room_id: "room-1".into(),
        world: "world-1".into(),
        user_uuid: "uuid".into(),
        tab_id: "tab-1".into(),
        tags: vec!["member".into()],
        ip_address: "203.0.113.4".into(),
        analytics_enabled: true,
        ..SessionInfo::default()
    };
    let context = Context { info: &info, user_id: Some(7), space_user_id: "space-user-1".into() };
    let long_stream_id = "x".repeat(250);
    analytics.video_quality(
        &context,
        pb::VideoQualityReportMessage {
            samples: vec![
                sample("stream".into(), 1_000, None),
                sample("stream".into(), 1_001, Some(0)),
                sample(long_stream_id, 1_234, None),
            ],
        },
        |_| true,
    );
    analytics.flush(None).await;

    let calls = received.0.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "Bearer analytics-admin-token");
    let batch = &calls[0].1;
    assert_eq!(batch["schemaVersion"], 1);
    assert_eq!(batch["pusherInstanceId"], "pusher");
    assert!(batch["sentAt"].as_str().unwrap().ends_with('Z'));
    let events = batch["events"].as_array().unwrap();
    assert_eq!(events.len(), 3);
    let event = &events[0];
    assert_eq!(event["eventName"], "media.video_quality.sample");
    assert_eq!(event["source"], "pusher");
    assert_eq!(event["clientEventTime"], "1970-01-01T00:00:01.000Z");
    assert!(event["pusherReceivedAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(event["eventId"], "uuid:stream:1000");
    assert_eq!(event["userUuid"], "uuid");
    assert_eq!(event["userId"], 7);
    assert_eq!(event["spaceUserId"], "space-user-1");
    assert_eq!(event["clientIp"], "203.0.113.4");
    assert_eq!(event["world"], "world-1");
    assert_eq!(event["roomId"], "room-1");
    assert_eq!(event["tabId"], "tab-1");
    assert_eq!(event["tags"], serde_json::json!(["member"]));
    assert_eq!(event["properties"]["sampleSeq"], Value::Null);
    assert_eq!(events[1]["eventId"], "uuid:stream:0");
    assert_eq!(events[1]["properties"]["sampleSeq"], 0);
    let hashed_id = events[2]["eventId"].as_str().unwrap();
    assert_eq!(hashed_id.len(), 64);
    assert!(hashed_id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
    assert_eq!(events[2]["properties"]["streamId"].as_str().unwrap().len(), 250);

    admin_task.abort();
}
