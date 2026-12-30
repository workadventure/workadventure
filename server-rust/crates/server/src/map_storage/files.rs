//! Single files: serving (proxyFiles), PUT, PATCH of a WAM, DELETE, move, copy, the map list, the advertised
//! upload URL and the editor's private files.

use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};

pub(super) use super::mutate::{copy_file, move_file};
pub(super) use super::read::{maps, private_file, private_file_method, upload_endpoint};
use super::{mutate, read, unauthorized};
use crate::AppState;

/// WAMVersionHash (sha256 of libs/map-editor/src/types.ts): only map-storage compares it, to rebuild its cache.
pub(super) const WAM_VERSION_HASH: &str = "47df966dbd0340e41f4c0de7a41e81c4ed42aea4335850a85fa5038051a92cb1";

/// PathMapper decodes each segment separately. A literal percent in a file name
/// makes the entire segment literal, while other segments still decode normally.
pub(super) fn decode(raw: &str) -> Option<String> {
    let mut path = String::with_capacity(raw.len());
    for (i, segment) in raw.split('/').enumerate() {
        if i > 0 {
            path.push('/');
        }
        let mut escapes = segment.split('%').skip(1);
        let valid =
            escapes.all(|suffix| suffix.as_bytes().get(..2).is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)));
        let decoded = if valid { percent_encoding::percent_decode_str(segment).decode_utf8().ok() } else { None };
        let value = decoded.as_deref().unwrap_or(segment);
        if value == ".." || value.contains(['/', '\\', '\0']) {
            return None;
        }
        path.push_str(value);
    }
    Some(path)
}

/// Collapse empty and current-directory segments after decoding.
fn normalize_path(path: &str) -> String {
    let mut parts = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        parts.push(segment);
    }
    if parts.is_empty() { "/".to_owned() } else { format!("/{}", parts.join("/")) }
}

pub(super) fn is_private_path(path: &str) -> bool {
    path.trim_start_matches('/').split('/').next().is_some_and(|part| part.eq_ignore_ascii_case("private"))
}

/// Static GETs translate raw '+' before decoding. An escaped %2B stays a literal plus.
pub(super) fn served_path(raw: &str) -> std::borrow::Cow<'_, str> {
    if !raw.ends_with(".wam") && raw.contains('+') { raw.replace('+', " ").into() } else { raw.into() }
}

/// The paths that downloads may serve for a link. Sounds read a raw '+' as a space, private files as a plus.
pub(super) fn linked_paths(link: &str) -> Vec<String> {
    let Some(url) = crate::custom_entities::link_url(link) else { return Vec::new() };
    let mut paths: Vec<_> = [url.path(), &served_path(url.path())]
        .into_iter()
        .filter_map(|raw| decode(raw).map(|path| normalize_path(&path)))
        .collect();
    paths.dedup();
    paths
}

/// Everything that is not a named route: serving for reads (and for a POST, as Express falls through to the
/// static files), writes by method.
pub(super) async fn any(State(state): State<AppState>, request: Request) -> Response {
    let raw = request.uri().path().to_owned();
    let method = request.method().clone();
    let path = if matches!(method, Method::GET | Method::HEAD | Method::POST) {
        served_path(&raw)
    } else {
        raw.as_str().into()
    };
    let Some(decoded) = decode(&path) else {
        return (StatusCode::BAD_REQUEST, "Invalid path").into_response();
    };
    let decoded = normalize_path(&decoded);
    if method == Method::POST && (decoded == "/private/files" || decoded.starts_with("/private/files/")) {
        return private_file_method(State(state), request).await;
    }
    if matches!(method, Method::GET | Method::HEAD | Method::POST) && is_private_path(&decoded) {
        return (StatusCode::NOT_FOUND, [(axum::http::header::CACHE_CONTROL, "no-store")]).into_response();
    }
    if method == Method::PATCH && !raw.ends_with(".wam") {
        return (
            StatusCode::NOT_FOUND,
            [(axum::http::header::CACHE_CONTROL, "no-store")],
            format!("Cannot PATCH {decoded}"),
        )
            .into_response();
    }
    // Axum strips a nested prefix from child routes but sends its trailing slash to the outer fallback.
    let root = matches!(method, Method::GET | Method::HEAD)
        && (raw == "/" || raw.strip_suffix('/') == Some(state.config.map_storage_prefix.as_str()));
    if (root || matches!(method, Method::PUT | Method::PATCH | Method::DELETE))
        && let Some(refused) = unauthorized(&state, &request).await
    {
        return refused;
    }
    if root {
        let location = format!("{}/ui/", state.config.map_storage_prefix);
        return (StatusCode::FOUND, [(axum::http::header::LOCATION, location)]).into_response();
    }
    if matches!(method, Method::PUT | Method::DELETE | Method::PATCH) && decoded.contains("..") {
        return (StatusCode::BAD_REQUEST, "Invalid path").into_response();
    }
    let rest = !matches!(method, Method::GET | Method::HEAD | Method::POST);
    let dir = match super::domain_dir(&state, request.headers(), rest) {
        Some(dir) => dir,
        None => return super::invalid_domain(),
    };
    // Canonical keys also identify the generation and the rooms to reload after a write.
    let scoped = |path: &str| format!("{dir}{}", path.trim_start_matches('/'));
    match method {
        Method::PUT => mutate::put(state, scoped(&decoded), request).await,
        Method::PATCH => mutate::patch(state, scoped(&decoded), request).await,
        Method::DELETE => {
            // An S3 object and a directory can have the same name.
            let mut target = scoped(&decoded);
            if raw.ends_with('/') && !target.is_empty() && !target.ends_with('/') {
                target.push('/');
            }
            mutate::delete(state, target, request.headers()).await
        }
        // `GET *.wam` has its own route, which keeps `+` (proxyFiles turns it into a space).
        Method::GET | Method::HEAD | Method::POST => {
            let response = read::serve(&state, &scoped(&decoded), &raw, &method, request.headers()).await;
            if response.status() == StatusCode::NOT_FOUND
                && matches!(method, Method::GET | Method::HEAD)
                && let Some(ui) =
                    read::ui(std::path::Path::new("dist-ui"), &decoded, &state.config.map_storage_prefix).await
            {
                return ui;
            }
            response
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Env};
    use axum::body::Body;
    use axum::http::header;

    #[test]
    fn decode_storage_keys_one_segment_at_a_time() {
        assert_eq!(decode("/My%20maps/100%done%20now/%FF.wam").as_deref(), Some("/My maps/100%done%20now/%FF.wam"));
        assert_eq!(decode("/a%2Bb+%25.wam").as_deref(), Some("/a+b+%.wam"));
        for invalid in ["/a%2Fb", "/a%5Cb", "/%2E%2E/file"] {
            assert!(decode(invalid).is_none());
        }
    }

    #[test]
    fn map_index_version_matches_the_shared_wam_descriptor() {
        use sha2::{Digest, Sha256};
        let descriptor = include_bytes!("../../../../../libs/map-editor/src/types.ts");
        let expected: String = Sha256::digest(descriptor).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(WAM_VERSION_HASH, expected);
    }

    fn test_state(extra: &[(&str, &str)]) -> AppState {
        let mut vars: std::collections::HashMap<String, String> = [
            ("SECRET_KEY", "test"),
            ("ENABLE_BEARER_AUTHENTICATION", "true"),
            ("AUTHENTICATION_TOKEN", "expected-token"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        for (k, v) in extra {
            vars.insert((*k).to_owned(), (*v).to_owned());
        }
        AppState::new(Config::load(Env::new(vars)).unwrap())
    }

    #[tokio::test]
    async fn legacy_authentication_selector_only_enables_the_configured_scheme() {
        for (strategy, allowed, denied) in
            [("Basic", "Basic dTpw", "Bearer expected-token"), ("Bearer", "Bearer expected-token", "Basic dTpw")]
        {
            let state = test_state(&[
                ("ENABLE_BEARER_AUTHENTICATION", "false"),
                ("AUTHENTICATION_STRATEGY", strategy),
                ("AUTHENTICATION_USER", "u"),
                ("AUTHENTICATION_PASSWORD", "p"),
            ]);
            for (auth, status) in [(allowed, StatusCode::FOUND), (denied, StatusCode::UNAUTHORIZED)] {
                let request =
                    Request::builder().uri("/").header(header::AUTHORIZATION, auth).body(Body::empty()).unwrap();
                assert_eq!(any(State(state.clone()), request).await.status(), status);
            }
        }
    }

    #[tokio::test]
    async fn conditional_disk_assets_keep_validators_and_skip_ranges_for_unchanged_get_and_head() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        tokio::fs::create_dir(&dir).await.unwrap();
        tokio::fs::write(dir.join("tile.png"), b"first").await.unwrap();
        let state = test_state(&[
            ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
            ("PATH_PREFIX", "/storage"),
            ("CACHE_CONTROL", "no-cache"),
        ]);
        let router = crate::map_storage::router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/storage/tile.png", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let http = reqwest::Client::new();
        let hashed_url = url.replace("tile.png", "tile-deadbeef.png");
        tokio::fs::write(dir.join("tile-deadbeef.png"), b"first").await.unwrap();
        for request in [http.get(&hashed_url), http.head(&hashed_url)] {
            let error = request.header(header::RANGE, "bytes=5-").send().await.unwrap();
            assert_eq!(error.status(), StatusCode::RANGE_NOT_SATISFIABLE);
            assert_eq!(error.headers()[header::CONTENT_RANGE], "bytes */5");
            assert_eq!(error.headers()[header::CACHE_CONTROL], "no-store");
        }
        let suffix = http.get(&hashed_url).header(header::RANGE, "bytes=-99").send().await.unwrap();
        assert_eq!(suffix.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(suffix.headers()[header::CACHE_CONTROL], "public, max-age=31536000, immutable");
        assert_eq!(suffix.bytes().await.unwrap(), "first");
        let original = http.get(&url).send().await.unwrap();
        assert_eq!(original.status(), StatusCode::OK);
        let etag = original.headers()[header::ETAG].to_str().unwrap();
        let modified = original.headers()[header::LAST_MODIFIED].to_str().unwrap();
        let partial = http.head(&url).header(header::RANGE, "bytes=1-3").send().await.unwrap();
        assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(partial.headers()[header::CONTENT_LENGTH], "3");
        assert_eq!(partial.headers()[header::CONTENT_RANGE], "bytes 1-3/5");
        assert!(partial.bytes().await.unwrap().is_empty());
        for method in [Method::GET, Method::HEAD] {
            for (name, value) in [
                (header::IF_MATCH, etag),
                (header::IF_MATCH, r#""old""#),
                (header::IF_UNMODIFIED_SINCE, "Wed, 21 Oct 2015 07:28:00 GMT"),
            ] {
                let failed = http
                    .request(method.clone(), &url)
                    .header(name, value)
                    .header(header::RANGE, "bytes=99-")
                    .header(header::IF_NONE_MATCH, "*")
                    .send()
                    .await
                    .unwrap();
                assert_eq!(failed.status(), 412);
                assert_eq!(failed.headers()[header::CACHE_CONTROL], "no-store");
                assert!(failed.bytes().await.unwrap().is_empty());
            }
        }
        let current = http
            .get(&url)
            .header(header::IF_MATCH, "*")
            .header(header::IF_UNMODIFIED_SINCE, "Wed, 21 Oct 2015 07:28:00 GMT")
            .header(header::RANGE, "bytes=1-2")
            .send()
            .await
            .unwrap();
        assert_eq!(current.status(), 206);
        assert_eq!(current.bytes().await.unwrap(), "ir");
        let strong = etag.strip_prefix("W/").unwrap();
        for request in [
            http.get(&url).header(header::IF_NONE_MATCH, etag).header(header::RANGE, "bytes=1-3"),
            http.head(&url).header(header::IF_NONE_MATCH, format!(r#"W/"other", {strong}"#)),
            http.get(&url).header(header::IF_NONE_MATCH, "*"),
            http.get(&url).header(header::IF_MODIFIED_SINCE, modified),
            http.head(&url).header(header::IF_MODIFIED_SINCE, "Fri, 01 Jan 2100 00:00:00 GMT"),
        ] {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
            assert_eq!(response.headers()[header::ETAG], etag);
            assert_eq!(response.headers()[header::LAST_MODIFIED], modified);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
            assert!(!response.headers().contains_key(header::CONTENT_RANGE));
            assert!(response.bytes().await.unwrap().is_empty());
        }

        for request in [
            http.get(&url).header(header::IF_NONE_MATCH, r#""stale""#).header(header::IF_MODIFIED_SINCE, modified),
            http.get(&url).header(header::IF_NONE_MATCH, r#""old,*,tag""#),
            http.get(&url).header(header::IF_MODIFIED_SINCE, "Thu, 01 Jan 1970 00:00:00 GMT"),
            http.get(&url).header(header::IF_MODIFIED_SINCE, "not a date"),
            http.post(&url).header(header::IF_NONE_MATCH, etag),
        ] {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.bytes().await.unwrap(), "first");
        }
        tokio::fs::write(dir.join("tile.png"), b"second").await.unwrap();
        let replaced = http.get(&url).header(header::IF_NONE_MATCH, etag).send().await.unwrap();
        assert_eq!(replaced.status(), StatusCode::OK);
        assert_ne!(replaced.headers()[header::ETAG], etag);
        assert_eq!(replaced.bytes().await.unwrap(), "second");
        server.abort();
        tokio::fs::remove_dir_all(dir).await.unwrap();
    }

    #[tokio::test]
    async fn wam_urls_strip_only_the_complete_storage_mount() {
        let state = test_state(&[("PATH_PREFIX", "/maps///"), ("USE_DOMAIN_NAME_IN_PATH", "true")]);
        for (path, key) in [
            ("/maps/My%20maps/floor.wam", "tenant.test/My maps/floor.wam"),
            ("/maps-old/floor.wam", "tenant.test/maps-old/floor.wam"),
            ("/maps/A+B%2B.wam", "tenant.test/A+B+.wam"),
            ("/maps/A+B%2B.json", "tenant.test/A B+.json"),
        ] {
            let url = format!("https://tenant.test{path}");
            assert_eq!(crate::map_storage::wam_key_of_url(&state.config, &url).as_deref(), Some(key));
        }
    }

    #[tokio::test]
    async fn root_requires_authentication_and_redirects_to_the_prefixed_ui() {
        let state = test_state(&[("PATH_PREFIX", "/map-storage///")]);
        let denied = any(State(state.clone()), Request::new(Body::empty())).await;
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
        let request = Request::builder()
            .uri("/")
            .header(header::AUTHORIZATION, "Bearer expected-token")
            .body(Body::empty())
            .unwrap();
        let allowed = any(State(state), request).await;
        assert_eq!(allowed.status(), StatusCode::FOUND);
        assert_eq!(allowed.headers()[header::LOCATION], "/map-storage/ui/");
    }

    #[tokio::test]
    async fn non_canonical_private_files_paths_do_not_bypass_auth() {
        let dir = std::env::temp_dir().join(format!("wa-rust-private-noncanon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("private/files")).unwrap();
        std::fs::write(dir.join("private/files/secret.pdf"), b"private document").unwrap();
        std::fs::create_dir_all(dir.join("maps")).unwrap();
        std::fs::write(dir.join("maps/public.txt"), b"public").unwrap();

        let state = test_state(&[("STORAGE_DIRECTORY", dir.to_str().unwrap())]);

        for path in [
            "//private/files/secret.pdf",
            "/private//files/secret.pdf",
            "/private/./files/secret.pdf",
            "/./private/files/secret.pdf",
            "/private/%2e/files/secret.pdf",
            "/%70rivate//files/secret.pdf",
            "/PRIVATE/secret.pdf",
        ] {
            let request = Request::builder().method(Method::GET).uri(path).body(Body::empty()).unwrap();
            let response = any(State(state.clone()), request).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }

        // Existing `..` rejection and public file serving continue to work.
        let traversal = Request::builder()
            .method(Method::GET)
            .uri("/maps/../private/files/secret.pdf")
            .body(Body::empty())
            .unwrap();
        assert_eq!(any(State(state.clone()), traversal).await.status(), StatusCode::BAD_REQUEST);

        let public_req = Request::builder().method(Method::GET).uri("/maps/public.txt").body(Body::empty()).unwrap();
        assert_eq!(any(State(state), public_req).await.status(), StatusCode::OK);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn non_canonical_private_files_with_domain_name_in_path_do_not_bypass_auth() {
        let dir = std::env::temp_dir().join(format!("wa-rust-private-domain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("acme.maps.test/private/files")).unwrap();
        std::fs::write(dir.join("acme.maps.test/private/files/secret.pdf"), b"tenant secret").unwrap();
        std::fs::create_dir_all(dir.join("acme.maps.test/maps")).unwrap();
        std::fs::write(dir.join("acme.maps.test/maps/public.txt"), b"tenant public").unwrap();

        let state = test_state(&[("STORAGE_DIRECTORY", dir.to_str().unwrap()), ("USE_DOMAIN_NAME_IN_PATH", "true")]);

        for path in [
            "/./private/files/secret.pdf",
            "//private/files/secret.pdf",
            "/private//files/secret.pdf",
            "/private/./files/secret.pdf",
        ] {
            let request = Request::builder()
                .method(Method::GET)
                .uri(path)
                .header(header::HOST, "acme.maps.test")
                .body(Body::empty())
                .unwrap();
            let response = any(State(state.clone()), request).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }

        let public_req = Request::builder()
            .method(Method::GET)
            .uri("/maps/public.txt")
            .header(header::HOST, "acme.maps.test")
            .body(Body::empty())
            .unwrap();
        assert_eq!(any(State(state), public_req).await.status(), StatusCode::OK);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
