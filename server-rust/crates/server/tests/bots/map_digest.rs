//! Exercise Digest over HTTP using the challenge issued by the in-process map server.
use md5::{Digest, Md5};
use reqwest::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use reqwest::{Client, StatusCode};

use crate::harness::{WAIT, start_with};

fn client() -> Client {
    Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(WAIT).build().unwrap()
}

async fn challenge(http: &Client, url: &str) -> String {
    let response = http.get(url).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let digest = response
        .headers()
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .find_map(|h| h.split_once("Digest ").map(|(_, value)| value))
        .expect("a Digest challenge");
    let param = |name: &str| {
        digest
            .split(',')
            .filter_map(|s| s.trim().split_once('='))
            .find_map(|(key, value)| key.eq_ignore_ascii_case(name).then(|| value.trim_matches('"')))
    };
    assert_eq!(param("realm"), Some("Users"));
    assert_eq!(param("qop"), Some("auth"));
    assert_eq!(param("algorithm").unwrap_or("MD5"), "MD5");
    param("nonce").filter(|s| !s.is_empty()).unwrap().to_owned()
}

fn authorization(nonce: &str, count: u32, method: &str, uri: &str) -> String {
    let hex = |text: &str| Md5::digest(text.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let credentials = hex("alice:Users:fixture");
    let request = hex(&format!("{method}:{uri}"));
    let response = hex(&format!("{credentials}:{nonce}:{count:08x}:test-client:auth:{request}"));
    format!(
        r#"Digest username="alice", realm="Users", nonce="{nonce}", uri="{uri}", algorithm=MD5, qop=auth, nc={count:08x}, cnonce="test-client", response="{response}""#
    )
}

#[tokio::test]
async fn digest_accepts_advancing_nonce_counts_and_rejects_reuse() {
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_DIGEST_AUTHENTICATION", "true"),
        ("AUTHENTICATION_USER", "alice"),
        ("AUTHENTICATION_PASSWORD", "fixture"),
    ])
    .await;
    let http = client();
    let url = format!("{maps}/");
    let nonce = challenge(&http, &url).await;
    for (count, expected) in [(1, 302), (1, 401), (2, 302), (1, 401)] {
        let auth = authorization(&nonce, count, "GET", "/");
        let result = http.get(&url).header(AUTHORIZATION, auth).send().await.unwrap();
        assert_eq!(result.status(), expected, "nonce count {count}");
    }
    assert_eq!(http.get(&url).basic_auth("alice", Some("fixture")).send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn digest_binds_the_method_and_the_full_request_target_before_writing() {
    let root = std::env::temp_dir().join(format!("wa-digest-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("assets")).unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_DIGEST_AUTHENTICATION", "true"),
        ("AUTHENTICATION_USER", "alice"),
        ("AUTHENTICATION_PASSWORD", "fixture"),
        ("STORAGE_DIRECTORY", root.to_str().unwrap()),
    ])
    .await;
    let http = client();
    let download = "/download?directory=assets";
    let nonce = challenge(&http, &format!("{maps}{download}")).await;
    let put = "/assets/example.txt";
    let send = |auth| {
        http.put(format!("{maps}{put}"))
            .header(AUTHORIZATION, auth)
            .header("content-type", "application/octet-stream")
            .body("example")
            .send()
    };
    assert_eq!(send(authorization(&nonce, 1, "GET", put)).await.unwrap().status(), 401);
    assert_eq!(send(authorization(&nonce, 2, "PUT", "/assets/other.txt")).await.unwrap().status(), 401);
    assert!(!root.join("assets/example.txt").exists());
    assert!(send(authorization(&nonce, 3, "PUT", put)).await.unwrap().status().is_success());
    assert_eq!(std::fs::read_to_string(root.join("assets/example.txt")).unwrap(), "example");
    let get = |auth| http.get(format!("{maps}{download}")).header(AUTHORIZATION, auth).send();
    assert_eq!(get(authorization(&nonce, 4, "GET", "/download?directory=other")).await.unwrap().status(), 401);
    let response = get(authorization(&nonce, 5, "GET", download)).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "application/zip");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn legacy_digest_strategy_coexists_with_basic_and_bearer_flags() {
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("AUTHENTICATION_STRATEGY", "Digest"),
        ("ENABLE_BASIC_AUTHENTICATION", "true"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_USER", "alice"),
        ("AUTHENTICATION_PASSWORD", "fixture"),
        ("AUTHENTICATION_TOKEN", "test-token"),
    ])
    .await;
    let http = client();
    let url = format!("{maps}/");
    let nonce = challenge(&http, &url).await;
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "alice:fixture");
    for invalid in ["BearerX test-token", "bearer TEST-TOKEN", "Bearer ", &format!("BasicX {encoded}")] {
        let response = http.get(&url).header(AUTHORIZATION, invalid).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    for request in [
        http.get(&url).header(AUTHORIZATION, format!("bAsIc {encoded}")),
        http.get(&url).header(AUTHORIZATION, "BEARER test-token"),
        http.get(&url).header(AUTHORIZATION, authorization(&nonce, 1, "GET", "/")),
        http.get(&url).basic_auth("alice", Some("fixture")),
        http.get(&url).bearer_auth("test-token"),
    ] {
        assert_eq!(request.send().await.unwrap().status(), StatusCode::FOUND);
    }
}
