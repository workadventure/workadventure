//! `embeddableWebsiteQuery` (SocketManager.handleEmbeddableWebsiteQuery): can the front show a site in an iframe?
//! Domains of EMBEDDED_DOMAINS_WHITELIST can; others are asked (HEAD, GET when HEAD is not allowed, 5 s) and
//! judged on their CSP `frame-ancestors` and `X-Frame-Options` (EmbeddableHeaders.isFrameable).
//!
//! Unlike the pusher, the server never asks an address of a private network (loopback, RFC 1918, ULA, link-local,
//! CGNAT, multicast...): not at connection time (the resolver drops them, so a name rebound between check and
//! connect is still refused) and not after a redirection. A site on a private network is answered embeddable
//! without being asked: the user's browser, not this server, is the one that loads it.

use std::net::SocketAddr;
use std::sync::LazyLock;
use std::time::Duration;

use reqwest::header::HeaderMap;
use wa_proto::messages as pb;

fn whitelisted(url: &reqwest::Url, whitelist: &str) -> bool {
    let Some(host) = url.host_str() else { return false };
    whitelist
        .split(',')
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .any(|d| host == d || host.ends_with(&format!(".{d}")))
}

/// isFrameable: `frame-ancestors` decides when present, else `X-Frame-Options`.
fn frameable(headers: &HeaderMap, own_origin: &str) -> bool {
    let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let csp = get("content-security-policy");
    if let Some(ancestors) = csp
        .split(';')
        .map(|d| d.trim().to_ascii_lowercase())
        .find(|d| d.split_whitespace().next() == Some("frame-ancestors"))
    {
        let origin = reqwest::Url::parse(own_origin).ok();
        return ancestors.split_whitespace().skip(1).any(|source| matches_origin(source, origin.as_ref()));
    }
    let xfo = get("x-frame-options").to_ascii_lowercase();
    xfo != "deny" && xfo != "sameorigin"
}

fn matches_origin(source: &str, origin: Option<&reqwest::Url>) -> bool {
    if source == "*" {
        return true;
    }
    // Relative FRONT_URL deployments do not expose the browser origin here.
    let Some(origin) = origin else { return source == "https:" };
    let matches_scheme = |scheme: &str| scheme == origin.scheme() || (scheme == "http" && origin.scheme() == "https");
    if let Some(scheme) = source.strip_suffix(':') {
        return matches_scheme(scheme);
    }
    let authority = match source.split_once("://") {
        Some((scheme, authority)) if matches_scheme(scheme) => authority,
        Some(_) => return false,
        None => source,
    };
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let host = match authority.rsplit_once(':') {
        Some((host, "*")) => host,
        Some((host, port)) if port.parse::<u16>().is_ok_and(|p| Some(p) == origin.port_or_known_default()) => host,
        None if origin.port().is_none() => authority,
        _ => return false,
    };
    let Some(own) = origin.host_str() else { return false };
    host == "*" || host == own || (host.starts_with("*.") && own.ends_with(&host[1..]))
}

/// Resolves names to their public addresses only.
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found.filter(|a| crate::room_map::is_public_unicast(a.ip())).collect();
            if public.is_empty() {
                return Err(format!("{} has no public address", name.as_str()).into());
            }
            Ok(Box::new(public.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// An address literal of a private network (the resolver does not see those).
fn private_literal(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else { return true };
    match host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>() {
        Ok(ip) => !crate::room_map::is_public_unicast(ip),
        Err(_) => host == "localhost" || host.ends_with(".localhost"),
    }
}

pub(crate) static PUBLIC_HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .dns_resolver(std::sync::Arc::new(PublicOnly))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else if private_literal(attempt.url()) {
                // Not followed: the redirection itself is the answer.
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .build()
        .expect("HTTP client")
});

pub async fn check(url: String, whitelist: &str, own_origin: &str) -> pb::EmbeddableWebsiteAnswer {
    let answer = |state: bool, embeddable: bool, message: Option<&str>| pb::EmbeddableWebsiteAnswer {
        url: url.clone(),
        state,
        embeddable,
        message: message.map(str::to_owned),
    };
    let Some(parsed) =
        reqwest::Url::parse(&url).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
    else {
        return answer(false, false, Some("URL is not reachable"));
    };
    if whitelisted(&parsed, whitelist) {
        return answer(true, true, None);
    }
    if crate::room_map::is_local(&url).await {
        return answer(true, true, None);
    }
    let http = &*PUBLIC_HTTP;
    let timeout = Duration::from_secs(5);
    let mut response = http.head(parsed.clone()).timeout(timeout).send().await;
    if response.as_ref().is_ok_and(|r| r.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED) {
        response = http.get(parsed).timeout(timeout).send().await;
    }
    match response {
        Ok(r) if r.status().is_success() || r.status().is_redirection() => {
            answer(true, frameable(r.headers(), own_origin), None)
        }
        // LinkedIn answers 999 to robots: reachable, not embeddable.
        Ok(r) if r.status().as_u16() == 999 => answer(true, false, None),
        _ => answer(false, false, Some("URL is not reachable")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn frame_ancestors_checks_the_front_scheme_and_port() {
        for (source, origin, allowed) in [
            ("https://play.test:8443", "https://play.test:8443", true),
            ("https://play.test:8444", "https://play.test:8443", false),
            ("https://play.test", "https://play.test:8443", false),
            ("https://play.test:443", "https://play.test", true),
            ("https://*.test:8443", "https://play.test:8443", true),
            ("https://play.test:*", "https://play.test:8443", true),
            ("https://play.test", "http://play.test", false),
            ("http://play.test", "https://play.test", true),
            ("https:", "http://play.test", false),
            ("play.test:8443", "https://play.test:8443", true),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("content-security-policy", format!("frame-ancestors {source}").parse().unwrap());
            assert_eq!(frameable(&headers, origin), allowed, "{source} against {origin}");
        }
    }

    #[test]
    fn whitelist_and_frame_headers() {
        let whitelisted = |url: &str, list: &str| super::whitelisted(&reqwest::Url::parse(url).unwrap(), list);
        assert!(whitelisted("https://docs.google.com/x", "google.com, klaxoon.com"));
        assert!(whitelisted("https://app.klaxoon.com/join", "google.com,klaxoon.com"));
        assert!(!whitelisted("https://evilgoogle.com/", "google.com"));
        assert!(whitelisted("https://bücher.example/", "xn--bcher-kva.example"));
        assert!(whitelisted("https://docs.bücher.example:8080/", "xn--bcher-kva.example"));
        assert!(!whitelisted("https://bücher.example.invalid/", "xn--bcher-kva.example"));
        assert!(whitelisted("https://[2001:db8::1]/", "[2001:db8::1]"));
        let mut h = HeaderMap::new();
        assert!(frameable(&h, "http://play.test"));
        h.insert("x-frame-options", HeaderValue::from_static("SAMEORIGIN"));
        assert!(!frameable(&h, "http://play.test"));
        h.insert("content-security-policy", HeaderValue::from_static("default-src 'self'; frame-ancestors *.test"));
        assert!(frameable(&h, "http://play.test"));
    }
}

#[cfg(test)]
mod ssrf {
    use super::*;

    #[tokio::test]
    async fn private_networks_are_never_asked() {
        for url in [
            "http://127.0.0.1:1/",
            "http://[::1]/",
            "http://169.254.169.254/latest/meta-data",
            "http://10.0.0.1/",
            "http://localhost/",
        ] {
            assert!(private_literal(&reqwest::Url::parse(url).unwrap()), "{url}");
            // Answered without a request (nothing listens on 127.0.0.1:1).
            let a = check(url.into(), "", "http://play.test").await;
            assert!(a.state && a.embeddable, "{url}");
        }
        assert!(!private_literal(&reqwest::Url::parse("https://93.184.216.34/").unwrap()));
        // The resolver refuses a name that only has private addresses.
        let r = reqwest::dns::Resolve::resolve(&PublicOnly, "localhost".parse().unwrap()).await;
        assert!(r.is_err());
    }
}
