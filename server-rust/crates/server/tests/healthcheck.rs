use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use std::process::Command;

async fn probe(app: Router, override_port: bool) -> bool {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let status = tokio::task::spawn_blocking(move || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_workadventure-server"));
        command.env_clear().arg("healthcheck");
        if override_port {
            command.env("SERVER_HTTP_PORT", port).env("PUSHER_HTTP_PORT", "0");
        } else {
            command.env("PUSHER_HTTP_PORT", port);
        }
        command.status().unwrap()
    })
    .await
    .unwrap();
    server.abort();
    status.success()
}

#[tokio::test]
async fn healthcheck_requires_a_direct_successful_pong_on_the_configured_port() {
    let ping = || Router::new().route("/ping", get(|| async { "pong" }));
    assert!(probe(ping(), false).await);
    assert!(probe(ping(), true).await);
    let wrong_service = Router::new().route("/ping", get(|| async { "OK" }));
    assert!(!probe(wrong_service, false).await);
    let unavailable = Router::new().route("/ping", get(|| async { (StatusCode::SERVICE_UNAVAILABLE, "pong") }));
    assert!(!probe(unavailable, false).await);
    let redirect = Router::new()
        .route("/ping", get(|| async { axum::response::Redirect::temporary("/other") }))
        .route("/other", get(|| async { "pong" }));
    assert!(!probe(redirect, false).await);
}
