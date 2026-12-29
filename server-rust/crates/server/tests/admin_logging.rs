//! Keep tracing capture in its own test process so concurrent Admin calls cannot affect it.
use std::sync::Arc;

use serde_json::json;
use wa_server::admin_api::{AdminApi, RoomAccess};

#[tokio::test]
async fn malformed_answers_log_only_the_endpoint_and_failure_kind() {
    // An admin that echoes the query it got (where the token is encoded) in an answer of the wrong shape.
    let app = axum::Router::new().fallback(|uri: axum::http::Uri| async move {
        axum::Json(json!({"echo": uri.to_string(), "diagnostic":"private-diagnostic"}))
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, app).into_future());

    struct Capture(Arc<parking_lot::Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let logs = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let sink = logs.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || Capture(sink.clone())).finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let admin = AdminApi::with(&base, "admin-token", json!({}), reqwest::Client::new());
    let play_uri = "http://play.test/_/global/maps.test/m.json";
    let map = admin.map_details(play_uri, Some(("u", Some("user-secret/+="))), None).await;
    let access = admin
        .room_access(RoomAccess {
            user_identifier: "u",
            play_uri,
            ip_address: "",
            character_texture_ids: &[],
            companion_texture_id: None,
            access_token: Some("user-secret/+="),
            chat_id: None,
            locale: None,
        })
        .await;
    assert_eq!(
        (map["code"].as_str(), access["code"].as_str()),
        (Some("MAP_VALIDATION"), Some("ROOM_ACCESS_VALIDATION"))
    );
    let logs = String::from_utf8(logs.lock().clone()).unwrap();
    assert!(logs.contains("/api/map") && logs.contains("/api/room/access"));
    assert_eq!(logs.matches("AdminSchemaError").count(), 2);
    for private in ["user-secret", "private-diagnostic", "play.test", "accessToken", "playUri"] {
        assert!(!logs.contains(private));
    }
}
