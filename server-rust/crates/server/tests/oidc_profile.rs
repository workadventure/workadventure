use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::get;
use axum::{Json, Router, serve};
use serde_json::{Value, json};
use wa_server::config::{Config, Env};
use wa_server::{AppState, router};

#[derive(Clone)]
struct FakeProvider {
    issuer: String,
    received_authorization: Arc<Mutex<Vec<String>>>,
}

async fn discovery(State(provider): State<FakeProvider>) -> Json<Value> {
    let issuer = provider.issuer;
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "userinfo_endpoint": format!("{issuer}/userinfo")
    }))
}

async fn userinfo(State(provider): State<FakeProvider>, headers: HeaderMap) -> Json<Value> {
    provider
        .received_authorization
        .lock()
        .unwrap()
        .push(headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned());
    Json(json!({
        "email": "user<&>\"'",
        "name": "<script>alert(1)</script>",
        "tags": ["editor&<"],
        "profile": "javascript:alert(1)"
    }))
}

#[tokio::test]
async fn profile_requires_access_token_and_safely_renders_provider_claims() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let provider = FakeProvider { issuer: issuer.clone(), received_authorization: Arc::new(Mutex::new(Vec::new())) };
    let captured = provider.received_authorization.clone();
    let provider_app = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/userinfo", get(userinfo))
        .with_state(provider);
    let provider_task = tokio::spawn(async move { serve(listener, provider_app).await.unwrap() });

    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("PUSHER_URL".to_owned(), "https://play.test".to_owned()),
            ("OPENID_CLIENT_ID".to_owned(), "test-client".to_owned()),
            ("OPENID_CLIENT_ISSUER".to_owned(), issuer),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    let state = AppState::new(config);
    let app_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let app_url = format!("http://{}", app_listener.local_addr().unwrap());
    let app_task = tokio::spawn(async move { serve(app_listener, router(state)).await.unwrap() });

    for (query, error) in [
        ("", "Parameter accessToken: Required"),
        ("?accessToken=one&accessToken=two", "Parameter accessToken: Expected string, received array"),
    ] {
        let response = reqwest::get(format!("{app_url}/profile{query}")).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.json::<Value>().await.unwrap(), json!([error]));
    }
    assert!(captured.lock().unwrap().is_empty());

    let response = reqwest::Client::new()
        .get(format!("{app_url}/profile"))
        .query(&[("accessToken", "profile-test-token")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html");
    let html = response.text().await.unwrap();
    assert!(html.contains("Profile validated by domain:"));
    assert!(html.contains("user&lt;&amp;&gt;&quot;&#39;"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("editor&amp;&lt;"));
    assert!(html.contains("src=\"/static/images/logo-WA-min.png\""));
    assert!(!html.contains("javascript:"));
    assert_eq!(captured.lock().unwrap().as_slice(), &["Bearer profile-test-token"]);

    app_task.abort();
    provider_task.abort();
}
