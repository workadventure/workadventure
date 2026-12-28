use axum::body::Body;
use axum::extract::{RawQuery, Request, State};
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::AppState;
use crate::html::escape_html;
use crate::url::http_host_of;

use super::{ScalarQuery, query_pairs};

/// `GET /local-script?script=<url>`: the page that runs a map script served from a *.localhost host (an
/// iframe needs a real origin for it, see IframeListener).
pub(super) async fn local_script(RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let script = query.required("script");
    if query.finish().is_err() {
        return (StatusCode::BAD_REQUEST, "Invalid query parameters").into_response();
    }
    let Some((scheme, _)) = script.split_once("://") else {
        return (StatusCode::BAD_REQUEST, "Invalid query parameters").into_response();
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return (StatusCode::BAD_REQUEST, "Script URL must use http or https").into_response();
    }
    let Some(host) = http_host_of(script) else {
        return (StatusCode::BAD_REQUEST, "Invalid query parameters").into_response();
    };
    let host = host.to_ascii_lowercase();
    if host != "localhost" && !host.ends_with(".localhost") {
        return (
            StatusCode::BAD_REQUEST,
            "Script URL must be from localhost or *.localhost domain for security reasons",
        )
            .into_response();
    }
    let escaped = escape_html(script);
    let html = format!(
        "<!DOCTYPE html>\n<html>\n  <head>\n    <script src=\"/iframe_api.js\"></script>\n    <script type=\"module\" src=\"{escaped}\"></script>\n  </head>\n  <body>\n  </body>\n</html>"
    );
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response()
}

/// Static files of the front container (AssetsProxy).
pub(super) async fn proxy(State(state): State<AppState>, request: Request) -> Response {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(internal) = &state.config.assets_internal_url else {
        return super::local::serve(State(state), request).await.into_response();
    };
    let path = request.uri().path_and_query().map_or("/", |p| p.as_str());
    let mut upstream = state.http.request(request.method().clone(), format!("{internal}{path}"));
    for h in [header::IF_NONE_MATCH, header::IF_MODIFIED_SINCE, header::RANGE, header::IF_RANGE] {
        if let Some(v) = request.headers().get(&h) {
            upstream = upstream.header(h, v);
        }
    }
    let Ok(response) = upstream.send().await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut builder = Response::builder().status(response.status());
    for h in [
        header::CONTENT_TYPE,
        header::CACHE_CONTROL,
        header::ETAG,
        header::LAST_MODIFIED,
        header::EXPIRES,
        header::ACCEPT_RANGES,
        header::CONTENT_RANGE,
    ] {
        if let Some(v) = response.headers().get(&h) {
            builder = builder.header(h, v.clone());
        }
    }
    builder
        .body(Body::from_stream(response.bytes_stream()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
