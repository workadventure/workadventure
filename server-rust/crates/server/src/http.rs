//! Plain HTTP routes: health and metrics.

use aws_sdk_s3::primitives::{DateTime, DateTimeFormat};
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::AppState;
use crate::metrics;

/// Forwarding headers list the public hop first, followed by internal proxies.
pub(crate) fn first_hop<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()?.split(',').next().map(str::trim).filter(|value| !value.is_empty())
}

pub(crate) fn http_date(time: &DateTime) -> Option<HeaderValue> {
    let date = DateTime::from_secs(time.secs()).fmt(DateTimeFormat::HttpDate).ok()?;
    HeaderValue::from_str(&date).ok()
}

/// If-Range requires a strong ETag or the exact Last-Modified date.
pub(crate) fn if_range_matches(
    headers: &HeaderMap,
    etag: Option<&HeaderValue>,
    modified: Option<&HeaderValue>,
) -> bool {
    let mut validators = headers.get_all(header::IF_RANGE).iter();
    let Some(value) = validators.next() else { return true };
    let strong = value.as_bytes().starts_with(b"\"") && Some(value) == etag;
    validators.next().is_none() && (strong || Some(value) == modified)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/ping", get(|| async { "pong" }))
        .route("/ping-backs", get(ping_backs))
        .route("/ping-back", get(ping_backs))
        .route("/ready", get(ready))
        .route("/api-version", get(api_version))
        .route("/metrics", get(main_port_metrics))
}

/// The router of PROMETHEUS_PORT, when it is set.
pub fn prometheus_routes() -> Router<AppState> {
    Router::new().route("/metrics", get(prometheus_port_metrics))
}

// The room backend shares this process. Its probe is independent of the front template.
// Keep both the pusher's live path and the singular spelling in its OpenAPI document.
async fn ping_backs(State(state): State<AppState>) -> Response {
    if *state.shutdown.borrow() { intentional_not_ready("ko") } else { "pong".into_response() }
}

async fn ready(State(state): State<AppState>) -> Response {
    if state.is_ready() { "ready".into_response() } else { intentional_not_ready("not ready") }
}

/// The protocol hash (apiVersionHash) the front must match: the SaaS pipeline checks it against the front.
async fn api_version(State(state): State<AppState>) -> Response {
    match state.front.api_version() {
        Some(v) => v.into_response(),
        None => intentional_not_ready("unknown until the front template is loaded"),
    }
}

fn intentional_not_ready(body: &'static str) -> Response {
    let mut response = (StatusCode::SERVICE_UNAVAILABLE, body).into_response();
    response.extensions_mut().insert(crate::observability::IntentionalNotReady);
    response
}

async fn main_port_metrics(State(state): State<AppState>, headers: HeaderMap) -> Response {
    // Same rule as the pusher: on the public port, metrics need either a dedicated port or a token.
    if state.config.prometheus_port == 0 && state.config.prometheus_token.is_none() {
        return (StatusCode::NOT_IMPLEMENTED, "Prometheus endpoint is disabled.").into_response();
    }
    serve_metrics(&state, &headers)
}

async fn prometheus_port_metrics(State(state): State<AppState>, headers: HeaderMap) -> Response {
    serve_metrics(&state, &headers)
}

fn serve_metrics(state: &AppState, headers: &HeaderMap) -> Response {
    if let Some(token) = &state.config.prometheus_token {
        let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
            return (StatusCode::UNAUTHORIZED, "Undefined authorization header").into_response();
        };
        let Some(sent) = auth.strip_prefix("Bearer ") else {
            return (StatusCode::UNAUTHORIZED, "Authorization header should start with \"Bearer\"").into_response();
        };
        if sent != token {
            return (StatusCode::UNAUTHORIZED, "Incorrect authorization header sent.").into_response();
        }
    }
    let (content_type, body) = metrics::render();
    ([(header::CONTENT_TYPE, content_type)], body).into_response()
}

/// An omitted origin disables CORS. Only an explicit wildcard reflects the caller.
pub async fn cors(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let allowed = state.config.allowed_cors_origin.as_str();
    let options = request.method() == Method::OPTIONS;
    if allowed.is_empty() {
        let response = next.run(request).await;
        // Express answers OPTIONS on a known route with its supported methods.
        if options
            && response.status() == StatusCode::METHOD_NOT_ALLOWED
            && let Some(methods) = response.headers().get(header::ALLOW)
            && let Ok(text) = methods.to_str()
        {
            return ([(header::ALLOW, methods.clone())], text.to_owned()).into_response();
        }
        return response;
    }
    let origin = if allowed == "*" {
        request.headers().get(header::ORIGIN).cloned()
    } else {
        HeaderValue::from_str(allowed).ok()
    };
    let mut response = if options { StatusCode::NO_CONTENT.into_response() } else { next.run(request).await };
    let h = response.headers_mut();
    if let Some(origin) = origin {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    }
    h.append(header::VARY, HeaderValue::from_static("Origin"));
    h.insert(header::ACCESS_CONTROL_ALLOW_CREDENTIALS, HeaderValue::from_static("true"));
    if options {
        h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET,POST,OPTIONS,PUT,PATCH,DELETE"));
        h.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(
                "Content-Type,Authorization,Origin,X-Requested-With,Accept,Pragma,Cache-Control,baggage,sentry-trace",
            ),
        );
    }
    response
}
