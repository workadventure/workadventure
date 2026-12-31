//! The local frontend is a trusted, read-only build, separate from writable maps.
use std::path::{Path, PathBuf};

use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tower_http::services::ServeFile;

use crate::AppState;
use crate::http::{http_date, if_range_matches};

async fn asset(root: &Path, path: &str) -> Option<PathBuf> {
    let relative = percent_encoding::percent_decode_str(path.strip_prefix('/')?).decode_utf8().ok()?;
    if relative.contains('\\') || relative.split('/').any(|part| part.is_empty() || part.starts_with('.')) {
        return None;
    }
    let file = tokio::fs::canonicalize(root.join(relative.as_ref())).await.ok()?;
    (file.starts_with(root) && file != root.join("index.html")).then_some(file)
}

pub(super) async fn serve(State(state): State<AppState>, mut request: Request) -> Result<Response, StatusCode> {
    let root = state.config.front_assets_directory.as_ref().ok_or(StatusCode::NOT_FOUND)?;
    if !state.front.is_ready() || !matches!(*request.method(), Method::GET | Method::HEAD) {
        return Err(StatusCode::NOT_FOUND);
    }
    let file = asset(root, request.uri().path()).await.ok_or(StatusCode::NOT_FOUND)?;
    let meta = tokio::fs::metadata(&file).await.map_err(|_| StatusCode::NOT_FOUND)?;
    if !meta.is_file() {
        return Err(StatusCode::NOT_FOUND);
    }
    let lifetime = match request.uri().path().split('/').nth(1) {
        Some("assets") => "public, max-age=31536000, immutable",
        Some("static" | "resources" | "collections") => "public, max-age=86400",
        _ => "public, max-age=3600",
    };
    let modified = meta.modified().ok();
    let timestamp = modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    let tag = format!("\"{:x}-{:x}\"", meta.len(), timestamp.as_nanos());
    let fresh = request
        .headers()
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .any(|v| v == "*" || v.strip_prefix("W/").unwrap_or(v) == tag);
    if request.headers().contains_key(header::IF_NONE_MATCH) {
        request.headers_mut().remove(header::IF_MODIFIED_SINCE);
    }
    let mut response = if fresh {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        if request.headers().contains_key(header::IF_RANGE) && request.headers().contains_key(header::RANGE) {
            // Local ETags are weak, so only an exact Last-Modified date can authorize a partial response.
            let date = modified.map(Into::into).as_ref().and_then(http_date);
            if !if_range_matches(request.headers(), None, date.as_ref()) {
                request.headers_mut().remove(header::RANGE);
            }
        }
        ServeFile::new(file).try_call(request).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.into_response()
    };
    if response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED {
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(lifetime));
        response.headers_mut().insert(header::ETAG, format!("W/{tag}").parse().expect("hex ETag"));
    }
    Ok(response)
}
