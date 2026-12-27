//! The loopback server gets a short-lived, single-use code. The token only crosses the POST response.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{AppState, config::Config};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Payload {
    pub token: String,
    pub target_url: String,
}

const TTL: u64 = 300;
const LIMIT: usize = 10_000;

pub(super) struct Codes {
    redis: Option<redis::aio::ConnectionManager>,
    memory: parking_lot::Mutex<VecDeque<(Instant, String, Payload)>>,
}

impl Codes {
    pub fn new(config: &Config) -> Self {
        Self { redis: crate::redis_store::connect(config, None), memory: Default::default() }
    }

    pub async fn issue(&self, payload: Payload) -> redis::RedisResult<String> {
        let code = uuid::Uuid::new_v4().to_string();
        if let Some(mut conn) = self.redis.clone() {
            redis::cmd("SET")
                .arg(format!("desktop-auth:{code}"))
                .arg(serde_json::to_string(&payload).expect("string fields"))
                .arg("EX")
                .arg(TTL)
                .query_async::<()>(&mut conn)
                .await?;
        } else {
            let mut entries = self.memory.lock();
            let now = Instant::now();
            while entries.len() >= LIMIT || entries.front().is_some_and(|(expiry, _, _)| *expiry <= now) {
                entries.pop_front();
            }
            entries.push_back((now + Duration::from_secs(TTL), code.clone(), payload));
        }
        Ok(code)
    }

    async fn take(&self, code: &str) -> redis::RedisResult<Option<Payload>> {
        if let Some(mut conn) = self.redis.clone() {
            let raw: Option<String> =
                redis::cmd("GETDEL").arg(format!("desktop-auth:{code}")).query_async(&mut conn).await?;
            return Ok(raw.and_then(|s| serde_json::from_str(&s).ok()));
        }
        let mut entries = self.memory.lock();
        let entry = entries.iter().position(|(_, key, _)| key == code).and_then(|index| entries.remove(index));
        Ok(entry.and_then(|(expiry, _, payload)| (expiry > Instant::now()).then_some(payload)))
    }
}

pub(super) async fn exchange(State(state): State<AppState>, body: Result<Json<Value>, JsonRejection>) -> Response {
    let no_store = [(header::CACHE_CONTROL, "no-store")];
    let code = body.as_ref().ok().and_then(|Json(value)| value["code"].as_str()).filter(|s| !s.is_empty());
    let Some(code) = code else {
        return (
            StatusCode::BAD_REQUEST,
            no_store,
            Json(json!({"formErrors":[],"fieldErrors":{"code":["Expected non-empty string"]}})),
        )
            .into_response();
    };
    if let Some(oidc) = state.oidc.as_ref() {
        match oidc.desktop_codes.take(code).await {
            Ok(Some(payload)) => return (no_store, Json(payload)).into_response(),
            Err(_) => return (StatusCode::SERVICE_UNAVAILABLE, no_store).into_response(),
            Ok(None) => {}
        }
    }
    (StatusCode::GONE, no_store, Json(json!({"error":"desktop_auth_code_expired_or_consumed"}))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn exchange_returns_the_target_once_and_never_caches() {
        let state = super::super::tests::oidc_state(&[]);
        let codes = &state.oidc.as_ref().unwrap().desktop_codes;
        let code = codes
            .issue(Payload { token: "token".into(), target_url: "https://play.example.com/room".into() })
            .await
            .unwrap();
        let request = || exchange(State(state.clone()), Ok(Json(json!({"code":code}))));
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
            exchange(State(state.clone()), Ok(Json(json!({"code":""})))).await.status(),
            StatusCode::BAD_REQUEST
        );
    }
}
