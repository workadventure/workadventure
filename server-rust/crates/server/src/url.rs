fn parse_checked_url(url: &str) -> Option<reqwest::Url> {
    if url.bytes().any(|b| b.is_ascii_control()) {
        return None;
    }
    let (_, rest) = url.split_once("://")?;
    let raw_authority = rest.split(['/', '?', '#']).next()?;
    if raw_authority.is_empty()
        || raw_authority.contains('\\')
        || raw_authority.as_bytes().windows(3).any(|w| w.eq_ignore_ascii_case(b"%5c"))
    {
        return None;
    }
    let parsed = reqwest::Url::parse(url).ok()?;
    parsed.host_str()?;
    Some(parsed)
}

/// The host name of an absolute URL, without user info or port.
pub fn host_of(url: &str) -> Option<String> {
    parse_checked_url(url).and_then(|parsed| parsed.host_str().map(str::to_owned))
}

/// The host name of an absolute `http` or `https` URL, without user info or port.
pub fn http_host_of(url: &str) -> Option<String> {
    parse_checked_url(url)
        .filter(|parsed| matches!(parsed.scheme(), "http" | "https"))
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_host_from_ipv4_ipv6_userinfo_port_and_paths() {
        assert_eq!(host_of("http://127.0.0.1:8080/path?q=1#frag").as_deref(), Some("127.0.0.1"));
        assert_eq!(host_of("http://[::1]:8080/path?q=1#frag").as_deref(), Some("[::1]"));
        assert_eq!(host_of("https://[::1]/").as_deref(), Some("[::1]"));
        assert_eq!(host_of("http://user:pass@example.com:3000/a/b?x=1#y").as_deref(), Some("example.com"));
        assert_eq!(host_of("https://example.com?query=1").as_deref(), Some("example.com"));
        assert_eq!(host_of("https://example.com#frag").as_deref(), Some("example.com"));
        assert_eq!(host_of("not a url"), None);
        assert_eq!(host_of("://missing-scheme"), None);
        assert_eq!(host_of("http:///empty-host"), None);
    }

    #[test]
    fn rejects_backslash_and_encoded_backslash_authority_bypasses() {
        for bypass in [
            r"http://evil.com\@localhost/a.js",
            "http://evil.com%5C@localhost/a.js",
            "http://evil.com%5c@localhost/a.js",
            r"https://evil.com\@play.example.com/steal",
        ] {
            let host = host_of(bypass);
            assert_ne!(host.as_deref(), Some("localhost"), "unexpected localhost for {bypass}");
            assert_ne!(host.as_deref(), Some("play.example.com"), "unexpected play.example.com for {bypass}");
            assert_eq!(host, None, "expected None for {bypass}");
            assert_eq!(http_host_of(bypass), None, "expected None for {bypass}");
        }
        assert_eq!(http_host_of("javascript://play.example.com/x"), None);
        assert_eq!(http_host_of("ftp://localhost/a.js"), None);
        assert_eq!(http_host_of("HTTPS://Play.Example.Com/room").as_deref(), Some("play.example.com"));
    }
}
