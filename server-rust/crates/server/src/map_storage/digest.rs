//! HTTP Digest for map-storage's passport-http clients. Challenges belong to one server.
mod params;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use axum::http::HeaderValue;
use md5::{Digest, Md5};

const TTL: Duration = Duration::from_secs(300);
const CAPACITY: usize = 4096;

#[derive(Default)]
pub(super) struct Challenges(parking_lot::Mutex<VecDeque<Challenge>>);

struct Challenge {
    nonce: String,
    issued: Instant,
    count: u32,
}

impl Challenges {
    pub(super) fn issue(&self) -> HeaderValue {
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let header = format!(r#"Digest realm="Users", nonce="{nonce}", algorithm=MD5, qop="auth""#);
        let mut entries = self.0.lock();
        while entries.len() >= CAPACITY || entries.front().is_some_and(|c| c.issued.elapsed() >= TTL) {
            entries.pop_front();
        }
        entries.push_back(Challenge { nonce, issued: Instant::now(), count: 0 });
        HeaderValue::from_str(&header).expect("UUIDs are valid in HTTP headers")
    }

    pub(super) fn verify(&self, header: &str, method: &str, target: &str, user: &str, password: &str) -> bool {
        let Some((nonce, count)) = response(header, method, target, user, password) else { return false };
        // Concurrent requests cannot both consume the same count.
        let mut entries = self.0.lock();
        let Some(entry) = entries.iter_mut().find(|c| c.nonce == nonce) else { return false };
        if entry.issued.elapsed() >= TTL || count <= entry.count {
            return false;
        }
        entry.count = count;
        true
    }
}

fn md5(value: String) -> String {
    Md5::digest(value.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn response(header: &str, method: &str, target: &str, user: &str, password: &str) -> Option<(String, u32)> {
    let mut params = params::parse(header)?;
    if params.get("username")? != user || params.get("realm")? != "Users" || params.get("uri")? != target {
        return None;
    }
    let nonce = params.remove("nonce")?;
    let cnonce = params.get("cnonce").filter(|v| !v.is_empty());
    let credentials = md5(format!("{user}:Users:{password}"));
    let ha1 = match params.get("algorithm").map(String::as_str).unwrap_or("MD5") {
        a if a.eq_ignore_ascii_case("MD5") => credentials,
        a if a.eq_ignore_ascii_case("MD5-sess") => md5(format!("{credentials}:{nonce}:{}", cnonce?)),
        _ => return None,
    };
    let ha2 = md5(format!("{method}:{target}"));
    let (expected, count) = match params.get("qop").map(String::as_str) {
        Some("auth") => {
            let nc = params.get("nc")?;
            if nc.len() != 8 || !nc.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let count = u32::from_str_radix(nc, 16).ok()?;
            (md5(format!("{ha1}:{nonce}:{nc}:{}:auth:{ha2}", cnonce?)), count)
        }
        // Legacy passport-http clients without a nonce count get one use.
        None if !params.contains_key("nc") => (md5(format!("{ha1}:{nonce}:{ha2}")), u32::MAX),
        _ => return None,
    };
    let actual = params.get("response")?.to_ascii_lowercase();
    aws_lc_rs::constant_time::verify_slices_are_equal(expected.as_bytes(), actual.as_bytes()).ok()?;
    Some((nonce, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_challenges_allow_one_use_and_expired_challenges_allow_none() {
        let challenges = Challenges::default();
        let issue = || {
            let _ = challenges.issue();
            let nonce = challenges.0.lock().back().unwrap().nonce.clone();
            let credentials = md5("user:Users:test".into());
            let request = md5("GET:/download".into());
            let digest = md5(format!("{credentials}:{nonce}:{request}"));
            format!(r#"Digest username="user", realm="Users", nonce="{nonce}", uri="/download", response="{digest}""#)
        };
        let verify = |header: &str| challenges.verify(header, "GET", "/download", "user", "test");
        let first = issue();
        assert!(verify(&first));
        assert!(!verify(&first));
        let expired = issue();
        challenges.0.lock().back_mut().unwrap().issued -= TTL;
        assert!(!verify(&expired));
    }
}
