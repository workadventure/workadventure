use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use uuid::Uuid;
use wa_server::config::{Config, Env};
use wa_server::error::{ApiError, ErrorReport};
use wa_server::{AppState, observability};

static PREVIOUS_PANIC_HOOK_CALLS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Default)]
struct Captures(Arc<Mutex<Vec<(String, String)>>>);

async fn capture(State(captures): State<Captures>, uri: Uri, body: Bytes) -> StatusCode {
    captures.0.lock().unwrap().push((uri.path().to_owned(), String::from_utf8(body.to_vec()).unwrap()));
    StatusCode::SERVICE_UNAVAILABLE
}

#[derive(Clone)]
struct GatedCaptures {
    batches: Arc<Mutex<Vec<Value>>>,
    active: Arc<AtomicUsize>,
    peak_active: Arc<AtomicUsize>,
    batch_started: Arc<tokio::sync::Notify>,
    release_first: Arc<tokio::sync::Semaphore>,
}

impl Default for GatedCaptures {
    fn default() -> Self {
        Self {
            batches: Arc::new(Mutex::new(Vec::new())),
            active: Arc::new(AtomicUsize::new(0)),
            peak_active: Arc::new(AtomicUsize::new(0)),
            batch_started: Arc::new(tokio::sync::Notify::new()),
            release_first: Arc::new(tokio::sync::Semaphore::new(0)),
        }
    }
}

async fn capture_gated_batch(State(captures): State<GatedCaptures>, Json(body): Json<Value>) -> StatusCode {
    let batch_number = {
        let mut batches = captures.batches.lock().unwrap();
        batches.push(body);
        batches.len()
    };
    let active = captures.active.fetch_add(1, Ordering::SeqCst) + 1;
    captures.peak_active.fetch_max(active, Ordering::SeqCst);
    captures.batch_started.notify_one();
    if batch_number == 1 {
        let permit = captures.release_first.acquire().await.unwrap();
        permit.forget();
    }
    captures.active.fetch_sub(1, Ordering::SeqCst);
    StatusCode::OK
}

#[derive(Clone, Default)]
struct JsonCaptures(Arc<Mutex<Vec<(String, HeaderMap, Value)>>>);

async fn capture_json(
    State(captures): State<JsonCaptures>,
    uri: Uri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> StatusCode {
    captures.0.lock().unwrap().push((uri.path().to_owned(), headers, body));
    StatusCode::OK
}

async fn wait_for_posthog_batches(captures: &Captures, count: usize, timeout: Duration) {
    tokio::time::timeout(timeout, async {
        loop {
            let batch_count = captures.0.lock().unwrap().iter().filter(|(path, _)| path == "/batch/").count();
            if batch_count >= count {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("PostHog batch flush deadline");
}

fn raw(pairs: &[(&str, String)]) -> Env {
    Env::new(pairs.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect())
}

fn sentry_event(envelope: &str) -> Value {
    sentry_item(envelope, "event")
}

fn sentry_item(envelope: &str, kind: &str) -> Value {
    let mut lines = envelope.splitn(3, '\n');
    let header: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let item: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let payload = lines.next().unwrap();
    assert!(header["sent_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(item["type"], kind);
    assert_eq!(item["length"], payload.len());
    let event: Value = serde_json::from_str(payload).unwrap();
    let id = header["event_id"].as_str().unwrap();
    assert_eq!(id.len(), 32);
    assert!(Uuid::parse_str(id).is_ok());
    assert_eq!(event["event_id"], id);
    event
}

struct OpenIdServer {
    server: String,
    client: reqwest::Client,
    captures: Captures,
    observability: Arc<observability::Observability>,
    discoveries: Arc<AtomicUsize>,
}

async fn openid_server() -> OpenIdServer {
    let captures = Captures::default();
    let sink_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = sink_listener.local_addr().unwrap();
    let issuer = format!("http://{address}");
    let metadata = json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/auth"),
        "token_endpoint": format!("{issuer}/private-token"),
        "userinfo_endpoint": format!("{issuer}/userinfo"),
        "revocation_endpoint": format!("{issuer}/private-revoke"),
    });
    let discoveries = Arc::new(AtomicUsize::new(0));
    let count = discoveries.clone();
    let sink = Router::new()
        .route("/api/42/envelope/", post(capture))
        .route(
            "/userinfo",
            get(|headers: HeaderMap| async move {
                let status = if headers["authorization"] == "Bearer private-refused" {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::BAD_GATEWAY
                };
                (status, "private-provider-diagnostic")
            }),
        )
        .route(
            "/.well-known/openid-configuration",
            get(move || async move {
                count.fetch_add(1, Ordering::SeqCst);
                Json(metadata)
            }),
        )
        .route(
            "/private-revoke",
            post(|body: String| async move {
                let status = match body.as_str() {
                    "token=private-access" => StatusCode::UNAUTHORIZED,
                    "token=private-refresh&token_type_hint=refresh_token" => StatusCode::BAD_GATEWAY,
                    "token=pending" => StatusCode::ACCEPTED,
                    "token=accepted" => StatusCode::OK,
                    _ => StatusCode::BAD_REQUEST,
                };
                (status, "private-provider-diagnostic")
            }),
        )
        .route(
            "/private-token",
            post(|body: String| async move {
                if body.contains("code=private-invalid") {
                    Json(json!({"access_token":"private-access","id_token":"private-invalid-token"}))
                } else {
                    Json(json!({"access_token":"private-access"}))
                }
            }),
        )
        .with_state(captures.clone());
    tokio::spawn(async move { axum::serve(sink_listener, sink).await.unwrap() });

    let state = AppState::new(
        Config::load(raw(&[
            ("SECRET_KEY", "test-key".into()),
            ("PUSHER_URL", "https://play.test".into()),
            ("FRONT_URL", "https://play.test".into()),
            ("OPENID_CLIENT_ID", "private-client".into()),
            ("OPENID_CLIENT_SECRET", "private-secret".into()),
            ("OPENID_CLIENT_ISSUER", issuer),
            ("SENTRY_DSN_PUSHER", format!("http://public-key@{address}/42")),
        ]))
        .unwrap(),
    );
    let observability = state.observability.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, wa_server::router(state)).await.unwrap() });
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    OpenIdServer { server, client, captures, observability, discoveries }
}

#[tokio::test]
async fn local_logout_skips_provider_discovery() {
    let OpenIdServer { server, client, discoveries, .. } = openid_server().await;
    let token =
        wa_server::jwt::create("test-key", wa_server::jwt::Claims { identifier: "guest".into(), ..Default::default() });
    let world = "https://play.test/room";
    let response =
        client.get(format!("{server}/logout")).query(&[("playUri", world), ("token", &token)]).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(response.headers()["location"], world);
    assert_eq!(discoveries.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn logout_reports_both_refusals_without_exposing_tokens_or_interfering_with_redirects() {
    let OpenIdServer { server, client, captures, observability, .. } = openid_server().await;
    for (access, refresh) in [("private-access", Some("private-refresh")), ("pending", None), ("accepted", None)] {
        let token = wa_server::jwt::create(
            "test-key",
            wa_server::jwt::Claims {
                identifier: "private-user".into(),
                access_token: Some(access.into()),
                encrypted_refresh_token: refresh.map(|t| wa_server::oidc::seal("test-key", t)),
                ..Default::default()
            },
        );
        let world = "https://play.test/private-room";
        let response = client
            .get(format!("{server}/logout"))
            .query(&[("playUri", world), ("token", &token)])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(response.headers()["location"], world);
    }
    observability.flush().await;
    let mut messages = Vec::new();
    for (_, envelope) in captures.0.lock().unwrap().iter() {
        assert!(!envelope.contains("private-"));
        let event = sentry_event(envelope);
        let exception = &event["exception"]["values"][0];
        assert_eq!(exception["type"], "OpenIdRevocationError");
        messages.push(exception["value"].as_str().unwrap().to_owned());
    }
    messages.sort();
    assert_eq!(
        messages,
        [
            "OpenID access token revocation returned HTTP 202",
            "OpenID access token revocation returned HTTP 401",
            "OpenID refresh token revocation returned HTTP 502"
        ]
    );
}

#[tokio::test]
async fn profile_errors_distinguish_invalid_sessions_from_provider_failures_without_token_data() {
    let OpenIdServer { server, client, captures, observability, discoveries } = openid_server().await;
    for path in ["/profile", "/profile?accessToken=private-first&accessToken=private-second"] {
        let response = client.get(format!("{server}{path}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(discoveries.load(Ordering::SeqCst), 0);
    for path in [
        "/profile-callback?token=private-session&playUri=https://private-room.test",
        "/profile?accessToken=private-refused",
        "/profile?accessToken=private-unavailable",
    ] {
        let response = client.get(format!("{server}{path}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.text().await.unwrap(), "Token cannot be checked on OpenID connect provider");
    }
    observability.flush().await;
    let received = captures.0.lock().unwrap();
    let mut messages = Vec::new();
    for (_, envelope) in received.iter() {
        assert!(!envelope.contains("private-"));
        let event = sentry_event(envelope);
        let exception = &event["exception"]["values"][0];
        assert_eq!(exception["type"], "OpenIdProfileError");
        messages.push(exception["value"].as_str().unwrap().to_owned());
    }
    messages.sort();
    assert_eq!(
        messages,
        ["Profile access token refused", "Profile session invalid", "Profile userinfo request failed"]
    );
}

#[tokio::test]
async fn openid_failures_report_the_stage_without_the_sign_in_session() {
    let OpenIdServer { server, client, captures, observability, .. } = openid_server().await;
    let callback = format!("{server}/openid-callback");
    let expired = client.get(&callback).send().await.unwrap();
    assert_eq!(expired.status(), StatusCode::BAD_REQUEST);
    for code in ["private-missing", "private-invalid"] {
        let login =
            client.get(format!("{server}/login-screen?playUri=https://play.test/private-room")).send().await.unwrap();
        let cookies = login
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|v| v.to_str().unwrap().split(';').next().unwrap())
            // Browsers discard the expired desktop transaction on web login.
            .filter(|pair| !pair.ends_with('='))
            .collect::<Vec<_>>()
            .join("; ");
        let url = reqwest::Url::parse(login.headers()["location"].to_str().unwrap()).unwrap();
        let state = url.query_pairs().find(|(k, _)| k == "state").unwrap().1;
        let response = client
            .get(&callback)
            .header("cookie", cookies)
            .query(&[("code", code), ("state", state.as_ref())])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.text().await.unwrap(), "An error occurred while connecting to OpenID Provider");
    }
    observability.flush().await;
    let received = captures.0.lock().unwrap();
    let mut messages = Vec::new();
    for (_, envelope) in received.iter() {
        assert!(!envelope.contains("private-"));
        let event = sentry_event(envelope);
        let exception = &event["exception"]["values"][0];
        assert_eq!(exception["type"], "OpenIdCallbackError");
        messages.push(exception["value"].as_str().unwrap().to_owned());
    }
    messages.sort();
    assert_eq!(messages, ["OpenID code exchange failed", "OpenID identity token rejected"]);
}

#[tokio::test]
async fn admin_failures_reach_sentry_without_credentials_or_tenant_details() {
    let captures = Captures::default();
    let sink_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_address = sink_listener.local_addr().unwrap();
    let sink = Router::new()
        .route("/api/42/envelope/", post(capture))
        .route(
            "/white-label/cf-challenge",
            get(|uri: Uri| async move {
                match uri.query() {
                    Some("host=private-unavailable.test") => {
                        (StatusCode::SERVICE_UNAVAILABLE, "private-diagnostic").into_response()
                    }
                    Some("host=private-interrupted.test") => {
                        let stream = futures_util::stream::once(async {
                            Err::<Bytes, _>(std::io::Error::other("private-interruption"))
                        });
                        axum::body::Body::from_stream(stream).into_response()
                    }
                    _ => Json(json!({"error":"private-data"})).into_response(),
                }
            }),
        )
        .route("/api/save-name", post(|| async { (StatusCode::FORBIDDEN, "private-diagnostic") }))
        .route("/api/woka/list", get(|| async { Json(json!({"unexpected":"private-data"})) }))
        .route("/api/companion/list", get(|| async { (StatusCode::BAD_GATEWAY, "private-data") }))
        .with_state(captures.clone());
    tokio::spawn(async move { axum::serve(sink_listener, sink).await.unwrap() });

    let config = Config::load(raw(&[
        ("SECRET_KEY", "test-key".into()),
        ("ADMIN_API_TOKEN", "private-admin".into()),
        ("SENTRY_DSN_PUSHER", format!("http://public-key@{sink_address}/42")),
    ]))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &format!("http://{sink_address}"),
        "private-admin",
        json!({"api/woka/list":"v1","api/companion/list":"v1","api/save-name":"v1"}),
        state.http.clone(),
    ));
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    let room = state.rooms.get_or_spawn("private-room", || tx);
    room.try_send(wa_server::room_actor::RoomCmd::Refresh).unwrap();
    let observability = state.observability.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, wa_server::router(state)).await.unwrap() });

    let client = reqwest::Client::new();
    let token = wa_server::jwt::create(
        "test-key",
        wa_server::jwt::Claims {
            identifier: "private-user".into(),
            access_token: Some("private-access".into()),
            ..Default::default()
        },
    );
    let paths = ["woka/list", "companion/list"];
    for path in paths {
        let url = format!("{server}/{path}?roomUrl=https://play.test/private-room");
        let missing = client.get(&url).send().await.unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(missing.text().await.unwrap(), "Undefined authorization header");
        let invalid = client.get(&url).header("Authorization", "private-credential").send().await.unwrap();
        assert_eq!(invalid.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(invalid.text().await.unwrap(), "Invalid token sent");
        let failed = client.get(&url).header("Authorization", &token).send().await.unwrap();
        assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(failed.text().await.unwrap(), "Error on getting data");
    }

    for host in ["private-unavailable.test", "private-invalid.test", "private-interrupted.test"] {
        let challenge = client
            .get(format!("{server}/.well-known/cf-custom-hostname-challenge/private-code"))
            .header("Host", host)
            .send()
            .await
            .unwrap();
        assert_eq!(challenge.status().as_u16(), 526);
        assert_eq!(challenge.text().await.unwrap(), "Fail on challenging hostname");
    }

    let refused = client
        .post(format!("{server}/save-name"))
        .header("Authorization", &token)
        .json(&json!({"name":"private-name","roomUrl":"https://play.test/private-room"}))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(!refused.text().await.unwrap().contains("private-"));
    let timeout = client
        .post(format!("{server}/message"))
        .header("Authorization", "private-admin")
        .json(&json!({"targets":["private-room"], "type":"message", "text":"private-notice"}))
        .send()
        .await
        .unwrap();
    assert_eq!(timeout.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!timeout.text().await.unwrap().contains("private-"));
    observability.flush().await;
    let received = captures.0.lock().unwrap();
    let mut reports = Vec::new();
    for (_, envelope) in received.iter() {
        assert!(!envelope.contains("private-"));
        assert!(!envelope.contains(&token));
        let event = sentry_event(envelope);
        assert_eq!(event["tags"]["entryPoint"], "pusher.error");
        let exception = &event["exception"]["values"][0];
        reports.push((exception["type"].as_str().unwrap().to_owned(), exception["value"].as_str().unwrap().to_owned()));
    }
    reports.sort();
    assert_eq!(
        reports,
        [
            ("CatalogAuthenticationError".into(), "Invalid token for api/companion/list".into()),
            ("CatalogAuthenticationError".into(), "Invalid token for api/woka/list".into()),
            ("CatalogRequestError".into(), "Failed to fetch api/companion/list".into()),
            ("CatalogSchemaError".into(), "Invalid catalog for api/woka/list".into()),
            ("HostnameChallengeRequestError".into(), "Admin returned status 503 for hostname challenge".into()),
            ("HostnameChallengeRequestError".into(), "Failed to fetch hostname challenge".into()),
            ("HostnameChallengeSchemaError".into(), "Expected a string from the hostname challenge".into()),
            ("ProfileSaveError".into(), "/api/save-name failed with status 403".into()),
            ("RoomDeliveryTimeout".into(), "Admin room delivery timed out".into()),
        ]
    );
}

#[tokio::test]
async fn http_errors_and_unhandled_panics_reach_telemetry_without_changing_responses() {
    PREVIOUS_PANIC_HOOK_CALLS.store(0, Ordering::SeqCst);
    let captures = Captures::default();
    let sink_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_address = sink_listener.local_addr().unwrap();
    let sink = Router::new()
        .route("/batch/", post(capture))
        .route("/api/42/envelope/", post(capture))
        .with_state(captures.clone());
    tokio::spawn(async move { axum::serve(sink_listener, sink).await.unwrap() });

    let posthog_url = format!("http://{sink_address}/");
    let sentry_dsn = format!("http://public-key@{sink_address}/42");
    let config = Config::load(raw(&[
        ("SECRET_KEY", "test-key".into()),
        ("POSTHOG_API_KEY", "phc-test-project".into()),
        ("POSTHOG_URL", posthog_url),
        ("SENTRY_DSN_PUSHER", sentry_dsn),
        ("OBSERVABILITY_ENVIRONMENT", "integration-test".into()),
        ("OBSERVABILITY_RELEASE", "release-42".into()),
    ]))
    .unwrap();
    let state = AppState::new(config);
    let observability = state.observability.clone();
    let app = Router::new()
        .route(
            "/test-error",
            get(|| async {
                let response = (StatusCode::BAD_GATEWAY, Json(json!({"reason": "upstream failure"}))).into_response();
                ApiError::new(
                    response,
                    ErrorReport::new(
                        "UpstreamError",
                        "request https://private.example/path?accessToken=hidden#fragment alice@example.test",
                        "pusher.error",
                    ),
                )
            }),
        )
        .route("/plain-server-error", get(|| async { (StatusCode::SERVICE_UNAVAILABLE, "maintenance body") }))
        .layer(axum::middleware::from_fn_with_state(state.clone(), observability::capture_errors))
        .with_state(state);
    let server_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_url = format!("http://{}", server_listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(server_listener, app).await.unwrap() });

    let response = reqwest::get(format!("{server_url}/test-error")).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(response.text().await.unwrap(), r#"{"reason":"upstream failure"}"#);
    let plain_error = reqwest::get(format!("{server_url}/plain-server-error")).await.unwrap();
    assert_eq!(plain_error.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(plain_error.text().await.unwrap(), "maintenance body");

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        PREVIOUS_PANIC_HOOK_CALLS.fetch_add(1, Ordering::SeqCst);
        default_hook(info);
    }));
    observability::install_panic_hook(observability.clone());
    let panic = std::panic::catch_unwind(|| panic!("unhandled Bearer panic-secret"));
    assert!(panic.is_err());
    assert_eq!(PREVIOUS_PANIC_HOOK_CALLS.load(Ordering::SeqCst), 1);

    observability.flush().await;
    let received = captures.0.lock().unwrap().clone();
    let posthog = received.iter().find(|(path, _)| path == "/batch/").expect("PostHog request");
    let batch: Value = serde_json::from_str(&posthog.1).unwrap();
    assert_eq!(batch["api_key"], "phc-test-project");
    assert_eq!(batch["batch"].as_array().unwrap().len(), 3);
    let http_error = batch["batch"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["properties"]["$exception_list"][0]["type"] == "HttpError")
        .expect("generic 5xx report");
    assert_eq!(http_error["properties"]["$exception_list"][0]["value"], "HTTP 503 response");
    for event in batch["batch"].as_array().unwrap() {
        assert_eq!(event["event"], "$exception");
        assert_eq!(Uuid::parse_str(event["distinct_id"].as_str().unwrap()).unwrap().get_version_num(), 4);
        assert_eq!(Uuid::parse_str(event["uuid"].as_str().unwrap()).unwrap().get_version_num(), 7);
        assert_eq!(event["properties"]["$process_person_profile"], false);
        assert_eq!(event["properties"]["service"], "pusher");
        assert_eq!(event["properties"]["environment"], "integration-test");
        assert_eq!(event["properties"]["release"], "release-42");
        assert_eq!(event["properties"]["entryPoint"], "pusher.error");
        let exception = &event["properties"]["$exception_list"][0];
        let diagnostic = exception["value"].as_str().unwrap();
        assert!(!diagnostic.contains("hidden"));
        assert!(!diagnostic.contains("fragment"));
        assert!(!diagnostic.contains("alice@example.test"));
        assert!(!diagnostic.contains("panic-secret"));
        assert_eq!(event["properties"]["$lib"], "posthog-node");
        assert_eq!(event["properties"]["$lib_version"], "5.70.0");
        assert_eq!(event["properties"]["$geoip_disable"], true);
    }

    let sentry_events = received.iter().filter(|(path, _)| path == "/api/42/envelope/").collect::<Vec<_>>();
    assert_eq!(sentry_events.len(), 3);
    for (_, envelope) in sentry_events {
        let event = sentry_event(envelope);
        assert_eq!(event["exception"]["values"][0]["mechanism"]["handled"], true);
        if event["exception"]["values"][0]["type"] == "UpstreamError" {
            let forwarded = event["exception"]["values"][0]["value"].as_str().unwrap();
            assert!(!forwarded.contains("hidden"), "Sentry leaked query secret: {forwarded}");
            assert!(!forwarded.contains("fragment"), "Sentry leaked URL fragment: {forwarded}");
            assert!(!forwarded.contains("alice@example.test"), "Sentry leaked email: {forwarded}");
        }
        let formatted = event["message"]["formatted"].as_str().unwrap();
        assert!(!formatted.contains("hidden"), "Sentry message leaked query secret: {formatted}");
        assert!(!formatted.contains("alice@example.test"), "Sentry message leaked email: {formatted}");
        assert!(!formatted.contains("panic-secret"), "Sentry message leaked panic secret: {formatted}");
    }

    let duplicate = ErrorReport::new("DuplicateError", "same report", "pusher.error");
    observability.capture(duplicate.clone());
    observability.capture(duplicate);
    observability.flush().await;
    let deduplicated = captures.0.lock().unwrap().clone();
    let duplicate_batch = deduplicated
        .iter()
        .filter(|(path, _)| path == "/batch/")
        .nth(1)
        .map(|(_, body)| serde_json::from_str::<Value>(body).unwrap())
        .expect("deduplicated PostHog batch");
    assert_eq!(duplicate_batch["batch"].as_array().unwrap().len(), 1);
    assert_eq!(deduplicated.iter().filter(|(path, _)| path == "/api/42/envelope/").count(), 4);

    for _ in 0..20 {
        observability.capture(ErrorReport::new("BatchError", "threshold event", "pusher.error"));
    }
    wait_for_posthog_batches(&captures, 3, Duration::from_secs(2)).await;
    let batches = captures
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|(path, _)| path == "/batch/")
        .map(|(_, body)| serde_json::from_str::<Value>(body).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(batches[2]["batch"].as_array().unwrap().len(), 20);

    let (shutdown, receiver) = tokio::sync::watch::channel(false);
    let flusher = observability.clone().spawn(receiver);
    observability.capture(ErrorReport::new("TimerError", "interval event", "pusher.error"));
    wait_for_posthog_batches(&captures, 4, Duration::from_secs(12)).await;
    shutdown.send(true).unwrap();
    flusher.await.unwrap();
    let batches = captures
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|(path, _)| path == "/batch/")
        .map(|(_, body)| serde_json::from_str::<Value>(body).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(batches[3]["batch"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn intentional_readiness_503s_are_not_captured_but_other_503s_are() {
    let captures = Captures::default();
    let sink_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_address = sink_listener.local_addr().unwrap();
    let sink = Router::new().route("/batch/", post(capture)).with_state(captures.clone());
    tokio::spawn(async move { axum::serve(sink_listener, sink).await.unwrap() });

    let posthog_url = format!("http://{sink_address}/");
    let config = Config::load(raw(&[
        ("SECRET_KEY", "test-key".into()),
        ("ASSETS_INTERNAL_URL", "http://assets.test".into()),
        ("POSTHOG_API_KEY", "phc-test-project".into()),
        ("POSTHOG_URL", posthog_url),
    ]))
    .unwrap();
    let state = AppState::new(config);
    assert!(!state.is_ready());
    let app = wa_server::http::routes()
        .merge(Router::new().route(
            "/ordinary-server-error",
            get(|| async { (StatusCode::SERVICE_UNAVAILABLE, "ordinary service failure") }),
        ))
        .layer(axum::middleware::from_fn_with_state(state.clone(), observability::capture_errors))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    for (shutting_down, status, body) in [(false, 200, "pong"), (true, 503, "ko")] {
        state.shutdown.send_replace(shutting_down);
        for path in ["/ping-backs", "/ping-back"] {
            let response = reqwest::get(format!("{server_url}{path}")).await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.text().await.unwrap(), body);
        }
    }
    state.shutdown.send_replace(false);
    for path in ["/ready", "/api-version"] {
        assert_eq!(
            reqwest::get(format!("{server_url}{path}")).await.unwrap().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    assert_eq!(
        reqwest::get(format!("{server_url}/ordinary-server-error")).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    state.observability.flush().await;
    let received = captures.0.lock().unwrap().clone();
    assert_eq!(received.len(), 1, "only the unmarked 503 should reach PostHog");
    let batch: Value = serde_json::from_str(&received[0].1).unwrap();
    assert_eq!(batch["batch"].as_array().unwrap().len(), 1);
    assert_eq!(batch["batch"][0]["properties"]["$exception_list"][0]["value"], "HTTP 503 response");
}

async fn sentry_sink(captures: &Captures) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let sink = Router::new().route("/api/42/envelope/", post(capture)).with_state(captures.clone());
    tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
    address
}

#[tokio::test]
async fn a_deliberate_refusal_is_answered_without_an_error_report() {
    let captures = Captures::default();
    let address = sentry_sink(&captures).await;
    let mut config = Config::load(raw(&[
        ("SECRET_KEY", "test-key".into()),
        ("ADMIN_SOCKETS_TOKEN", "fixture".into()),
        ("SENTRY_DSN_PUSHER", format!("http://public-key@{address}/42")),
    ]))
    .unwrap();
    config.max_connections = Some(0);
    let state = AppState::new(config);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = listener.local_addr().unwrap();
    let app = wa_server::router(state.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let disabled = reqwest::get(format!("http://{server}/metrics")).await.unwrap();
    assert_eq!(disabled.status(), StatusCode::NOT_IMPLEMENTED);
    assert_eq!(disabled.text().await.unwrap(), "Prometheus endpoint is disabled.");

    let refused = async |path: &str| {
        let error = tokio_tungstenite::connect_async(format!("ws://{server}{path}")).await.unwrap_err();
        let tokio_tungstenite::tungstenite::Error::Http(response) = error else { panic!("{path}: {error}") };
        assert_eq!(response.status(), 503, "{path}");
    };
    refused("/ws/room").await;
    state.shutdown.send_replace(true);
    refused("/ws/room").await;
    refused("/ws/admin/rooms").await;

    state.observability.flush().await;
    let reports = captures.0.lock().unwrap();
    let reported: Vec<_> =
        reports.iter().map(|(_, body)| sentry_event(body)["exception"]["values"][0]["value"].clone()).collect();
    assert_eq!(reported, Vec::<Value>::new());
}

#[tokio::test]
async fn a_legacy_dsn_reports_with_its_public_key_only() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let sink = Router::new().route(
        "/api/42/envelope/",
        post(move |uri: Uri, headers: HeaderMap| async move {
            seen.lock().unwrap().push((uri.query().unwrap_or_default().to_owned(), headers));
            StatusCode::OK
        }),
    );
    tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
    for dsn in [format!("http://public:legacy-secret@{address}/42"), format!("http://public@{address}/42?timeout=5#x")]
    {
        let config = raw(&[("SECRET_KEY", "test-key".into()), ("SENTRY_DSN_PUSHER", dsn.clone())]);
        let config = Config::load(config).unwrap();
        let observability = Arc::new(observability::Observability::new(&config.raw, reqwest::Client::new()));
        observability.capture(ErrorReport::new("PusherError", "pusher failed", "pusher.error"));
        observability.flush().await;

        let requests = std::mem::take(&mut *requests.lock().unwrap());
        assert_eq!(requests.len(), 1, "the error reaches the project of {dsn}");
        let (query, headers) = &requests[0];
        assert!(query.contains("sentry_key=public&"), "{query}");
        assert!(!query.contains("legacy-secret") && !query.contains("timeout"), "{query}");
        assert!(!headers.contains_key("authorization"), "only the public key is sent");
    }
}

#[tokio::test]
async fn pending_reports_are_capped_and_flush_requests_are_single_flight() {
    let captures = GatedCaptures::default();
    let sink_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_address = sink_listener.local_addr().unwrap();
    let sink = Router::new().route("/batch/", post(capture_gated_batch)).with_state(captures.clone());
    tokio::spawn(async move { axum::serve(sink_listener, sink).await.unwrap() });

    let config = Config::load(raw(&[
        ("SECRET_KEY", "test-key".into()),
        ("POSTHOG_API_KEY", "phc-test-project".into()),
        ("POSTHOG_URL", format!("http://{sink_address}/")),
    ]))
    .unwrap();
    let observability = Arc::new(observability::Observability::new(&config.raw, reqwest::Client::new()));
    for index in 0..20 {
        observability.capture(ErrorReport::new("QueueError", format!("report-{index}"), "pusher.error"));
    }
    tokio::time::timeout(Duration::from_secs(2), captures.batch_started.notified()).await.unwrap();
    assert_eq!(captures.batches.lock().unwrap()[0]["batch"].as_array().unwrap().len(), 20);

    for index in 20..170 {
        observability.capture(ErrorReport::new("QueueError", format!("report-{index}"), "pusher.error"));
    }
    let pending_flush = observability.clone();
    let (attempted, attempt_started) = tokio::sync::oneshot::channel();
    let manual_flush = tokio::spawn(async move {
        let _ = attempted.send(());
        pending_flush.flush().await;
    });
    attempt_started.await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), captures.batch_started.notified()).await.is_err(),
        "a second request must wait for the in-flight PostHog request"
    );
    assert_eq!(captures.batches.lock().unwrap().len(), 1);

    captures.release_first.add_permits(1);
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if captures.batches.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the capped pending batch should flush after the first request completes");
    manual_flush.await.unwrap();

    let batches = captures.batches.lock().unwrap().clone();
    assert_eq!(batches.len(), 2);
    assert_eq!(captures.peak_active.load(Ordering::SeqCst), 1, "PostHog requests must not overlap");
    let first = batches[0]["batch"].as_array().unwrap();
    assert_eq!(first.len(), 20);
    assert_eq!(first.first().unwrap()["properties"]["$exception_list"][0]["value"], "report-0");
    assert_eq!(first.last().unwrap()["properties"]["$exception_list"][0]["value"], "report-19");
    let second = batches[1]["batch"].as_array().unwrap();
    assert_eq!(second.len(), 100);
    assert_eq!(second.first().unwrap()["properties"]["$exception_list"][0]["value"], "report-70");
    assert_eq!(second.last().unwrap()["properties"]["$exception_list"][0]["value"], "report-169");
}

#[tokio::test]
async fn sanitized_otlp_logs_reach_a_custom_collector_only_when_enabled() {
    let captures = JsonCaptures::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let collector = Router::new()
        .route("/batch/", post(capture_json))
        .route("/v1/logs", post(capture_json))
        .with_state(captures.clone());
    tokio::spawn(async move { axum::serve(listener, collector).await.unwrap() });
    let endpoint = format!("http://{address}/");

    let disabled =
        Config::load(raw(&[("SECRET_KEY", "test-key".into()), ("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint.clone())]))
            .unwrap();
    let disabled_observability = Arc::new(observability::Observability::new(&disabled.raw, reqwest::Client::new()));
    disabled_observability.capture(ErrorReport::new("Error", "no export", "pusher.error"));
    disabled_observability.flush().await;
    assert!(captures.0.lock().unwrap().is_empty(), "OTLP export must stay off when observability is disabled");

    let enabled = Config::load(raw(&[
        ("SECRET_KEY", "test-key".into()),
        ("OBSERVABILITY_ENABLED", "true".into()),
        ("OBSERVABILITY_SAMPLE_RATE", "1".into()),
        ("POSTHOG_API_KEY", "phc-do-not-forward".into()),
        ("POSTHOG_URL", endpoint.clone()),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint),
        ("OBSERVABILITY_ENVIRONMENT", "integration-test".into()),
        ("OBSERVABILITY_RELEASE", "workadventure-1.2.3".into()),
    ]))
    .unwrap();
    let enabled_observability = Arc::new(observability::Observability::new(&enabled.raw, reqwest::Client::new()));
    enabled_observability.capture(ErrorReport::new(
        "Error",
        "password=secret-x on workadventure-1.2.3",
        "pusher.error",
    ));
    enabled_observability.flush().await;

    let requests = captures.0.lock().unwrap().clone();
    let otlp = requests.iter().find(|(path, _, _)| path == "/v1/logs").expect("OTLP logs request");
    assert_eq!(requests.iter().filter(|(path, _, _)| path == "/v1/logs").count(), 1);
    assert!(!otlp.1.contains_key("authorization"), "a custom collector must not receive the PostHog key");
    let body = serde_json::to_string(&otlp.2).unwrap();
    assert!(!body.contains("secret-x"), "OTLP diagnostic leaked a sensitive assignment: {body}");
    assert!(!body.contains("phc-do-not-forward"), "OTLP payload leaked the PostHog key: {body}");
    assert!(body.contains("workadventure-1.2.3"), "OTLP should preserve a safe version: {body}");
    assert_eq!(otlp.2["resourceLogs"][0]["scopeLogs"][0]["logRecords"][0]["severityNumber"], 17);
}

#[tokio::test]
async fn posthog_v1_authenticates_by_header_and_omits_api_key_from_the_body() {
    let captures = JsonCaptures::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let sink = Router::new().route("/i/v1/analytics/events", post(capture_json)).with_state(captures.clone());
    tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });

    let config = Config::load(raw(&[
        ("SECRET_KEY", "test-key".into()),
        ("POSTHOG_API_KEY", "phc-v1-project".into()),
        ("POSTHOG_URL", format!("http://{address}/")),
        ("POSTHOG_CAPTURE_MODE", "v1".into()),
    ]))
    .unwrap();
    let observability = Arc::new(observability::Observability::new(&config.raw, reqwest::Client::new()));
    observability.capture(ErrorReport::new("Error", "v1 payload", "pusher.error"));
    observability.flush().await;

    let requests = captures.0.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let (path, headers, body) = &requests[0];
    assert_eq!(path, "/i/v1/analytics/events");
    assert_eq!(headers.get("authorization").unwrap(), "Bearer phc-v1-project");
    assert_eq!(body.as_object().unwrap().len(), 2);
    assert!(body.get("created_at").is_some());
    assert!(body.get("batch").is_some());
    assert!(body.get("api_key").is_none());
}

#[tokio::test]
async fn sentry_redacts_report_kind_and_message_bypasses() {
    let captures = Captures::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let sink = Router::new().route("/api/42/envelope/", post(capture)).with_state(captures.clone());
    tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });

    let config = Config::load(raw(&[
        ("SECRET_KEY", "test-key".into()),
        ("SENTRY_DSN_PUSHER", format!("http://public-key@{address}/42")),
    ]))
    .unwrap();
    let observability = Arc::new(observability::Observability::new(&config.raw, reqwest::Client::new()));
    observability.capture(ErrorReport::new(
        "UpstreamError token=kind-secret",
        concat!(
            r#"{"user":"alice","access_token":"json-secret"}"#,
            " error:token=colon-secret",
            " https://host/p?a=1,query_secret=2",
            " https://u:userinfo_secret;q@host/p",
            "\nSet-Cookie: sid=cookie-private; refresh=refresh-secret; Path=/"
        ),
        "pusher.error",
    ));
    observability.flush().await;

    let received = captures.0.lock().unwrap().clone();
    assert_eq!(received.len(), 1);
    let event = sentry_event(&received[0].1);
    let serialized = serde_json::to_string(&event).unwrap();
    for secret in [
        "kind-secret",
        "json-secret",
        "colon-secret",
        "query_secret",
        "userinfo_secret",
        "cookie-private",
        "refresh-secret",
    ] {
        assert!(!serialized.contains(secret), "Sentry payload leaked {secret}: {serialized}");
    }
    assert!(serialized.contains(r#"\"user\":\"alice\""#), "Sentry payload dropped safe JSON field: {serialized}");
}

#[tokio::test]
async fn map_transactions_sample_routes_without_sending_private_request_data() {
    let captures = Captures::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let sink = Router::new().fallback(capture).with_state(captures.clone());
    tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
    for rate in ["0", "invalid", "1.1", "1"] {
        let config = Config::load(raw(&[
            ("SECRET_KEY", "test".into()),
            ("SENTRY_DSN_PUSHER", format!("http://pusher@{address}/42")),
            ("SENTRY_DSN", format!("http://maps@{address}/73")),
            ("SENTRY_TRACES_SAMPLE_RATE", rate.into()),
            ("SENTRY_RELEASE", "wa-123".into()),
            ("PATH_PREFIX", "/storage".into()),
        ]))
        .unwrap();
        let state = AppState::new(config);
        let telemetry = state.observability.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/storage", listener.local_addr().unwrap());
        let app = wa_server::map_storage::router(state);
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();
        for path in ["ping", "health/live", "private-map.wam?secret=private-query", "upload-endpoint"] {
            client.get(format!("{server}/{path}")).bearer_auth("private-token").send().await.unwrap();
        }
        telemetry.flush().await;
        task.abort();
        let received = std::mem::take(&mut *captures.0.lock().unwrap());
        assert_eq!(received.len(), if rate == "1" { 2 } else { 0 }, "{rate}");
        let mut routes = Vec::new();
        for (path, body) in received {
            assert_eq!(path, "/api/73/envelope/");
            assert!(!body.contains("private-"));
            let event = sentry_item(&body, "transaction");
            assert_eq!(event["type"], "transaction");
            assert_eq!(event["release"], "wa-123");
            assert_eq!(event["tags"]["service"], "map-storage");
            let trace = &event["contexts"]["trace"];
            assert_eq!(trace["op"], "http.server");
            assert_eq!(trace["trace_id"].as_str().unwrap().len(), 32);
            assert_eq!(trace["span_id"].as_str().unwrap().len(), 16);
            assert!(event["timestamp"].as_f64().unwrap() >= event["start_timestamp"].as_f64().unwrap());
            routes.push(event["transaction"].as_str().unwrap().to_owned());
        }
        if rate == "1" {
            routes.sort();
            assert_eq!(routes, ["GET /storage/upload-endpoint", "GET /{*path}"]);
        }
    }
}

#[tokio::test]
async fn map_storage_failures_go_only_to_their_own_sentry_project() {
    let captures = Captures::default();
    let sink_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = sink_listener.local_addr().unwrap();
    let sink = Router::new()
        .route("/api/42/envelope/", post(capture))
        .route("/api/73/envelope/", post(capture))
        .route("/batch/", post(capture))
        .route("/update", post(|| async { StatusCode::SERVICE_UNAVAILABLE }))
        .with_state(captures.clone());
    tokio::spawn(async move { axum::serve(sink_listener, sink).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("wa-sentry-{}", Uuid::new_v4()));
    let config = Config::load(raw(&[
        ("SECRET_KEY", "test".into()),
        ("SENTRY_DSN_PUSHER", format!("http://pusher@{address}/42")),
        ("SENTRY_DSN", format!("http://maps@{address}/73")),
        ("SENTRY_TRACES_SAMPLE_RATE", "0".into()),
        ("SENTRY_ENVIRONMENT", "staging".into()),
        ("SENTRY_RELEASE", "wa-123".into()),
        ("POSTHOG_API_KEY", "phc-test-project".into()),
        ("POSTHOG_URL", format!("http://{address}")),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap().into()),
        ("ENABLE_BEARER_AUTHENTICATION", "true".into()),
        ("AUTHENTICATION_TOKEN", "private-token".into()),
        ("WEB_HOOK_URL", format!("http://{address}/update?key=private-query")),
        ("WEB_HOOK_API_TOKEN", "private-api-key".into()),
    ]))
    .unwrap();
    let state = AppState::new(config);
    let telemetry = state.observability.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, wa_server::map_storage::router(state)).await.unwrap() });
    let client = reqwest::Client::new();
    let put = |path: &str| {
        client
            .put(format!("{server}/{path}"))
            .bearer_auth("private-token")
            .header("content-type", "application/octet-stream")
    };
    let wam = r#"{"version":"2.1.0","mapUrl":"./map.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    let saved = put("private-map.wam").body(wam).send().await.unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
    assert_eq!(std::fs::read_to_string(dir.join("private-map.wam")).unwrap(), wam);
    // A regular file cannot serve as the directory for the next write.
    let failure = put("private-map.wam/asset.png").body("private-body").send().await.unwrap();
    assert_eq!(failure.status(), StatusCode::INTERNAL_SERVER_ERROR);
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            telemetry.flush().await;
            if captures.0.lock().unwrap().len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the webhook and the failed write should both be reported");
    std::fs::remove_dir_all(dir).unwrap();
    let received = captures.0.lock().unwrap();
    assert_eq!(received.len(), 2);
    let mut messages = Vec::new();
    for (path, body) in received.iter() {
        assert_eq!(path, "/api/73/envelope/");
        assert!(!body.contains("private-"));
        let event = sentry_event(body);
        assert_eq!(event["tags"]["service"], "map-storage");
        assert_eq!(event["environment"], "staging");
        assert_eq!(event["release"], "wa-123");
        messages.push(event["message"]["formatted"].as_str().unwrap().to_owned());
    }
    messages.sort();
    assert_eq!(messages, ["HTTP 500 response", "Map update webhook returned HTTP 503"]);
}

#[tokio::test]
async fn admin_lookup_failures_reach_only_the_calling_service_without_private_data() {
    use wa_server::admin_api::{AdminApi, RoomAccess};

    let captures = Captures::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let lookup = get(|uri: Uri| async move {
        let query = uri.query().unwrap();
        if query.contains("unavailable") {
            return (StatusCode::SERVICE_UNAVAILABLE, "private-diagnostic").into_response();
        }
        if query.contains("denied") {
            return Json(
                json!({"status":"error","type":"error","title":"Denied","subtitle":"","details":"","code":"DENIED"}),
            )
            .into_response();
        }
        Json(json!({"invalid":"private-response"})).into_response()
    });
    let sink = Router::new()
        .route("/api/42/envelope/", post(capture))
        .route("/api/73/envelope/", post(capture))
        .route("/api/capabilities", get(|| async { Json(json!({})) }))
        .route("/api/map", lookup.clone())
        .route("/api/room/access", lookup)
        .with_state(captures.clone());
    let task = tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "test".into()),
            ("ADMIN_API_URL".into(), format!("http://{address}")),
            ("ADMIN_API_TOKEN".into(), "private-admin".into()),
            ("SENTRY_DSN_PUSHER".into(), format!("http://pusher@{address}/42")),
            ("SENTRY_DSN".into(), format!("http://back@{address}/73")),
        ]
        .into(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = tokio::time::timeout(Duration::from_secs(3), AdminApi::connect(&state)).await.unwrap();
    let admin = state.admin.as_ref().unwrap();
    for case in ["unavailable", "invalid", "denied"] {
        let room = format!("https://private-domain.test/{case}");
        let page = admin.map_details(&room, Some(("private-user", Some("private-token"))), None).await;
        let backend = wa_server::room_map::details(&state, &room).await;
        let member = admin
            .room_access(RoomAccess {
                play_uri: &room,
                user_identifier: "private-user",
                access_token: Some("private-token"),
                ip_address: "",
                character_texture_ids: &[],
                companion_texture_id: None,
                chat_id: None,
                locale: None,
            })
            .await;
        assert_eq!(page["code"], backend["code"]);
        if case == "denied" {
            assert_eq!(page["code"], "DENIED");
            assert_eq!(member["code"], "DENIED");
        }
    }
    state.observability.flush().await;
    let mut entries = Vec::new();
    for (path, envelope) in captures.0.lock().unwrap().iter() {
        assert!(!envelope.contains("private-"));
        let event = sentry_event(envelope);
        let service = if path == "/api/42/envelope/" { "pusher" } else { "back" };
        assert_eq!(event["tags"]["service"], service);
        let entry = event["tags"]["entryPoint"].as_str().unwrap();
        assert!(entry.starts_with(service));
        let kind = event["exception"]["values"][0]["type"].as_str().unwrap();
        entries.push(format!("{entry}/{kind}"));
    }
    entries.sort();
    assert_eq!(
        entries,
        [
            "back.map/AdminRequestError",
            "back.map/AdminSchemaError",
            "pusher.map/AdminRequestError",
            "pusher.map/AdminSchemaError",
            "pusher.room.access/AdminRequestError",
            "pusher.room.access/AdminSchemaError",
        ]
    );
    task.abort();
}
