use axum::Json;
use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Router, serve};
use serde_json::{Value, json};
use wa_server::admin_api::AdminApi;
use wa_server::config::{Config, Env};
use wa_server::{AppState, router};

fn config(pairs: &[(&str, &str)]) -> Config {
    let values = pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect();
    Config::load(Env::new(values)).unwrap()
}

async fn start(state: AppState) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { serve(listener, router(state)).await.unwrap() });
    (format!("http://{address}"), task)
}

async fn admin_map() -> Json<Value> {
    Json(json!({
        "group": "remote-world",
        "mapUrl": "https://maps.test/room.json",
        "metadata": {"enableTutorial": false, "fromAdmin": true}
    }))
}

#[tokio::test]
async fn map_errors_distinguish_unavailable_admin_from_invalid_localized_answers() {
    let admin = Router::new().route(
        "/api/map",
        get(|headers: HeaderMap| async move {
            match headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()) {
                Some("pt-BR") => (StatusCode::OK, "not-json"),
                Some("en") => (StatusCode::OK, "{}"),
                Some("fr") => (StatusCode::SERVICE_UNAVAILABLE, "{}"),
                _ => (StatusCode::BAD_REQUEST, "unexpected locale"),
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let admin_task = tokio::spawn(async move { serve(listener, admin).await.unwrap() });
    let mut state = AppState::new(config(&[("SECRET_KEY", "test")]));
    state.admin = Some(AdminApi::with(&base, "test", json!({}), reqwest::Client::new()));
    let (server, task) = start(state).await;
    let client = reqwest::Client::new();
    for locale in [None, Some("pt-BR"), Some("fr")] {
        let mut request = client.get(format!("{server}/map?playUri=https://play.test/room"));
        if let Some(language) = locale {
            request = request.header(header::ACCEPT_LANGUAGE, language);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = response.json().await.unwrap();
        let (code, title, details) = if locale == Some("fr") {
            ("ROOM_ACCESS_ERROR", "Connection error", "Request failed with status code 503")
        } else {
            (
                "MAP_VALIDATION",
                "Invalid server response",
                "The server answered with an invalid response. The administrator has been notified.",
            )
        };
        assert_eq!(
            body,
            json!({"status":"error","type":"error","code":code,"title":title,"subtitle":"Something wrong happened while fetching map details!","details":details})
        );
    }
    task.abort();
    admin_task.abort();
}

async fn admin_challenge(
    headers: HeaderMap,
    Query(params): Query<std::collections::HashMap<String, String>>,
) -> Response {
    if headers.contains_key(header::AUTHORIZATION) || params.len() != 1 {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match params.get("host").map(String::as_str) {
        Some("tenant.test") => "hostname-challenge".into_response(),
        Some("notworkadventu.re") => Json("quoted-challenge").into_response(),
        Some("[::1]") => "ipv6-challenge".into_response(),
        Some("numeric.test") => "123456".into_response(),
        Some("number.test") => Json(123456).into_response(),
        Some("object.test") => Json(json!({"error":"unknown hostname"})).into_response(),
        Some("array.test") => Json(json!(["invalid"])).into_response(),
        Some("null.test") => Json(Value::Null).into_response(),
        Some("boolean.test") => Json(true).into_response(),
        Some("unavailable.test") => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test]
async fn map_route_applies_path_overrides_locally_but_keeps_admin_metadata_authoritative() {
    let local_config = config(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_TUTORIAL", "true"),
        (
            "LOCAL_ADMIN_ROOM_METADATA",
            r#"{"/_/global/maps.test/room.json":{"enableTutorial":false,"custom":{"nested":1}}}"#,
        ),
    ]);
    let (local_url, local_task) = start(AppState::new(local_config)).await;
    let play_uri = "https://play.test/_/global/maps.test/room.json?tracking=1#section";
    let local_response: Value = reqwest::Client::new()
        .get(format!("{local_url}/map"))
        .query(&[("playUri", play_uri)])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(local_response["metadata"], json!({"enableTutorial": false, "custom": {"nested": 1}}));
    local_task.abort();

    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_address = admin_listener.local_addr().unwrap();
    let admin = Router::new().route("/api/map", get(admin_map));
    let admin_task = tokio::spawn(async move { serve(admin_listener, admin).await.unwrap() });

    let admin_config = config(&[
        ("SECRET_KEY", "test"),
        ("LOCAL_ADMIN_ROOM_METADATA", r#"{"/_/global/maps.test/room.json":{"enableTutorial":true,"fromLocal":true}}"#),
    ]);
    let mut state = AppState::new(admin_config);
    state.admin =
        Some(AdminApi::with(&format!("http://{admin_address}"), "test-admin-token", json!({}), reqwest::Client::new()));
    let (admin_play_url, admin_play_task) = start(state).await;
    let remote_response: Value = reqwest::Client::new()
        .get(format!("{admin_play_url}/map"))
        .query(&[("playUri", play_uri)])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(remote_response["metadata"], json!({"enableTutorial": false, "fromAdmin": true}));
    assert!(remote_response["metadata"].get("fromLocal").is_none());

    admin_play_task.abort();
    admin_task.abort();
}

#[tokio::test]
async fn local_metadata_matches_storage_paths_without_decoding_twice() {
    let config = config(&[
        ("SECRET_KEY", "test"),
        (
            "LOCAL_ADMIN_ROOM_METADATA",
            r#"{
                "/~/Café Hall.wam":{"enableTutorial":false},
                "/~/Caf%C3%A9%2520Hall.wam":{"literal":true},
                "/base/~/a%2Bb.wam":{"plus":true}
            }"#,
        ),
    ]);
    let (server, task) = start(AppState::new(config)).await;
    let http = reqwest::Client::new();
    for (play, metadata) in [
        ("/~/Café Hall.wam", json!({"enableTutorial": false})),
        ("https://play.test/~/Caf%c3%a9%20Hall.wam?x=1#door", json!({"enableTutorial": false})),
        ("/~/Café%2520Hall.wam", json!({"enableTutorial":true,"literal":true})),
        ("/base/~/a+b.wam", json!({"enableTutorial":true,"plus":true})),
        ("/~/a+b.wam", json!({"enableTutorial":true})),
        ("/~/Café%2FHall.wam", json!({"enableTutorial":true})),
    ] {
        let response: Value = http
            .get(format!("{server}/map"))
            .query(&[("playUri", play)])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(response["metadata"], metadata, "{play}");
    }
    task.abort();
}

#[tokio::test]
async fn map_route_applies_local_metadata_override_for_relative_play_uri() {
    let local_config = config(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_TUTORIAL", "true"),
        (
            "LOCAL_ADMIN_ROOM_METADATA",
            r#"{"/_/global/example.test/map.json":{"enableTutorial":false,"fromRelative":true},"/~/world/room":{"enableTutorial":false,"wamRoom":true}}"#,
        ),
    ]);
    let (local_url, local_task) = start(AppState::new(local_config)).await;
    let client = reqwest::Client::new();

    let global_response: Value = client
        .get(format!("{local_url}/map"))
        .query(&[("playUri", "/_/global/example.test/map.json")])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(global_response["metadata"], json!({"enableTutorial": false, "fromRelative": true}));

    let wam_response: Value = client
        .get(format!("{local_url}/map"))
        .query(&[("playUri", "/~/world/room?token=1#frag")])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wam_response["metadata"], json!({"enableTutorial": false, "wamRoom": true}));

    local_task.abort();
}

#[tokio::test]
async fn custom_hostname_challenge_proxies_admin_result_and_returns_526_on_failure() {
    let (local_url, local_task) = start(AppState::new(config(&[("SECRET_KEY", "test")]))).await;
    let failed = reqwest::get(format!("{local_url}/.well-known/cf-custom-hostname-challenge/token")).await.unwrap();
    assert_eq!(failed.status().as_u16(), 526);
    assert_eq!(failed.text().await.unwrap(), "Fail on challenging hostname");
    local_task.abort();

    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_address = admin_listener.local_addr().unwrap();
    let admin = Router::new().route("/white-label/cf-challenge", get(admin_challenge));
    let admin_task = tokio::spawn(async move { serve(admin_listener, admin).await.unwrap() });
    let mut state = AppState::new(config(&[("SECRET_KEY", "test")]));
    state.admin =
        Some(AdminApi::with(&format!("http://{admin_address}"), "test-admin-token", json!({}), reqwest::Client::new()));
    let (server_url, server_task) = start(state).await;
    let client = reqwest::Client::new();
    let challenge = |host: &str| {
        client
            .get(format!("{server_url}/.well-known/cf-custom-hostname-challenge/token"))
            .header(header::HOST, host)
            .header("x-forwarded-host", "proxy.test")
            .send()
    };
    for (host, expected) in [
        ("tenant.test:8443", "hostname-challenge"),
        ("notworkadventu.re", "quoted-challenge"),
        ("[::1]:8080", "ipv6-challenge"),
        ("numeric.test", "123456"),
    ] {
        let response = challenge(host).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{host}");
        assert_eq!(response.text().await.unwrap(), expected, "{host}");
    }
    for host in ["workadventu.re", "play.workadventu.re:443", "PLAY.WorkAdventu.re."] {
        assert_eq!(challenge(host).await.unwrap().status(), StatusCode::NOT_FOUND, "{host}");
    }
    for host in ["number.test", "object.test", "array.test", "null.test", "boolean.test", "unavailable.test"] {
        let response = challenge(host).await.unwrap();
        assert_eq!(response.status().as_u16(), 526, "{host}");
        assert_eq!(response.text().await.unwrap(), "Fail on challenging hostname", "{host}");
    }
    let root = client
        .get(format!("{server_url}/.well-known/cf-custom-hostname-challenge/"))
        .header(header::HOST, "tenant.test")
        .send()
        .await
        .unwrap();
    assert_eq!(root.text().await.unwrap(), "hostname-challenge");
    server_task.abort();
    admin_task.abort();
}

#[tokio::test]
async fn local_room_redirects_keep_entry_parameters_and_replace_only_the_map_extension() {
    let (server, task) =
        start(AppState::new(config(&[("SECRET_KEY", "test"), ("START_ROOM_URL", "_/global/maps.test/My Room.json")])))
            .await;
    let http = reqwest::Client::new();
    for (play, target) in [
        (
            "https://PLAY.test:443/?lang=pt&entry=a%2Fb#door",
            "https://play.test/_/global/maps.test/My%20Room.json?lang=pt&entry=a%2Fb#door",
        ),
        ("/?lang=pt#door", "/_/global/maps.test/My%20Room.json?lang=pt#door"),
        ("/?next=https://maps.test/room#door", "/_/global/maps.test/My%20Room.json?next=https://maps.test/room#door"),
        (
            "https://play.test/~/v.tmj/Office%20A.tmj?next=b.tmj#floor",
            "https://play.test/~/v.tmj/Office%20A.wam?next=b.tmj#floor",
        ),
        ("//prefix/~/Office.tmj", "/prefix/~/Office.wam"),
        ("/~/v.tmj/Office.tmj?next=b.tmj#floor", "/~/v.tmj/Office.wam?next=b.tmj#floor"),
    ] {
        let response: Value = http
            .get(format!("{server}/map"))
            .query(&[("playUri", play)])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(response, json!({"redirectUrl":target}), "{play}");
    }
    task.abort();
}

#[tokio::test]
async fn local_room_details_require_a_map_and_use_the_browser_origin_for_profiles() {
    let (server, task) = start(AppState::new(config(&[("SECRET_KEY", "test"), ("ENABLE_MAP_EDITOR", "true")]))).await;
    let http = reqwest::Client::new();
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    for (play, world) in
        [("https://PLAY.test:443/~/", "https://play.test"), ("http://[::1]:8080/~/", "http://[::1]:8080")]
    {
        let profile: Value = http
            .get(format!("{server}/me"))
            .query(&[("playUri", play), ("token", token.as_str())])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(profile["world"], world);
        assert_eq!(profile["canEdit"], false);
    }
    let prefixed: Value = http
        .get(format!("{server}/map"))
        .query(&[("playUri", "https://play.test/prefix/_/global/maps.test/world.tmj")])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prefixed["mapUrl"], "https://maps.test/world.tmj");
    for path in ["/~/", "/_/global/", "/_//maps.test/room.json"] {
        let response: Value = http
            .get(format!("{server}/map"))
            .query(&[("playUri", format!("https://play.test{path}"))])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(response["code"], "UNSUPPORTED_URL_FORMAT", "{path}");
    }
    task.abort();
}
