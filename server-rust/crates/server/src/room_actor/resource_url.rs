//! map-storage's ResourceUrlModule: an area property with a `resourceUrl` (the chat room of an area) tells that
//! URL when it is added (POST, its answer replaces the property: that is how the room's id lands in the WAM),
//! changed (PATCH) or removed (DELETE). Only origins of WHITELISTED_RESOURCE_URLS and PUSHER_URL are called,
//! with MAP_STORAGE_API_TOKEN, 15 s each; a failed replacement leaves the previous resource in place.
//!
//! The `/roomArea` of this very server is not called over HTTP: it is the same process.

use std::time::Duration;

use crate::map_storage::RevisionClaim;
use axum::http::{Method, StatusCode};
use serde_json::Value;

use crate::AppState;

#[derive(Clone)]
pub(crate) struct ResourceUrl {
    app: AppState,
    timeout: Duration,
}

fn origin(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url).ok()?;
    Some(u.origin().ascii_serialization())
}

impl ResourceUrl {
    pub(crate) fn new(app: AppState) -> Self {
        Self { app, timeout: Duration::from_secs(15) }
    }

    fn own(&self, url: &str) -> bool {
        let pusher = self.app.config.raw.get("PUSHER_URL").and_then(|p| origin(p));
        origin(url).is_some_and(|o| Some(o) == pusher)
            && reqwest::Url::parse(url).is_ok_and(|u| u.path().trim_end_matches('/') == "/roomArea")
    }

    fn allowed(&self, url: &str) -> bool {
        let Some(o) = origin(url) else { return false };
        let raw = self.app.config.raw.get("WHITELISTED_RESOURCE_URLS").cloned().unwrap_or_default();
        let pusher = self.app.config.raw.get("PUSHER_URL").and_then(|p| origin(p));
        raw.split(',').filter_map(|u| origin(u.trim())).chain(pusher).any(|a| a == o)
    }

    /// An empty success acknowledges the submitted property. A failed request has no answer.
    async fn call(&self, method: Method, property: &Value) -> Option<(StatusCode, Value)> {
        let url = property["resourceUrl"].as_str()?;
        if self.own(url) {
            let change = crate::matrix::room_area_change(&self.app, &method, property);
            return match tokio::time::timeout(self.timeout, change).await {
                Ok((status, answer, _)) => answer.map(|body| (status, body)),
                Err(_) => {
                    tracing::warn!(%method, "Local Matrix room hook timed out");
                    None
                }
            };
        }
        if !self.allowed(url) {
            tracing::error!(%url, "Unauthorized Resource URL");
            return None;
        }
        let token = self.app.config.raw.get("MAP_STORAGE_API_TOKEN").cloned().unwrap_or_default();
        let sent = self
            .app
            .http
            .request(method.clone(), url)
            .header(reqwest::header::AUTHORIZATION, token)
            .json(property)
            .timeout(self.timeout)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status);
        match sent {
            Ok(r) if r.status().is_success() => {
                let status = r.status();
                let bytes = r.bytes().await.ok()?;
                let body = if bytes.is_empty() { property.clone() } else { serde_json::from_slice(&bytes).ok()? };
                Some((status, body))
            }
            Ok(_) => None,
            Err(e) => {
                tracing::error!(%url, %method, error = %e, "Failed to execute a request on resourceUrl");
                None
            }
        }
    }

    /// A new property: its server data cleared, and the property the URL answers, if it is a valid one.
    pub(crate) async fn added(&self, mut property: Value, claim: Option<&mut RevisionClaim>) -> Value {
        if let Some(o) = property.as_object_mut() {
            o.remove("serverData");
        }
        self.answered(Method::POST, &property, claim).await.unwrap_or(property)
    }

    pub(super) async fn replace(
        &self,
        old: &Value,
        mut property: Value,
        claim: Option<&mut RevisionClaim>,
    ) -> Result<Value, String> {
        if let Some(fields) = property.as_object_mut() {
            fields.remove("serverData");
        }
        let answer = self
            .answered(Method::POST, &property, claim)
            .await
            .filter(|p| p["type"] == property["type"] && p["resourceUrl"] == property["resourceUrl"])
            .ok_or("Could not create the replacement area resource")?;
        if property["type"] == "matrixRoomPropertyData" && has_matrix_room(old) && !has_matrix_room(&answer) {
            return Err("Could not create the replacement Matrix room".into());
        }
        Ok(answer)
    }

    pub(crate) async fn changed(&self, property: Value) -> Value {
        self.answered(Method::PATCH, &property, None).await.unwrap_or(property)
    }

    pub(crate) async fn removed(&self, property: &Value) {
        self.call(Method::DELETE, property).await;
    }

    async fn answered(&self, method: Method, property: &Value, claim: Option<&mut RevisionClaim>) -> Option<Value> {
        match self.call(method, property).await {
            Some((status, mut answer))
                if answer["id"] == property["id"]
                    && wa_core::wam_properties::check(&answer, false, "answer").is_ok() =>
            {
                wa_core::wam_properties::apply_property_defaults(&mut answer);
                // A successful lookup or an echoed request does not establish ownership.
                if status == StatusCode::CREATED
                    && answer["type"] == property["type"]
                    && answer["resourceUrl"] == property["resourceUrl"]
                    && let Some(claim) = claim
                {
                    claim.record_created_resource(&self.app, &answer);
                }
                Some(answer)
            }
            _ => None,
        }
    }
}

fn has_matrix_room(property: &Value) -> bool {
    property["serverData"]["matrixRoomId"].as_str().is_some_and(|id| !id.is_empty())
}

/// A property ID identifies a resource only at its own endpoint. A different
/// endpoint needs a POST without data from the former service.
pub(crate) fn diff(old: &[Value], new: &[Value]) -> (Vec<usize>, Vec<usize>, Vec<Value>) {
    let has_url = |p: &Value| p["resourceUrl"].as_str().is_some_and(|u| !u.is_empty());
    let same_resource =
        |a: &Value, b: &Value| a["id"].is_string() && a["id"] == b["id"] && a["resourceUrl"] == b["resourceUrl"];
    let (mut added, mut changed) = (Vec::new(), Vec::new());
    for (i, p) in new.iter().enumerate() {
        match old.iter().find(|o| same_resource(o, p)) {
            None if has_url(p) => added.push(i),
            Some(o) if has_url(p) && o != p => {
                // Older maps can omit defaults already filled in on the incoming edit.
                let mut stored = o.clone();
                wa_core::wam_properties::apply_property_defaults(&mut stored);
                if !wa_core::json::equal(&stored, p) {
                    changed.push(i);
                }
            }
            _ => {}
        }
    }
    let removed = old.iter().filter(|o| has_url(o) && !new.iter().any(|p| same_resource(o, p))).cloned().collect();
    (added, changed, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_stalled_local_room_hook_expires_without_reusing_the_original_chat() {
        use crate::config::{Config, Env};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let synapse = axum::Router::new().fallback(move || {
            let attempt = count.fetch_add(1, Ordering::Relaxed);
            async move {
                if attempt == 0 {
                    return (axum::http::StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"retry_after_ms": 60000})));
                }
                (axum::http::StatusCode::OK, axum::Json(json!({"room_id": "!new:d"})))
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let uri = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, synapse).await.unwrap() });
        let vars = [
            ("SECRET_KEY", "test"),
            ("PUSHER_URL", "http://play.test"),
            ("MATRIX_API_URI", uri.as_str()),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_ADMIN_ACCESS_TOKEN", "fixture"),
            ("MATRIX_DOMAIN", "d"),
        ];
        let config =
            Config::load(Env::new(vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect())).unwrap();
        let mut hooks = ResourceUrl::new(AppState::new(config));
        hooks.timeout = Duration::from_secs(1);
        let property = json!({"id":"chat","type":"matrixRoomPropertyData","displayName":"Copy",
            "shouldOpenAutomatically":true,"resourceUrl":"http://play.test/roomArea",
            "serverData":{"matrixRoomId":"!original:d"}});
        let copy = tokio::time::timeout(Duration::from_secs(5), hooks.added(property.clone(), None)).await.unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert!(copy.get("serverData").is_none());
        let next = hooks.added(property, None).await;
        assert_eq!(next["serverData"]["matrixRoomId"], "!new:d");
    }

    #[test]
    fn resource_changes_compare_numbers_by_value() {
        let old = [json!({"id":"h","type":"highlight","resourceUrl":"https://example.test/h","duration":250.0})];
        let mut incoming = old.clone();
        incoming[0]["duration"] = json!(250);
        wa_core::wam_properties::apply_property_defaults(&mut incoming[0]);
        assert_eq!(diff(&old, &incoming), (vec![], vec![], vec![]));

        incoming[0]["duration"] = json!(251);
        assert_eq!(diff(&old, &incoming), (vec![], vec![0], vec![]));
    }

    #[test]
    fn only_properties_with_a_resource_url_are_told() {
        let room = |id: &str, name: &str| json!({"id": id, "type": "matrixRoomPropertyData", "resourceUrl": "http://p/roomArea", "displayName": name});
        let plain = json!({"id": "s", "type": "silent"});
        let old = vec![room("a", "A"), room("b", "B"), plain.clone()];
        let new = vec![room("a", "A2"), plain, room("c", "C")];
        let (added, changed, removed) = diff(&old, &new);
        assert_eq!((added, changed), (vec![2], vec![0]));
        assert_eq!(removed, vec![room("b", "B")]);
    }
}

#[cfg(test)]
mod answer {
    #[test]
    fn the_answer_of_room_area_is_a_valid_area_property() {
        let p = serde_json::json!({"id": "p1", "type": "matrixRoomPropertyData", "shouldOpenAutomatically": false,
            "displayName": "Lobby", "resourceUrl": "http://p/roomArea", "serverData": {"matrixRoomId": "!r:d"}});
        assert_eq!(wa_core::wam_properties::check(&p, false, "answer"), Ok(()));
    }
}
