//! Delegated map access. Only an explicit freshness lifetime may delay revocation.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, StatusCode, header};
use sha2::{Digest, Sha256};

const CAPACITY: usize = 1024;
const MAX_SECONDS: u64 = 300;

type Grant = Arc<tokio::sync::Mutex<Option<Instant>>>;

#[derive(Default)]
pub(super) struct Grants(parking_lot::Mutex<HashMap<[u8; 32], Grant>>);

impl Grants {
    fn entry(&self, domain: &str, token: &str) -> Option<Grant> {
        // Neither HTTP header can contain a NUL. Keep the bearer itself out of the cache.
        let key = Sha256::new().chain_update(domain).chain_update([0]).chain_update(token).finalize().into();
        let mut grants = self.0.lock();
        if let Some(grant) = grants.get(&key) {
            return Some(grant.clone());
        }
        if grants.len() >= CAPACITY {
            let now = Instant::now();
            grants.retain(|_, grant| {
                Arc::strong_count(grant) > 1 || grant.try_lock().is_ok_and(|g| g.is_some_and(|end| end > now))
            });
            if grants.len() >= CAPACITY {
                return None;
            }
        }
        Some(grants.entry(key).or_default().clone())
    }
}

pub(super) async fn authorized(state: &crate::AppState, validator: &reqwest::Url, domain: &str, token: &str) -> bool {
    let entry = state.storage.grants.as_ref().and_then(|cache| cache.entry(domain, token));
    // Coalesce quick checks, but never queue behind a slow or non-cacheable validator.
    let mut grant = match &entry {
        Some(entry) => tokio::time::timeout(Duration::from_millis(100), entry.lock()).await.ok(),
        None => None,
    };
    let start = Instant::now();
    if grant.as_deref().is_some_and(|expires| expires.is_some_and(|end| end > start)) {
        return true;
    }
    let request = state
        .http
        .get(validator.clone())
        .query(&[("domain", domain)])
        .header("X-API-Key", token)
        .timeout(Duration::from_secs(10));
    let Ok(response) = crate::admin_api::send_for_headers(request).await else {
        return false;
    };
    if matches!(response.status(), StatusCode::OK | StatusCode::NON_AUTHORITATIVE_INFORMATION)
        && let Some(slot) = grant.as_deref_mut()
        && let Some(ttl) = lifetime(response.headers())
    {
        *slot = Some(start + ttl);
    }
    response.status().is_success()
}

fn lifetime(headers: &HeaderMap) -> Option<Duration> {
    if headers.contains_key(header::VARY) || headers.contains_key(header::SET_COOKIE) {
        return None;
    }
    let mut max_age = None;
    for field in headers.get_all(header::CACHE_CONTROL) {
        for directive in field.to_str().ok()?.split(',') {
            let directive = directive.trim();
            if let Some((name, value)) = directive.split_once('=')
                && name.trim().eq_ignore_ascii_case("max-age")
                && max_age.is_none()
            {
                max_age = Some(value.trim().parse::<u64>().ok()?);
            } else if !directive.eq_ignore_ascii_case("public") && !directive.eq_ignore_ascii_case("must-revalidate") {
                return None;
            }
        }
    }
    let mut ages = headers.get_all(header::AGE).iter();
    let age = match ages.next() {
        Some(value) => value.to_str().ok()?.parse::<u64>().ok()?,
        None => 0,
    };
    let remaining = max_age?.checked_sub(age)?;
    (ages.next().is_none() && remaining > 0).then(|| Duration::from_secs(remaining.min(MAX_SECONDS)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_capacity_preserves_active_checks_and_reclaims_expired_grants() {
        let cache = Grants::default();
        let checks: Vec<_> = (0..CAPACITY).map(|i| cache.entry("a.test", &i.to_string()).unwrap()).collect();
        assert!(cache.entry("another.test", "new").is_none());
        assert!(Arc::ptr_eq(&checks[0], &cache.entry("a.test", "0").unwrap()));
        *checks[0].try_lock().unwrap() = Some(Instant::now());
        *checks[1].try_lock().unwrap() = Some(Instant::now() + Duration::from_secs(60));
        drop(checks);
        assert!(cache.entry("another.test", "new").is_some());
        assert_eq!(cache.0.lock().len(), 2);
    }

    #[test]
    fn only_unexpired_explicit_grants_are_reusable() {
        for (policy, expected) in [
            ("public, Max-Age=60", Some(50)),
            ("max-age=3600", Some(300)),
            ("max-age=10", None),
            ("private, max-age=60", None),
            ("no-cache, max-age=60", None),
            ("max-age=60, max-age=10", None),
            ("public", None),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::CACHE_CONTROL, policy.parse().unwrap());
            headers.insert(header::AGE, "10".parse().unwrap());
            assert_eq!(lifetime(&headers), expected.map(Duration::from_secs));
            headers.append(header::CACHE_CONTROL, "no-store".parse().unwrap());
            assert_eq!(lifetime(&headers), None);
        }
    }
}
