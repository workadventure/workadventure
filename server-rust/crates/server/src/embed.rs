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

pub(crate) fn front_origin(front: &str, room: &str) -> String {
    reqwest::Url::parse(front)
        .or_else(|_| reqwest::Url::parse(room)?.join(front))
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_default()
}

fn header_values<'a>(headers: &'a HeaderMap, name: &'static str) -> impl Iterator<Item = &'a str> {
    headers.get_all(name).iter().filter_map(|value| value.to_str().ok()).flat_map(|value| value.split(','))
}

/// Every policy that declares frame-ancestors must allow the front. Otherwise use X-Frame-Options.
fn frameable(headers: &HeaderMap, own_origin: &str, page: &reqwest::Url) -> bool {
    let origin = reqwest::Url::parse(own_origin).ok();
    let same_origin = origin.as_ref().is_some_and(|own| own.origin() == page.origin());
    let mut has_ancestors = false;
    for policy in header_values(headers, "content-security-policy") {
        let policy = policy.to_ascii_lowercase();
        let Some(ancestors) = policy.split(';').find(|d| d.split_whitespace().next() == Some("frame-ancestors")) else {
            continue;
        };
        has_ancestors = true;
        if !ancestors.split_whitespace().skip(1).any(|source| match source {
            "'self'" => same_origin,
            _ => matches_origin(source, origin.as_ref()),
        }) {
            return false;
        }
    }
    has_ancestors
        || header_values(headers, "x-frame-options").all(|value| {
            let option = value.trim();
            !option.eq_ignore_ascii_case("deny") && (!option.eq_ignore_ascii_case("sameorigin") || same_origin)
        })
}

fn matches_origin(source: &str, origin: Option<&reqwest::Url>) -> bool {
    if source == "*" {
        return true;
    }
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
            answer(true, frameable(r.headers(), own_origin, r.url()), None)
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

    fn frameable(headers: &HeaderMap, own: &str) -> bool {
        super::frameable(headers, own, &"https://other.test/page".parse().unwrap())
    }

    #[test]
    fn relative_front_uses_room_origin_and_same_origin_uses_the_final_page() {
        let room = "https://tenant.test:8443/~/office.wam";
        let own = front_origin("/play", room);
        assert_eq!(own, "https://tenant.test:8443");
        assert_eq!(front_origin("", room), own);
        assert_eq!(front_origin("https://front.test/", room), "https://front.test");
        for (name, value) in [("x-frame-options", "SAMEORIGIN"), ("content-security-policy", "frame-ancestors 'self'")]
        {
            let mut headers = HeaderMap::new();
            headers.insert(name, HeaderValue::from_static(value));
            assert!(super::frameable(&headers, &own, &"https://tenant.test:8443/page".parse().unwrap()));
            assert!(!super::frameable(&headers, &own, &"https://tenant.test:8444/page".parse().unwrap()));
        }
    }

    #[test]
    fn every_framing_policy_must_allow_the_front() {
        let mut headers = HeaderMap::new();
        let name = "content-security-policy";
        headers.insert(name, HeaderValue::from_static("frame-ancestors *"));
        headers.append(name, HeaderValue::from_static("frame-ancestors https://other.test"));
        assert!(!frameable(&headers, "https://play.test"));
        headers.insert(name, HeaderValue::from_static("frame-ancestors *, frame-ancestors https://other.test"));
        assert!(!frameable(&headers, "https://play.test"));
        headers.insert(name, HeaderValue::from_static("default-src 'none', frame-ancestors *"));
        assert!(frameable(&headers, "https://play.test"));
    }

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
