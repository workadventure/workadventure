use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use serde_json::{Value, json};

use super::files::{WAM_VERSION_HASH, decode};
use crate::custom_entities::link_path;
use crate::map_storage::unauthorized;
use crate::{AppState, jwt};

fn immutable(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    if !matches!(ext, "png" | "css" | "js" | "jpg" | "jpeg" | "ico" | "svg" | "html" | "htm") {
        return false;
    }
    let hashed = stem.len() > 8
        && stem.as_bytes()[stem.len() - 8..].iter().all(u8::is_ascii_hexdigit)
        && matches!(stem.as_bytes()[stem.len() - 9], b'.' | b'-');
    let uuid = stem.as_bytes().windows(36).any(|w| {
        w.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
    });
    hashed || uuid
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("wam" | "tmj" | "tsj" | "json") => "application/json; charset=utf-8",
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("ico") => "image/vnd.microsoft.icon",
        Some("bmp") => "image/bmp",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("flac") => "audio/x-flac",
        Some("wav") => "audio/wav",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ranged {
    Whole,
    Part(usize, usize),
    Unsatisfiable,
}

/// One byte-range (Express `send` / `range-parser`): only a single `bytes=` range is answered with 206;
/// multi-ranges fall back to 200.
fn byte_range(header: &str, len: usize) -> Ranged {
    let Some(spec) = header.strip_prefix("bytes=").map(str::trim) else {
        return Ranged::Whole;
    };
    if spec.contains(',') {
        return Ranged::Whole;
    }
    let Some((a, b)) = spec.split_once('-') else {
        return Ranged::Whole;
    };
    if a.is_empty() {
        let Ok(suffix) = b.parse::<usize>() else { return Ranged::Whole };
        if suffix == 0 || suffix > len {
            return Ranged::Unsatisfiable;
        }
        Ranged::Part(len - suffix, len - 1)
    } else {
        let Ok(start) = a.parse::<usize>() else { return Ranged::Whole };
        let end = if b.is_empty() {
            len.saturating_sub(1)
        } else {
            let Ok(end) = b.parse::<usize>() else { return Ranged::Whole };
            end.min(len.saturating_sub(1))
        };
        if start >= len || start > end { Ranged::Unsatisfiable } else { Ranged::Part(start, end) }
    }
}

fn read_selected(
    reader: &mut (impl Read + Seek),
    range: Ranged,
    len: usize,
) -> std::io::Result<(StatusCode, Vec<u8>, Option<String>)> {
    match range {
        Ranged::Whole => {
            let mut body = Vec::with_capacity(len);
            reader.read_to_end(&mut body)?;
            Ok((StatusCode::OK, body, None))
        }
        Ranged::Part(start, end) => {
            let count = end - start + 1;
            reader.seek(SeekFrom::Start(u64::try_from(start).unwrap_or(u64::MAX)))?;
            let mut body = vec![0; count];
            reader.read_exact(&mut body)?;
            Ok((StatusCode::PARTIAL_CONTENT, body, Some(format!("bytes {start}-{end}/{len}"))))
        }
        Ranged::Unsatisfiable => Ok((StatusCode::RANGE_NOT_SATISFIABLE, Vec::new(), Some(format!("bytes */{len}")))),
    }
}

/// Like express.static, serve the optional built UI only after stored files, with SPA fallback.
pub(super) async fn ui(asset: &str) -> Option<Response> {
    let root = std::path::Path::new("dist-ui");
    let path = super::resolve(root, asset)?;
    let (bytes, mime) = match tokio::fs::read(path).await {
        Ok(bytes) => (bytes, content_type(asset)),
        Err(_) => (tokio::fs::read(root.join("index.html")).await.ok()?, content_type("index.html")),
    };
    Some(([(header::CONTENT_TYPE, mime)], bytes).into_response())
}

pub(super) async fn serve(state: &AppState, path: &str, raw: &str, headers: &HeaderMap) -> Response {
    if path.contains("..") {
        return (StatusCode::BAD_REQUEST, "Invalid path").into_response();
    }
    let not_found = || {
        (
            StatusCode::NOT_FOUND,
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            format!("Cannot GET {raw}"),
        )
            .into_response()
    };
    let Some(full) = state.storage.path(path) else { return not_found() };
    let Ok(meta) = tokio::fs::metadata(&full).await else { return not_found() };
    if !meta.is_file() || path.ends_with(".tmp") {
        return not_found();
    }
    let len = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map_or(Ranged::Whole, |r| byte_range(r, len));
    let read = tokio::task::spawn_blocking(move || {
        let mut file = std::fs::File::open(full)?;
        read_selected(&mut file, range, len)
    })
    .await;
    let Ok(Ok((status, body, content_range))) = read else { return not_found() };
    let name = path.rsplit('/').next().unwrap_or(path);
    let cache = if path.ends_with(".wam") {
        "max-age=5".to_owned()
    } else if immutable(name) {
        "public, max-age=31536000, immutable".to_owned()
    } else {
        // Empty means the default, like the TS emptyStringToDefault (the chart sets CACHE_CONTROL: "").
        state
            .config
            .raw
            .get("CACHE_CONTROL")
            .filter(|v| !v.is_empty())
            .cloned()
            .unwrap_or_else(|| "public, s-max-age=10".into())
    };
    let modified =
        meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type(path)));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Some(v) = content_range.and_then(|r| HeaderValue::from_str(&r).ok()) {
        h.insert(header::CONTENT_RANGE, v);
    }
    if let Ok(v) = HeaderValue::from_str(&cache) {
        h.insert(header::CACHE_CONTROL, v);
    }
    if let Ok(v) = HeaderValue::from_str(&format!("W/\"{:x}-{modified:x}\"", meta.len())) {
        h.insert(header::ETAG, v);
    }
    response
}

/// `GET /upload-endpoint`, public: DIRECT_UPLOAD_URL, else this server's own `/upload`. The Host header keeps
/// the port, which map-storage's `req.hostname` drops.
pub(in crate::map_storage) async fn upload_endpoint(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty());
    let url = state.config.raw.get("DIRECT_UPLOAD_URL").filter(|v| !v.is_empty()).cloned().unwrap_or_else(|| {
        let proto = get("x-forwarded-proto").unwrap_or("http");
        let host = get("x-forwarded-host").or_else(|| get("host")).unwrap_or("localhost");
        format!("{proto}://{host}{}/upload", get("x-forwarded-prefix").unwrap_or(""))
    });
    axum::Json(json!({ "url": url })).into_response()
}

/// `GET /maps`, public: every WAM file with its map URL, metadata and vendor block.
pub(in crate::map_storage) async fn maps(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let dir = match crate::map_storage::domain_dir(&state, &headers, false) {
        Some(dir) => dir,
        None => return crate::map_storage::invalid_domain(),
    };
    // The tenant's maps only, named as it sees them.
    let list: serde_json::Map<String, Value> = state
        .storage
        .wam_list()
        .await
        .into_iter()
        .filter_map(|(rel, entry)| Some((rel.strip_prefix(dir.as_str())?.to_owned(), entry)))
        .collect();
    axum::Json(json!({ "version": WAM_VERSION_HASH, "maps": list })).into_response()
}

#[derive(serde::Deserialize)]
pub(in crate::map_storage) struct TokenQuery {
    token: Option<String>,
}

fn refused(status: StatusCode, message: &str) -> Response {
    let page = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Error</title></head><body><p>{message}</p></body></html>"
    );
    (status, Html(page)).into_response()
}

/// The openFile property pointing to `path`, and the read tags of the area it is in (none: no restriction).
fn find_file(wam: &Value, path: &str) -> Option<Vec<String>> {
    let points_here = |p: &Value| p["type"] == "openFile" && p["link"].as_str().is_some_and(|l| link_path(l) == path);
    for area in wam["areas"].as_array().into_iter().flatten() {
        let props = area["properties"].as_array().map_or(&[][..], Vec::as_slice);
        if props.iter().any(points_here) {
            let tags = props
                .iter()
                .find(|p| p["type"] == "restrictedRightsPropertyData")
                .and_then(|p| p["readTags"].as_array())
                .map(|t| t.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            return Some(tags);
        }
    }
    let in_entity = wam["entities"]
        .as_object()
        .into_iter()
        .flatten()
        .any(|(_, e)| e["properties"].as_array().into_iter().flatten().any(points_here));
    in_entity.then(Vec::new)
}

/// `GET /private/files/*?token=`: a file the editor uploaded, for a holder of a mapStorageJwt whose map links
/// to it, and who may read the area it is in. The map is read from disk: a link just added may need a moment.
pub(in crate::map_storage) async fn private_file(
    State(state): State<AppState>,
    Query(q): Query<TokenQuery>,
    request: Request,
) -> Response {
    let Some(token) = q.token.filter(|t| !t.is_empty()) else {
        return refused(StatusCode::FORBIDDEN, "Missing token");
    };
    let Ok(claims) = jwt::open(&state.config.secret_key, &token) else {
        return refused(StatusCode::FORBIDDEN, "Invalid token");
    };
    let (Some(wam_url), Some(tags)) = (claims["wamUrl"].as_str(), claims["tags"].as_array()) else {
        return refused(StatusCode::BAD_REQUEST, "Invalid token content");
    };
    let tags: Vec<&str> = tags.iter().filter_map(Value::as_str).collect();
    // The map the token was made for decides the tenant folder.
    let Some(wam_rel) = crate::map_storage::wam_key_of_url(&state.config, wam_url) else {
        return refused(StatusCode::BAD_REQUEST, "Invalid token content");
    };
    let dir = crate::map_storage::world_folder(&state.config, wam_url);
    let raw = request.uri().path().to_owned();
    let path = decode(&raw, false);
    for _ in 0..32 {
        let wam: Value =
            state.storage.read(&wam_rel).await.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if let Some(read_tags) = find_file(&wam, &path) {
            if !read_tags.is_empty() && !read_tags.iter().any(|t| tags.contains(&t.as_str())) {
                return refused(StatusCode::FORBIDDEN, "You are not allowed to access this file");
            }
            return serve(&state, &format!("{dir}{path}"), &raw, request.headers()).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    refused(StatusCode::FORBIDDEN, "This file is not linked from the map")
}

pub(in crate::map_storage) async fn private_file_method(State(state): State<AppState>, request: Request) -> Response {
    if let Some(refused) = unauthorized(&state, request.headers()).await {
        return refused;
    }
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_multibyte_name_is_not_mistaken_for_a_hash_and_does_not_panic() {
        assert!(!immutable("aé0123456.png"));
        assert!(!immutable("ééééé.png"));
        assert!(immutable("tiles-0123abcd.png"));
    }

    #[test]
    fn uploaded_documents_sounds_and_static_assets_have_their_mime_types() {
        assert_eq!(content_type("private/files/document.BMP"), "image/bmp");
        assert_eq!(content_type("assets/sounds/music.m4a"), "audio/mp4");
        assert_eq!(content_type("assets/sounds/music.flac"), "audio/x-flac");
        assert_eq!(content_type("favicon.ico"), "image/vnd.microsoft.icon");
        assert_eq!(content_type("index.htm"), "text/html; charset=utf-8");
    }

    #[test]
    fn tsj_tilesets_are_served_as_json() {
        assert_eq!(content_type("maps/tiles.tsj"), "application/json; charset=utf-8");
    }

    #[test]
    fn a_single_byte_range_is_answered_as_send_does() {
        assert_eq!(byte_range("bytes=0-", 10), Ranged::Part(0, 9));
        assert_eq!(byte_range("bytes=2-4", 10), Ranged::Part(2, 4));
        assert_eq!(byte_range("bytes=5-100", 10), Ranged::Part(5, 9));
        assert_eq!(byte_range("bytes=-3", 10), Ranged::Part(7, 9));
        assert_eq!(byte_range("bytes=10-", 10), Ranged::Unsatisfiable);
        assert_eq!(byte_range("bytes=4-2", 10), Ranged::Unsatisfiable);
        assert_eq!(byte_range("bytes=-20", 10), Ranged::Unsatisfiable);
        assert_eq!(byte_range("bytes=0-1,5-6", 10), Ranged::Whole);
        assert_eq!(byte_range("items=0-1", 10), Ranged::Whole);
    }

    struct CountingReader {
        inner: std::io::Cursor<Vec<u8>>,
        bytes_read: usize,
    }

    impl Read for CountingReader {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            let read = self.inner.read(bytes)?;
            self.bytes_read += read;
            Ok(read)
        }
    }

    impl Seek for CountingReader {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(position)
        }
    }

    #[test]
    fn range_reads_only_the_requested_bytes() {
        let mut reader = CountingReader { inner: std::io::Cursor::new(b"0123456789".to_vec()), bytes_read: 0 };
        let (status, body, content_range) = read_selected(&mut reader, Ranged::Part(2, 4), 10).unwrap();
        assert_eq!(status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(body, b"234");
        assert_eq!(content_range.as_deref(), Some("bytes 2-4/10"));
        assert_eq!(reader.bytes_read, 3);
    }

    #[test]
    fn only_static_assets_with_hashes_or_uuids_are_immutable() {
        assert!(immutable("immutable.a45b7e8f.js"));
        assert!(immutable("x-0123abcd.png"));
        assert!(immutable("img-123e4567-e89b-12d3-a456-426614174000.png"));
        assert!(!immutable("scene-0123abcd.tmj"));
        assert!(!immutable("doc-123e4567-e89b-12d3-a456-426614174000.pdf"));
        assert!(!immutable("music-123e4567-e89b-12d3-a456-426614174000.mp3"));
        assert!(!immutable("normal-file.js"));
        assert!(!immutable("a45b7e8f.js"));
    }

    #[test]
    fn a_private_file_is_found_with_the_read_tags_of_its_area() {
        let wam = json!({"areas": [{"properties": [
            {"type": "openFile", "link": "http://maps.test:8880/private/files/a%20b-1.pdf"},
            {"type": "restrictedRightsPropertyData", "readTags": ["admin"], "writeTags": []}
        ]}], "entities": {"e": {"properties": [{"type": "openFile", "link": "http://maps.test/private/files/c.pdf"}]}}});
        assert_eq!(find_file(&wam, "/private/files/a b-1.pdf"), Some(vec!["admin".to_owned()]));
        assert_eq!(find_file(&wam, "/private/files/c.pdf"), Some(vec![]));
        assert_eq!(find_file(&wam, "/private/files/x.pdf"), None);
    }

    #[tokio::test]
    async fn missing_file_returns_404_with_no_store_cache_control() {
        let dir = std::env::temp_dir().join(format!("wa-rust-404-nostore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vars: std::collections::HashMap<String, String> =
            [("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
        let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
        let resp = serve(
            &state,
            "/img-123e4567-e89b-12d3-a456-426614174000.png",
            "/img-123e4567-e89b-12d3-a456-426614174000.png",
            &HeaderMap::new(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(resp.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()), Some("no-store"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
