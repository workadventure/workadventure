//! The loopback server gets a short-lived, single-use code. The token only crosses the POST response.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use axum::{
    Json,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::Value;
use serde_json::json;

use crate::{AppState, config::Config, request_body::Posted};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Payload {
    pub token: String,
    pub target_url: String,
}

const LIMIT: usize = 10_000;
pub(super) const LOGIN_SECONDS: u64 = 600;

#[derive(Serialize, Deserialize)]
pub(super) struct Login {
    pub play_uri: String,
    pub callback: String,
}

pub(crate) struct Codes {
    handoffs: Tickets<Payload>,
    pub(super) logins: Tickets<Login>,
}

impl Codes {
    pub fn new(config: &Config) -> Self {
        let redis = crate::redis_store::connect(config, None);
        Self {
            handoffs: Tickets::new(redis.clone(), "desktop-auth:", 300),
            // The Rust login keeps the verifier and nonce in a sealed browser cookie.
            logins: Tickets::new(redis, "desktop-oidc-rust:", LOGIN_SECONDS),
        }
    }

    pub(super) async fn issue(&self, payload: Payload) -> redis::RedisResult<String> {
        let code = uuid::Uuid::new_v4().to_string();
        self.handoffs.put(&code, payload).await?;
        Ok(code)
    }
}

pub(super) struct Tickets<T> {
    prefix: &'static str,
    seconds: u64,
    redis: Option<redis::aio::ConnectionManager>,
    memory: parking_lot::Mutex<VecDeque<(Instant, String, T)>>,
}

impl<T: Serialize + serde::de::DeserializeOwned> Tickets<T> {
    fn new(redis: Option<redis::aio::ConnectionManager>, prefix: &'static str, seconds: u64) -> Self {
        Self { prefix, seconds, redis, memory: Default::default() }
    }

    pub(super) async fn put(&self, code: &str, payload: T) -> redis::RedisResult<()> {
        if let Some(mut conn) = self.redis.clone() {
            redis::cmd("SET")
                .arg(format!("{}{code}", self.prefix))
                .arg(serde_json::to_string(&payload).expect("string fields"))
                .arg("EX")
                .arg(self.seconds)
                .query_async::<()>(&mut conn)
                .await?;
        } else {
            let mut entries = self.memory.lock();
            let now = Instant::now();
            while entries.len() >= LIMIT || entries.front().is_some_and(|(expiry, _, _)| *expiry <= now) {
                entries.pop_front();
            }
            entries.push_back((now + Duration::from_secs(self.seconds), code.to_owned(), payload));
        }
        Ok(())
    }

    pub(super) async fn take(&self, code: &str) -> redis::RedisResult<Option<T>> {
        if let Some(mut conn) = self.redis.clone() {
            let raw: Option<String> =
                redis::cmd("GETDEL").arg(format!("{}{code}", self.prefix)).query_async(&mut conn).await?;
            return Ok(raw.and_then(|s| serde_json::from_str(&s).ok()));
        }
        let mut entries = self.memory.lock();
        let entry = entries.iter().position(|(_, key, _)| key == code).and_then(|index| entries.remove(index));
        Ok(entry.and_then(|(expiry, _, payload)| (expiry > Instant::now()).then_some(payload)))
    }
}

pub(super) async fn exchange(State(state): State<AppState>, body: Result<Posted, Response>) -> Response {
    let no_store = [(header::CACHE_CONTROL, "no-store")];
    let Posted(body) = match body {
        Ok(body) => body,
        Err(response) => return (no_store, response).into_response(),
    };
    let code = body["code"].as_str().filter(|s| !s.is_empty());
    let Some(code) = code else {
        return (
            StatusCode::BAD_REQUEST,
            no_store,
            Json(json!({"formErrors":[],"fieldErrors":{"code":["Expected non-empty string"]}})),
        )
            .into_response();
    };
    // The callback and exchange may reach different pushers during a rolling deployment.
    match state.desktop_codes.handoffs.take(code).await {
        Ok(Some(payload)) => (no_store, Json(payload)).into_response(),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, no_store).into_response(),
        Ok(None) => {
            (StatusCode::GONE, no_store, Json(json!({"error":"desktop_auth_code_expired_or_consumed"}))).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
    async fn desktop_handoff_uses_the_pusher_wire_format_and_only_one_server_can_redeem_it() {
        use crate::config::Env;
        use redis::AsyncCommands;
        let port = std::env::var("WA_TEST_REDIS_PORT").unwrap().parse::<u16>().unwrap().to_string();
        let issuer = super::super::tests::oidc_state(&[("REDIS_HOST", "127.0.0.1"), ("REDIS_PORT", &port)]);
        let other = AppState::new(
            Config::load(Env::new(
                [
                    ("SECRET_KEY".into(), "test-secret".into()),
                    ("REDIS_HOST".into(), "127.0.0.1".into()),
                    ("REDIS_PORT".into(), port),
                ]
                .into(),
            ))
            .unwrap(),
        );
        assert!(other.oidc.is_none());
        let mut conn = crate::redis_store::connect(&other.config, None).unwrap();
        let target = "https://play.example.com/room?x=1&y=2";
        let state = uuid::Uuid::new_v4().to_string();
        let login = Login { play_uri: target.into(), callback: "http://127.0.0.1:43210/auth/callback".into() };
        issuer.desktop_codes.logins.put(&state, login).await.unwrap();
        let login_key = format!("desktop-oidc-rust:{state}");
        assert!((1..=600).contains(&conn.ttl::<_, i64>(&login_key).await.unwrap()));
        assert_eq!(other.desktop_codes.logins.take(&state).await.unwrap().unwrap().play_uri, target);
        assert!(issuer.desktop_codes.logins.take(&state).await.unwrap().is_none());

        let code =
            issuer.desktop_codes.issue(Payload { token: "test".into(), target_url: target.into() }).await.unwrap();
        let key = format!("desktop-auth:{code}");
        let raw: String = conn.get(&key).await.unwrap();
        assert_eq!(serde_json::from_str::<Value>(&raw).unwrap(), json!({"token":"test","targetUrl":target}));
        assert!((1..=300).contains(&conn.ttl::<_, i64>(&key).await.unwrap()));

        let redeem = |state: AppState| exchange(State(state), Ok(Posted(json!({"code":code}))));
        let (a, b) = tokio::join!(redeem(issuer), redeem(other.clone()));
        let mut statuses = [a.status(), b.status()];
        statuses.sort();
        assert_eq!(statuses, [StatusCode::OK, StatusCode::GONE]);
        assert!(!conn.exists::<_, bool>(&key).await.unwrap());

        // The pusher writes JSON.stringify({token, targetUrl}) to the same key.
        conn.set_ex::<_, _, ()>(&key, r#"{"token":"pusher","targetUrl":"https://play.example.com/room"}"#, 300)
            .await
            .unwrap();
        let response = redeem(other).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let bytes = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"token":"pusher","targetUrl":"https://play.example.com/room"})
        );
    }

    #[tokio::test]
    async fn form_exchange_accepts_a_single_code_and_never_caches_parser_errors() {
        let state = super::super::tests::oidc_state(&[]);
        let code = state
            .desktop_codes
            .issue(Payload { token: "token".into(), target_url: "https://play.example.com/room".into() })
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/desktop-auth/exchange", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });
        let client = reqwest::Client::new();
        let form = "application/x-www-form-urlencoded";
        for (kind, body, status) in [
            ("application/json", "{".to_owned(), 400),
            (form, format!("code={code}&code=other"), 400),
            (form, format!("code={code}"), 200),
            (form, format!("code={code}"), 410),
        ] {
            let response = client.post(&url).header(header::CONTENT_TYPE, kind).body(body).send().await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }
    }

    #[tokio::test]
    async fn exchange_returns_the_target_once_and_never_caches() {
        let state = super::super::tests::oidc_state(&[]);
        let codes = &state.desktop_codes;
        let code = codes
            .issue(Payload { token: "token".into(), target_url: "https://play.example.com/room".into() })
            .await
            .unwrap();
        let request = || exchange(State(state.clone()), Ok(Posted(json!({"code":code}))));
        let response = request().await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let bytes = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"token":"token","targetUrl":"https://play.example.com/room"})
        );
        assert_eq!(request().await.status(), StatusCode::GONE);
        assert_eq!(
            exchange(State(state.clone()), Ok(Posted(json!({"code":""})))).await.status(),
            StatusCode::BAD_REQUEST
        );
    }
}
