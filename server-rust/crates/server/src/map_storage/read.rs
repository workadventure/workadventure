use std::io::SeekFrom;
use std::time::Duration;

use aws_sdk_s3::operation::get_object::GetObjectOutput;
use aws_sdk_s3::primitives::{ByteStream, DateTime, DateTimeFormat};
use axum::body::{Body, Bytes};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use futures_util::stream;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::time::Instant;

use super::files::{WAM_VERSION_HASH, decode};
use crate::http::{http_date, if_range_matches};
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

pub(super) fn content_type(path: &str) -> &'static str {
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
        _ => mime_guess::from_path(path).first_raw().unwrap_or("application/octet-stream"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ranged {
    Whole,
    Part(usize, usize),
    Unsatisfiable,
}

/// Express send combines adjacent and overlapping ranges and ignores unsatisfiable members.
/// Only one contiguous result can be served without multipart encoding.
fn byte_range(header: &str, len: usize) -> Ranged {
    let Some(spec) = header.trim_start().strip_prefix("bytes=") else { return Ranged::Whole };
    let mut ranges: Vec<_> = spec.split(',').filter_map(|part| byte_span(part.trim(), len)).collect();
    ranges.sort_unstable();
    let Some(&(start, mut end)) = ranges.first() else { return Ranged::Unsatisfiable };
    for &(next, last) in &ranges[1..] {
        if next > end + 1 {
            return Ranged::Whole;
        }
        end = end.max(last);
    }
    Ranged::Part(start, end)
}

// A range endpoint or suffix may exceed both the representation size and usize.
fn range_number(raw: &str) -> Option<usize> {
    let digits = raw.trim();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(digits.parse().unwrap_or(usize::MAX))
}

fn byte_span(spec: &str, len: usize) -> Option<(usize, usize)> {
    let last = len.checked_sub(1)?;
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.trim().is_empty() {
        (len.saturating_sub(range_number(b)?), last)
    } else {
        let end = if b.trim().is_empty() { last } else { range_number(b)?.min(last) };
        (range_number(a)?, end)
    };
    (start <= end).then_some((start, end))
}

fn requested_range<'a>(headers: &'a HeaderMap, current: &HeaderMap) -> Option<&'a str> {
    let range = headers.get(header::RANGE)?.to_str().ok()?;
    if_range_matches(headers, current.get(header::ETAG), current.get(header::LAST_MODIFIED)).then_some(range)
}

const DISK_CHUNK: usize = 64 * 1024;

/// Keep the same file descriptor as the metadata lookup and read only when the client polls.
async fn disk_body(mut file: tokio::fs::File, range: Ranged, size: usize) -> std::io::Result<Body> {
    if let Ranged::Part(start, _) = range {
        file.seek(SeekFrom::Start(start as u64)).await?;
    }
    let chunks = stream::try_unfold((file, size), |(mut file, remaining)| async move {
        if remaining == 0 {
            return Ok::<_, std::io::Error>(None);
        }
        let count = remaining.min(DISK_CHUNK);
        let mut chunk = vec![0; count];
        file.read_exact(&mut chunk).await?;
        Ok(Some((chunk, (file, remaining - count))))
    });
    Ok(Body::from_stream(chunks))
}

/// Like express.static, serve the optional built UI only after stored files, with SPA fallback.
pub(super) async fn ui(root: &std::path::Path, path: &str, prefix: &str) -> Option<Response> {
    // Path normalization removes the trailing slash from the root redirect.
    let asset = match path {
        "/ui" => "index.html",
        _ => path.strip_prefix("/ui/")?,
    };
    if asset != "index.html"
        && let Ok(bytes) = tokio::fs::read(super::resolve(root, asset)?).await
    {
        return Some(([(header::CONTENT_TYPE, content_type(asset))], bytes).into_response());
    }
    // Vite emits relative asset URLs. Keep those and the UI's ../maps request anchored on deep links.
    let index = tokio::fs::read_to_string(root.join("index.html")).await.ok()?;
    let base = format!(r#"<head><base href="{}/ui/">"#, crate::html::escape_html(prefix));
    Some(Html(index.replacen("<head>", &base, 1)).into_response())
}

/// S3 compares strong tags. Compression proxies often add a weak prefix to each tag.
fn request_tags(headers: &HeaderMap) -> Option<String> {
    let tags = headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .map(|tag| tag.strip_prefix("W/").unwrap_or(tag))
        .collect::<Vec<_>>()
        .join(", ");
    (!tags.is_empty()).then_some(tags)
}

fn object_headers(
    path: &str,
    etag: Option<&str>,
    expires: Option<&str>,
    modified: Option<&DateTime>,
    mime: Option<&str>,
) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (name, value) in [(header::ETAG, etag), (header::EXPIRES, expires)] {
        if let Some(value) = value.and_then(|v| HeaderValue::from_str(v).ok()) {
            h.insert(name, value);
        }
    }
    if let Some(date) = modified.and_then(http_date) {
        h.insert(header::LAST_MODIFIED, date);
    }
    let inferred = content_type(path);
    let mime = if inferred == "application/octet-stream" { mime.unwrap_or(inferred) } else { inferred };
    if let Ok(value) = HeaderValue::from_str(mime) {
        h.insert(header::CONTENT_TYPE, value);
    }
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h
}

/// The chunks of an object, as the client asks for them. A client that asks for none during `wait` loses the
/// download, so that it cannot keep the permit by leaving its connection open.
fn client_paced(
    body: ByteStream,
    permit: impl Send + 'static,
    wait: Duration,
) -> impl futures_util::Stream<Item = std::io::Result<Bytes>> {
    // Empty while a chunk is on its way from S3, and once the download is over.
    let idle = std::sync::Arc::new(parking_lot::Mutex::new(Some((Instant::now(), body, permit))));
    let watched = std::sync::Arc::downgrade(&idle);
    tokio::spawn(async move {
        let mut check = Instant::now() + wait;
        loop {
            tokio::time::sleep_until(check).await;
            let Some(idle) = watched.upgrade() else { return };
            let mut idle = idle.lock();
            check = idle.as_ref().map_or_else(Instant::now, |(since, ..)| *since) + wait;
            if check <= Instant::now() {
                idle.take();
                return;
            }
        }
    });
    stream::try_unfold(idle, move |idle| async move {
        let taken = idle.lock().take();
        let Some((_, mut body, permit)) = taken else {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "the client stopped reading"));
        };
        let Some(bytes) = super::objects::next_chunk(&mut body, wait).await? else { return Ok(None) };
        *idle.lock() = Some((Instant::now(), body, permit));
        Ok(Some((bytes, idle)))
    })
}

fn object_response(
    path: &str,
    headers: &HeaderMap,
    object: GetObjectOutput,
    permit: impl Send + 'static,
    wait: Duration,
) -> Response {
    let mut response = Response::new(Body::empty());
    let h = response.headers_mut();
    *h = object_headers(path, object.e_tag(), object.expires_string(), object.last_modified(), object.content_type());
    // Some providers ignore lists of ETags. Check the returned version before streaming.
    if let Some(status) = read_condition(headers, h, object.last_modified()) {
        *response.status_mut() = status;
        return response;
    }
    if let Some(len) = object.content_length().filter(|n| *n >= 0) {
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(len as u64));
    }
    if let Some(range) = object.content_range().and_then(|v| HeaderValue::from_str(v).ok()) {
        h.insert(header::CONTENT_RANGE, range);
        *response.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    *response.body_mut() = Body::from_stream(client_paced(object.body, permit, wait));
    response
}

fn condition_date(headers: &HeaderMap, name: header::HeaderName) -> Option<i64> {
    let mut values = headers.get_all(name).iter();
    let date = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    DateTime::from_str(date, DateTimeFormat::HttpDate).ok().map(|date| date.secs())
}

fn requires_version(headers: &HeaderMap) -> bool {
    headers.contains_key(header::IF_MATCH) || headers.contains_key(header::IF_UNMODIFIED_SINCE)
}

/// A failed version requirement takes precedence over a cache hit and any requested range.
fn read_condition(headers: &HeaderMap, metadata: &mut HeaderMap, modified: Option<&DateTime>) -> Option<StatusCode> {
    let current = metadata.get(header::ETAG).and_then(|v| v.to_str().ok());
    let failed = if headers.contains_key(header::IF_MATCH) {
        !headers
            .get_all(header::IF_MATCH)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|list| list.split(','))
            .map(str::trim)
            .any(|tag| tag == "*" || (tag.starts_with('"') && Some(tag) == current))
    } else {
        condition_date(headers, header::IF_UNMODIFIED_SINCE)
            .is_some_and(|since| modified.is_some_and(|time| time.secs() > since))
    };
    if failed {
        metadata.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return Some(StatusCode::PRECONDITION_FAILED);
    }
    let cached = if headers.contains_key(header::IF_NONE_MATCH) {
        let weak = current.map(|tag| tag.strip_prefix("W/").unwrap_or(tag));
        request_tags(headers)
            .is_some_and(|tags| tags == "*" || tags.split(',').map(str::trim).any(|tag| Some(tag) == weak))
    } else {
        condition_date(headers, header::IF_MODIFIED_SINCE)
            .is_some_and(|since| modified.is_some_and(|time| time.secs() <= since))
    };
    cached.then_some(StatusCode::NOT_MODIFIED)
}

fn range_headers(h: &mut HeaderMap, range: Ranged, len: usize) -> (StatusCode, usize) {
    let (status, size, content_range) = match range {
        Ranged::Whole => (StatusCode::OK, len, None),
        Ranged::Part(start, end) => {
            (StatusCode::PARTIAL_CONTENT, end - start + 1, Some(format!("bytes {start}-{end}/{len}")))
        }
        Ranged::Unsatisfiable => {
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            (StatusCode::RANGE_NOT_SATISFIABLE, 0, Some(format!("bytes */{len}")))
        }
    };
    if let Some(value) = content_range.and_then(|r| HeaderValue::from_str(&r).ok()) {
        h.insert(header::CONTENT_RANGE, value);
    }
    (status, size)
}

async fn select_object(
    objects: &super::objects::Objects,
    path: &str,
    headers: &HeaderMap,
) -> Result<(Response, Ranged), StatusCode> {
    let object = objects.head(path).await?;
    let mut h =
        object_headers(path, object.e_tag(), object.expires_string(), object.last_modified(), object.content_type());
    if let Some(status) = read_condition(headers, &mut h, object.last_modified()) {
        return Ok(((status, h).into_response(), Ranged::Whole));
    }
    let len = object.content_length().and_then(|n| usize::try_from(n).ok()).ok_or(StatusCode::BAD_GATEWAY)?;
    let range = requested_range(headers, &h).map_or(Ranged::Whole, |r| byte_range(r, len));
    let (status, size) = range_headers(&mut h, range, len);
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(size as u64));
    Ok(((status, h).into_response(), range))
}

async fn serve_object(
    objects: &super::objects::Objects,
    path: &str,
    method: &Method,
    headers: &HeaderMap,
) -> Result<Response, StatusCode> {
    // S3 can answer 304 without exposing the metadata needed to check If-Match first.
    let tags = if requires_version(headers) { None } else { request_tags(headers) };
    let raw = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).filter(|r| r.starts_with("bytes="));
    // S3 only accepts one range. Merge adjacent spans using the object's actual size.
    let mut expected_span = None;
    let merged;
    let range = if method == Method::HEAD || raw.is_some_and(|r| r.contains(',')) {
        let (head, selected) = select_object(objects, path, headers).await?;
        if method == Method::HEAD || !head.status().is_success() {
            return Ok(head);
        }
        if let Ranged::Part(start, end) = selected {
            expected_span = head.headers().get(header::CONTENT_RANGE).cloned();
            merged = format!("bytes={start}-{end}");
            Some(merged.as_str())
        } else {
            None
        }
    } else {
        raw
    };
    if let Some(range) = range {
        match objects.download(path, Some(range), tags.as_deref()).await {
            Ok((object, permit)) => {
                let response = object_response(path, headers, object, permit, objects.request_timeout);
                if response.status() != StatusCode::PARTIAL_CONTENT
                    || (requested_range(headers, response.headers()).is_some()
                        && expected_span
                            .as_ref()
                            .is_none_or(|span| Some(span) == response.headers().get(header::CONTENT_RANGE)))
                {
                    return Ok(response);
                }
                // Drop the stale slice and its permit before fetching the complete replacement.
            }
            Err(StatusCode::RANGE_NOT_SATISFIABLE) => {
                let (head, _) = select_object(objects, path, headers).await?;
                if !head.status().is_success() {
                    return Ok(head);
                }
            }
            Err(status) => return Err(status),
        }
    }
    let (object, permit) = objects.download(path, None, tags.as_deref()).await?;
    Ok(object_response(path, headers, object, permit, objects.request_timeout))
}

pub(super) async fn serve(state: &AppState, path: &str, raw: &str, method: &Method, headers: &HeaderMap) -> Response {
    if !state.storage.allows_asset_name(path) {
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
    if let Some(objects) = &state.storage.objects {
        let mut response = match serve_object(objects, path, method, headers).await {
            Ok(response) if response.status().is_client_error() => return response,
            Ok(response) => response,
            Err(StatusCode::NOT_FOUND) => return not_found(),
            Err(StatusCode::NOT_MODIFIED) => StatusCode::NOT_MODIFIED.into_response(),
            Err(status) => return (status, [(header::CACHE_CONTROL, "no-store")]).into_response(),
        };
        if let Ok(value) = HeaderValue::from_str(&cache) {
            response.headers_mut().insert(header::CACHE_CONTROL, value);
        }
        return response;
    }
    let Some(full) = state.storage.path(path) else { return not_found() };
    // Uploads replace files atomically. Read the validators and bytes from the same open file.
    let Ok(file) = tokio::fs::File::open(full).await else { return not_found() };
    let Ok(meta) = file.metadata().await else { return not_found() };
    if !meta.is_file() || path.ends_with(".tmp") {
        return not_found();
    }
    let len = usize::try_from(meta.len()).unwrap_or(usize::MAX);
    let modified = meta.modified().ok();
    let etag = modified
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|age| HeaderValue::from_str(&format!("W/\"{:x}-{:x}\"", meta.len(), age.as_millis())).ok());
    let modified = modified.map(DateTime::from);
    let last_modified = modified.as_ref().and_then(http_date);
    let mut response = Response::new(Body::empty());
    let h = response.headers_mut();
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if let Ok(v) = HeaderValue::from_str(&cache) {
        h.insert(header::CACHE_CONTROL, v);
    }
    if let Some(value) = etag {
        h.insert(header::ETAG, value);
    }
    if let Some(value) = last_modified {
        h.insert(header::LAST_MODIFIED, value);
    }
    if matches!(*method, Method::GET | Method::HEAD)
        && let Some(status) = read_condition(headers, h, modified.as_ref())
    {
        *response.status_mut() = status;
        return response;
    }
    let range = requested_range(headers, h).map_or(Ranged::Whole, |r| byte_range(r, len));
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type(path)));
    let (status, size) = range_headers(h, range, len);
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(size as u64));
    if method != Method::HEAD && size > 0 {
        let Ok(body) = disk_body(file, range, size).await else { return not_found() };
        *response.body_mut() = body;
    }
    *response.status_mut() = status;
    response
}

/// `GET /upload-endpoint`, public: DIRECT_UPLOAD_URL, else this server's own `/upload`. The Host header keeps
/// the port, which map-storage's `req.hostname` drops.
pub(in crate::map_storage) async fn upload_endpoint(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let get = |name: &str| crate::http::first_hop(&headers, name);
    let url = state.config.raw.get("DIRECT_UPLOAD_URL").filter(|v| !v.is_empty()).cloned().unwrap_or_else(|| {
        let proto = get("x-forwarded-proto").unwrap_or("http");
        let host = get("x-forwarded-host").or_else(|| get("host")).unwrap_or("localhost");
        let prefix = get("x-forwarded-prefix").unwrap_or(&state.config.map_storage_prefix).trim_end_matches('/');
        format!("{proto}://{host}{prefix}/upload")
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
    let Ok(entries) = state.storage.wam_list(&dir).await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    // Rust reads the live list rather than rebuilding a cache file. Notify the
    // Admin when this process first discovers maps provisioned outside the API.
    if !entries.is_empty() {
        super::send_map_update(&state, super::request_hostname(&headers), None, true);
    }
    let list: serde_json::Map<String, Value> = entries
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
fn find_file(wam: &Value, origin: &reqwest::Url, path: &str) -> Option<Vec<String>> {
    let points_here = |p: &Value| {
        p["type"] == "openFile"
            && p["link"]
                .as_str()
                .and_then(|link| origin.join(link).ok())
                .is_some_and(|url| url.origin() == origin.origin() && decode(url.path()).as_deref() == Some(path))
    };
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
/// to it, and who may read the area it is in. The persisted map is checked: a link just added may need a moment.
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
    #[derive(serde::Deserialize)]
    struct FileAccess {
        #[serde(rename = "wamUrl")]
        wam_url: String,
        #[serde(default)]
        tags: Vec<String>,
    }
    let Ok(FileAccess { wam_url, tags }) = serde_json::from_value(claims) else {
        return refused(StatusCode::BAD_REQUEST, "Invalid token content");
    };
    let wam_url = wam_url.as_str();
    // The map the token was made for decides the tenant folder.
    let Some(wam_rel) = crate::map_storage::wam_key_of_url(&state.config, wam_url) else {
        return refused(StatusCode::BAD_REQUEST, "Invalid token content");
    };
    let dir = crate::map_storage::world_folder(&state.config, wam_url);
    if super::domain_dir(&state, request.headers(), false).as_ref() != Some(&dir) {
        return refused(StatusCode::FORBIDDEN, "The token was issued for another world");
    }
    let Ok(origin) = reqwest::Url::parse(wam_url) else {
        return refused(StatusCode::BAD_REQUEST, "Invalid token content");
    };
    let Some(prefix) = super::url_prefix(&state.config, &origin) else {
        return refused(StatusCode::BAD_REQUEST, "Invalid map prefix");
    };
    let raw = request.uri().path().to_owned();
    let Some(path) = decode(&raw) else { return refused(StatusCode::BAD_REQUEST, "Invalid path") };
    let public_path = format!("{prefix}{path}");
    let key = format!("{dir}{}", path.trim_start_matches('/'));
    for _ in 0..32 {
        let wam: Value =
            state.storage.read(&wam_rel).await.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if let Some(read_tags) = find_file(&wam, &origin, &public_path) {
            if !read_tags.is_empty() && !read_tags.iter().any(|t| tags.contains(t)) {
                return refused(StatusCode::FORBIDDEN, "You are not allowed to access this file");
            }
            return serve(&state, &key, &raw, request.method(), request.headers()).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    refused(StatusCode::FORBIDDEN, "This file is not linked from the map")
}

pub(in crate::map_storage) async fn private_file_method(State(state): State<AppState>, request: Request) -> Response {
    if let Some(refused) = unauthorized(&state, &request).await {
        return refused;
    }
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn s3_stream_holds_the_permit_until_consumed_or_dropped() {
        let capacity = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
        let file = || {
            GetObjectOutput::builder()
                .body(vec![1u8, 2, 3].into())
                .content_type("audio/example")
                .content_length(3)
                .content_range("bytes 2-4/10")
                .build()
        };
        let permit = capacity.clone().try_acquire_owned().unwrap();
        let response = object_response("/audio.custom", &HeaderMap::new(), file(), permit, Duration::from_secs(1));
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "audio/example");
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 2-4/10");
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "3");
        assert_eq!(capacity.available_permits(), 0);
        let bytes = axum::body::to_bytes(response.into_body(), 3).await.unwrap();
        assert_eq!(&bytes[..], &[1, 2, 3]);
        let permit = capacity.clone().try_acquire_owned().unwrap();
        let response = object_response("/scene.tmj", &HeaderMap::new(), file(), permit, Duration::from_secs(1));
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json; charset=utf-8");
        drop(response);
        assert_eq!(capacity.available_permits(), 1);
    }

    #[tokio::test]
    async fn s3_weak_etag_lists_are_forwarded_and_checked_when_the_provider_ignores_them() {
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static(r#"W/"old", W/"current""#));
        let tags = request_tags(&headers);
        assert_eq!(tags.as_deref(), Some(r#""old", "current""#));
        let capacity = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
        let object = GetObjectOutput::builder().e_tag(r#""current""#).content_length(12).build();
        let permit = capacity.clone().try_acquire_owned().unwrap();
        let response = object_response("/scene.tmj", &headers, object, permit, Duration::from_secs(1));
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(response.headers()[header::ETAG], r#""current""#);
        assert!(!response.headers().contains_key(header::CONTENT_LENGTH));
        assert_eq!(capacity.available_permits(), 1);
        assert!(axum::body::to_bytes(response.into_body(), 0).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn stalled_s3_download_fails_and_releases_capacity_for_the_next_request() {
        use futures_util::StreamExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let mock = axum::Router::new()
            .route(
                "/maps/stalled",
                axum::routing::get(|| async {
                    let first = stream::once(async { Ok::<_, std::io::Error>("a") });
                    ([(header::CONTENT_LENGTH, "2")], Body::from_stream(first.chain(stream::pending())))
                }),
            )
            .route("/maps/next", axum::routing::get(|| async { "ok" }));
        let server = tokio::spawn(async move { axum::serve(listener, mock).await });
        let vars = [
            ("SECRET_KEY", "test"),
            ("AWS_ACCESS_KEY_ID", "example"),
            ("AWS_SECRET_ACCESS_KEY", "example"),
            ("AWS_BUCKET", "maps"),
            ("AWS_URL", &endpoint),
            ("S3_MAX_PARALLEL_REQUESTS", "1"),
            ("S3_REQUEST_TIMEOUT", "500"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let config = crate::config::Config::load(crate::config::Env::new(vars)).unwrap();
        let storage = super::super::objects::Objects::from_config(&config).unwrap();
        let headers = HeaderMap::new();
        let response = serve_object(&storage, "stalled", &Method::GET, &headers).await.unwrap();
        let mut chunks = response.into_body().into_data_stream();
        assert_eq!(chunks.next().await.unwrap().unwrap(), "a");
        let error = tokio::time::timeout(Duration::from_secs(3), chunks.next()).await.unwrap().unwrap().unwrap_err();
        assert!(error.to_string().contains("timed out"), "{error}");
        // Keep the failed body alive. A new request must already be able to take the only slot.
        let next = tokio::time::timeout(Duration::from_secs(3), storage.get("next")).await.unwrap().unwrap();
        assert_eq!(next, b"ok");
        server.abort();
    }

    async fn bucket_with_a_large_file(
        parallel_requests: &str,
        request_timeout: &str,
    ) -> super::super::objects::Objects {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let mock = axum::Router::new()
            .route("/maps/large", axum::routing::get(|| async { vec![0_u8; 8 * 1024 * 1024] }))
            .route("/maps/next", axum::routing::get(|| async { "ok" }))
            .fallback(|| async { "<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>" });
        tokio::spawn(async move { axum::serve(listener, mock).await });
        let vars = [
            ("SECRET_KEY", "test"),
            ("AWS_ACCESS_KEY_ID", "example"),
            ("AWS_SECRET_ACCESS_KEY", "example"),
            ("AWS_BUCKET", "maps"),
            ("AWS_URL", &endpoint),
            ("S3_MAX_PARALLEL_REQUESTS", parallel_requests),
            ("S3_REQUEST_TIMEOUT", request_timeout),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let config = crate::config::Config::load(crate::config::Env::new(vars)).unwrap();
        super::super::objects::Objects::from_config(&config).unwrap()
    }

    #[tokio::test]
    async fn a_client_that_stops_reading_gives_its_s3_slot_back() {
        use futures_util::StreamExt;
        let storage = bucket_with_a_large_file("1", "500").await;
        let response = serve_object(&storage, "large", &Method::GET, &HeaderMap::new()).await.unwrap();
        let mut chunks = response.into_body().into_data_stream();
        chunks.next().await.unwrap().unwrap();
        let next = tokio::time::timeout(Duration::from_secs(3), storage.get("next")).await;
        assert_eq!(next.expect("the idle download still holds the only slot").unwrap(), b"ok");
        // The client learns that its file is incomplete.
        assert!(chunks.next().await.unwrap().is_err());

        // A client that reads slowly, but does read, gets the whole file.
        let response = serve_object(&storage, "large", &Method::GET, &HeaderMap::new()).await.unwrap();
        let mut chunks = response.into_body().into_data_stream();
        let mut size = 0;
        for pause in (0..4).map(|_| 200).chain(std::iter::repeat(0)) {
            tokio::time::sleep(Duration::from_millis(pause)).await;
            let Some(chunk) = chunks.next().await else { break };
            size += chunk.unwrap().len();
        }
        assert_eq!(size, 8 * 1024 * 1024);
    }

    #[tokio::test]
    async fn downloads_leave_s3_slots_for_rooms_saves_and_health_checks() {
        let storage = bucket_with_a_large_file("4", "60000").await;
        let headers = HeaderMap::new();
        let mut open = Vec::new();
        while let Ok(response) =
            tokio::time::timeout(Duration::from_secs(1), serve_object(&storage, "large", &Method::GET, &headers)).await
        {
            open.push(response.unwrap());
        }
        assert!(open.len() >= 2, "only {} downloads at once", open.len());
        let next = tokio::time::timeout(Duration::from_secs(3), storage.get("next")).await;
        assert_eq!(next.expect("downloads hold every slot").unwrap(), b"ok");
        assert!(tokio::time::timeout(Duration::from_secs(3), storage.health()).await.unwrap());
        // A finished download makes room for the next one.
        open.pop();
        let next = serve_object(&storage, "next", &Method::GET, &headers);
        assert!(tokio::time::timeout(Duration::from_secs(3), next).await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn s3_missing_assets_are_not_cached_and_failed_listings_do_not_report_empty_maps() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let mock =
            axum::Router::new().fallback(|| async { (StatusCode::NOT_FOUND, "<Error><Code>NoSuchKey</Code></Error>") });
        let server = tokio::spawn(async move { axum::serve(listener, mock).await });
        let vars = [
            ("SECRET_KEY", "test"),
            ("AWS_ACCESS_KEY_ID", "example"),
            ("AWS_SECRET_ACCESS_KEY", "example"),
            ("AWS_BUCKET", "maps"),
            ("AWS_URL", &endpoint),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
        let path = "/image-12345678.png";
        let response = serve(&state, path, path, &Method::GET, &HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let response = maps(State(state), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        server.abort();
    }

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
        assert_eq!(content_type("assets/Module.WASM"), "application/wasm");
        assert_eq!(content_type("captions.vtt"), "text/vtt");
        assert_eq!(content_type("asset.unknown-format"), "application/octet-stream");
        assert_eq!(content_type("index.htm"), "text/html; charset=utf-8");
    }

    #[tokio::test]
    async fn map_ui_serves_the_normalized_root_assets_and_prefixed_deep_links() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        tokio::fs::create_dir(&root).await.unwrap();
        tokio::fs::write(root.join("index.html"), "<head></head>").await.unwrap();
        tokio::fs::write(root.join("app.js"), "export {}").await.unwrap();
        for path in ["/ui", "/ui/index.html", "/ui/maps/edit"] {
            let response = ui(&root, path, "/map-storage").await.unwrap();
            assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
            let html = axum::body::to_bytes(response.into_body(), 256).await.unwrap();
            assert_eq!(html, r#"<head><base href="&#x2F;map-storage/ui/"></head>"#);
        }
        let js = ui(&root, "/ui/app.js", "").await.unwrap();
        assert_eq!(js.headers()[header::CONTENT_TYPE], "application/javascript; charset=utf-8");
        assert_eq!(axum::body::to_bytes(js.into_body(), 256).await.unwrap(), "export {}");
        assert!(ui(&root, "/ui-other", "").await.is_none());
        assert!(ui(&root, "/ui/../outside", "").await.is_none());
        tokio::fs::remove_dir_all(root).await.unwrap();
    }

    #[test]
    fn tsj_tilesets_are_served_as_json() {
        assert_eq!(content_type("maps/tiles.tsj"), "application/json; charset=utf-8");
    }

    #[test]
    fn overlapping_adjacent_and_unsatisfiable_ranges_combine_before_selection() {
        assert_eq!(byte_range("bytes=6-7,0-1, 2-4,4-5,1-3", 10), Ranged::Part(0, 7));
        assert_eq!(byte_range("bytes=10-,4-6,5-5,-3", 10), Ranged::Part(4, 9));
        assert_eq!(byte_range("bytes=0-2,4-8,2-2", 10), Ranged::Whole);
        assert_eq!(byte_range("bytes=10-,9-2,-0", 10), Ranged::Unsatisfiable);
        assert_eq!(byte_range("bytes=0-,-2", 0), Ranged::Unsatisfiable);
    }

    #[tokio::test]
    async fn disk_downloads_stream_the_selected_version_in_bounded_chunks() {
        use futures_util::StreamExt;
        let dir = tempfile::tempdir().unwrap();
        let vars = [("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.path().to_str().unwrap())]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
        let name = "clip.mp4";
        let path = dir.path().join(name);
        let data: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
        for (range, expected) in [(None, &data[..]), (Some("bytes=121-230000"), &data[121..=230000])] {
            tokio::fs::write(&path, &data).await.unwrap();
            let mut headers = HeaderMap::new();
            if let Some(range) = range {
                headers.insert(header::RANGE, HeaderValue::from_static(range));
            }
            let response = serve(&state, name, name, &Method::GET, &headers).await;
            assert_eq!(response.headers()[header::CONTENT_LENGTH], expected.len().to_string());
            let replacement = dir.path().join("replacement");
            tokio::fs::write(&replacement, "new").await.unwrap();
            tokio::fs::rename(replacement, &path).await.unwrap();
            let mut received = Vec::new();
            let mut body = response.into_body().into_data_stream();
            while let Some(chunk) = body.next().await {
                let chunk = chunk.unwrap();
                assert!(chunk.len() <= 64 * 1024, "buffered {} bytes", chunk.len());
                received.extend_from_slice(&chunk);
            }
            assert_eq!(received.len(), expected.len());
            assert!(received == expected);
        }
    }

    #[tokio::test]
    async fn if_range_requires_an_exact_verifiable_date_before_sending_any_partial_response() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        tokio::fs::create_dir(&dir).await.unwrap();
        tokio::fs::write(dir.join("clip.mp4"), b"0123456789").await.unwrap();
        let vars = [("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
        let path = "clip.mp4";
        let mut headers = HeaderMap::new();
        let response = serve(&state, path, path, &Method::GET, &headers).await;
        let current = response.headers()[header::LAST_MODIFIED].clone();
        let weak = response.headers()[header::ETAG].clone();
        headers.insert(header::RANGE, HeaderValue::from_static("bytes=2-6"));
        assert_eq!(requested_range(&headers, &HeaderMap::new()), Some("bytes=2-6"));
        headers.insert(header::IF_RANGE, current);
        assert_eq!(requested_range(&headers, &HeaderMap::new()), None);
        headers.insert(header::RANGE, HeaderValue::from_static("bytes=-4096"));
        let suffix = serve(&state, path, path, &Method::GET, &headers).await;
        assert_eq!(suffix.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(suffix.headers()[header::CONTENT_RANGE], "bytes 0-9/10");
        assert_eq!(axum::body::to_bytes(suffix.into_body(), 10).await.unwrap(), "0123456789");
        headers.insert(header::RANGE, HeaderValue::from_static("bytes=4-6,2-3"));
        let partial = serve(&state, path, path, &Method::GET, &headers).await;
        assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(partial.headers()[header::CONTENT_RANGE], "bytes 2-6/10");
        assert_eq!(axum::body::to_bytes(partial.into_body(), 10).await.unwrap(), "23456");
        for validator in [
            weak,
            HeaderValue::from_static("Thu, 01 Jan 1970 00:00:00 GMT"),
            HeaderValue::from_static("Fri, 01 Jan 2100 00:00:00 GMT"),
            HeaderValue::from_static("unknown"),
        ] {
            headers.insert(header::IF_RANGE, validator);
            let whole = serve(&state, path, path, &Method::GET, &headers).await;
            assert_eq!(whole.status(), StatusCode::OK);
            assert!(!whole.headers().contains_key(header::CONTENT_RANGE));
            assert_eq!(axum::body::to_bytes(whole.into_body(), 10).await.unwrap(), "0123456789");
        }
        headers.insert(header::RANGE, HeaderValue::from_static("bytes=999-"));
        assert_eq!(serve(&state, path, path, &Method::GET, &headers).await.status(), StatusCode::OK);
        tokio::fs::remove_dir_all(dir).await.unwrap();
    }

    #[test]
    fn a_single_byte_range_is_bounded_by_the_file_size() {
        assert_eq!(byte_range("bytes=0-", 10), Ranged::Part(0, 9));
        assert_eq!(byte_range("bytes=2-4", 10), Ranged::Part(2, 4));
        assert_eq!(byte_range("bytes=5-100", 10), Ranged::Part(5, 9));
        assert_eq!(byte_range("bytes=-3", 10), Ranged::Part(7, 9));
        assert_eq!(byte_range("bytes=10-", 10), Ranged::Unsatisfiable);
        assert_eq!(byte_range("bytes=4-2", 10), Ranged::Unsatisfiable);
        assert_eq!(byte_range("bytes=-20", 10), Ranged::Part(0, 9));
        assert_eq!(byte_range("bytes=-0", 10), Ranged::Unsatisfiable);
        assert_eq!(byte_range("bytes=-20", 0), Ranged::Unsatisfiable);
        assert_eq!(byte_range("bytes=-99999999999999999999999", 10), Ranged::Part(0, 9));
        assert_eq!(byte_range("bytes=3-99999999999999999999999", 10), Ranged::Part(3, 9));
        assert_eq!(byte_range("bytes=0-1,5-6", 10), Ranged::Whole);
        assert_eq!(byte_range("items=0-1", 10), Ranged::Whole);
    }

    #[tokio::test]
    async fn range_reads_only_the_requested_bytes() {
        use std::io::{Seek, Write};
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"0123456789").unwrap();
        let reader = tokio::fs::File::from_std(file.try_clone().unwrap());
        let body = disk_body(reader, Ranged::Part(2, 4), 3).await.unwrap();
        assert_eq!(file.stream_position().unwrap(), 2);
        assert_eq!(axum::body::to_bytes(body, 3).await.unwrap(), "234");
        assert_eq!(file.stream_position().unwrap(), 5);
    }

    #[tokio::test]
    async fn dropping_a_disk_response_stops_reads_and_truncation_fails_the_body() {
        use futures_util::StreamExt;
        use std::io::Seek;
        let mut file = tempfile::tempfile().unwrap();
        file.set_len(3 * DISK_CHUNK as u64).unwrap();
        let reader = tokio::fs::File::from_std(file.try_clone().unwrap());
        let mut chunks = disk_body(reader, Ranged::Whole, 3 * DISK_CHUNK).await.unwrap().into_data_stream();
        assert_eq!(chunks.next().await.unwrap().unwrap().len(), DISK_CHUNK);
        drop(chunks);
        assert_eq!(file.stream_position().unwrap(), DISK_CHUNK as u64);

        let reader = tokio::fs::File::from_std(file.try_clone().unwrap());
        let body = disk_body(reader, Ranged::Part(0, 9), 10).await.unwrap();
        file.set_len(4).unwrap();
        assert!(axum::body::to_bytes(body, 10).await.is_err());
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
        let origin = reqwest::Url::parse("http://maps.test:8880/main.wam").unwrap();
        assert_eq!(find_file(&wam, &origin, "/private/files/c.pdf"), None);
        assert_eq!(find_file(&wam, &origin, "/private/files/a b-1.pdf"), Some(vec!["admin".to_owned()]));
        let origin = reqwest::Url::parse("http://maps.test/main.wam").unwrap();
        assert_eq!(find_file(&wam, &origin, "/private/files/c.pdf"), Some(vec![]));
        assert_eq!(find_file(&wam, &origin, "/private/files/x.pdf"), None);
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
            &Method::GET,
            &HeaderMap::new(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert_eq!(resp.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()), Some("no-store"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
