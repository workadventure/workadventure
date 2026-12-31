use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;

use super::{bearer, domain_folder, files, request_domain, upload, validate};
use crate::AppState;
use crate::error::ErrorReport;

/// MapListService sends one update per cache regeneration, or a map path for a WAM PUT/PATCH.
pub(crate) fn web_hook(state: &AppState, domain: &str, map: Option<&str>) {
    send_map_update(state, domain, map, false);
}

pub(super) fn send_map_update(state: &AppState, domain: &str, map: Option<&str>, initial: bool) {
    let env = |k: &str| state.config.raw.get(k).filter(|v| !v.is_empty()).cloned();
    let Some(url) = env("WEB_HOOK_URL") else { return };
    if matches!(env("ENABLE_WEB_HOOK").as_deref(), Some("false" | "0")) {
        return;
    }
    let directory = if state.config.use_domain_name_in_path {
        let Some(folder) = domain_folder(domain) else { return };
        folder
    } else {
        String::new()
    };
    let first = state.storage.announced_lists.insert(directory);
    if initial && !first {
        return;
    }
    let mut body = serde_json::json!({"domain": domain, "action": "update"});
    if let Some(path) = map {
        let relative = if state.config.use_domain_name_in_path {
            path.split_once('/').map_or(path, |(_, file)| file)
        } else {
            path
        };
        body["mapPath"] = relative.into();
    }
    let mut request = state.http.post(url).json(&body).timeout(std::time::Duration::from_secs(10));
    if let Some(token) = env("WEB_HOOK_API_TOKEN") {
        request = request.header(header::AUTHORIZATION, token);
    }
    let observability = state.observability.clone();
    state.storage.spawn_write(async move {
        if let Err(e) = crate::admin_api::send_for_headers(request).await.and_then(reqwest::Response::error_for_status)
        {
            let message = match e.status() {
                Some(status) => format!("Map update webhook returned HTTP {}", status.as_u16()),
                None => "Map update webhook request failed".to_owned(),
            };
            tracing::error!(error = %e.without_url(), "the map-storage web hook failed");
            observability.capture_map_error(ErrorReport::new("WebhookError", message, "map-storage.webhook"));
        }
    });
}

async fn ping(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    if let Some(objects) = &state.storage.objects
        && !objects.health().await
    {
        return (StatusCode::SERVICE_UNAVAILABLE, "S3 unreachable").into_response();
    }
    "pong".into_response()
}

async fn live(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    if let Some(objects) = &state.storage.objects
        && !objects.live().await
    {
        return (StatusCode::SERVICE_UNAVAILABLE, "S3 connection pool wedged").into_response();
    }
    "ok".into_response()
}

async fn observe_map_request(
    axum::extract::State(telemetry): axum::extract::State<Arc<crate::observability::Observability>>,
    request: Request,
    next: Next,
) -> Response {
    if matches!(request.uri().path(), "/ping" | "/health/live") {
        return next.run(request).await;
    }
    let transaction = crate::observability::MapTransaction::start(&request, telemetry.map_trace_rate);
    let response = next.run(request).await;
    if let Some(transaction) = transaction {
        telemetry.capture_map_transaction(transaction.finish(response.status()));
    }
    if response.status().is_server_error() {
        telemetry.capture_map_error(ErrorReport::new(
            "HttpError",
            format!("HTTP {} response", response.status().as_u16()),
            "map-storage.http",
        ));
    }
    response
}

pub fn router(state: AppState) -> Router {
    let router: Router<AppState> = Router::new()
        .route("/upload", post(upload::upload))
        .route("/download", get(upload::download))
        .route("/validate", get(validate::handle))
        .route("/move", post(files::move_file))
        .route("/copy", post(files::copy_file))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth))
        .route("/ping", get(ping))
        .route("/health/live", get(live))
        .route("/upload-endpoint", get(files::upload_endpoint))
        .route("/maps", get(files::maps))
        .route("/private/files/{*path}", get(files::private_file))
        .method_not_allowed_fallback(files::any)
        .fallback(files::any)
        // Allow form headers and the directory field in addition to the file itself.
        .layer(DefaultBodyLimit::max(state.config.max_uncompressed_size.saturating_add(1024 * 1024)))
        .layer(middleware::from_fn(cors));
    let router = if state.observability.captures_map_errors() {
        router.layer(middleware::from_fn_with_state(state.observability.clone(), observe_map_request))
    } else {
        router
    };
    // PATH_PREFIX: like the TS map-storage, the proxy normally strips it (Traefik, single-domain ingress); a proxy that
    // forwards it as is still reaches the same routes.
    let prefix = state.config.map_storage_prefix.clone();
    let router = if prefix.is_empty() || prefix == "/" { router } else { router.clone().nest(&prefix, router) };
    router.with_state(state)
}

/// `cors()` with its defaults, and `nosniff` everywhere.
async fn cors(request: Request, next: Next) -> Response {
    let preflight = (request.method() == Method::OPTIONS)
        .then(|| request.headers().get(header::ACCESS_CONTROL_REQUEST_HEADERS).cloned());
    let mut response = match preflight {
        Some(asked) => {
            let mut r = StatusCode::NO_CONTENT.into_response();
            let h = r.headers_mut();
            h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET,HEAD,PUT,PATCH,POST,DELETE"));
            if let Some(asked) = asked {
                h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, asked);
            }
            r
        }
        None => next.run(request).await,
    };
    let h = response.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

async fn require_auth(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(refused) = unauthorized(&state, &request).await {
        return refused;
    }
    next.run(request).await
}

// OriginalUri keeps the path prefix and the raw query that the client signed.
pub(super) fn unauthorized<'a>(
    state: &'a AppState,
    request: &'a Request,
) -> impl Future<Output = Option<Response>> + 'a {
    let uri = request.extensions().get::<axum::extract::OriginalUri>().map_or(request.uri(), |original| &original.0);
    let target = uri.path_and_query().map_or("/", |path| path.as_str());
    authenticate(state, request.headers(), request.method(), target)
}

async fn authenticate(state: &AppState, headers: &HeaderMap, method: &Method, target: &str) -> Option<Response> {
    let auth = headers.get(header::AUTHORIZATION).and_then(|v| std::str::from_utf8(v.as_bytes()).ok()).unwrap_or("");
    let schemes = &state.config.map_auth;
    if let Some((user, password)) = &schemes.digest
        && state.storage.challenges.verify(auth, method.as_str(), target, user, password)
    {
        return None;
    }
    let (scheme, credentials) = auth.split_once(' ').unwrap_or_default();
    let token = credentials.trim();
    if let Some(expected) = &schemes.basic
        && scheme.eq_ignore_ascii_case("Basic")
        && base64::engine::general_purpose::STANDARD.decode(token).is_ok_and(|decoded| &decoded == expected)
    {
        return None;
    }
    if let Some(bearer) = &schemes.bearer
        && scheme.eq_ignore_ascii_case("Bearer")
        && !token.is_empty()
    {
        if bearer.token.as_deref() == Some(token) {
            return None;
        }
        // A26: another bearer may be one the admin knows, for this domain.
        if let Some(validator) = &bearer.validator
            && bearer::authorized(state, validator, request_domain(headers), token).await
        {
            return None;
        }
    }
    let mut response = (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    let headers = response.headers_mut();
    if schemes.digest.is_some() {
        headers.append(header::WWW_AUTHENTICATE, state.storage.challenges.issue());
    }
    if schemes.basic.is_some() {
        headers.append(header::WWW_AUTHENTICATE, HeaderValue::from_static(r#"Basic realm="Users""#));
    }
    if schemes.bearer.is_some() {
        headers.append(header::WWW_AUTHENTICATE, HeaderValue::from_static(r#"Bearer realm="Users""#));
    }
    Some(response)
}
