//! The OpenAPI documentation (ENABLE_OPENAPI_ENDPOINT): the pusher's documents, generated from its sources by
//! tools/gen-openapi.sh and embedded alongside the pusher's Swagger UI distribution.

use axum::body::Bytes;
use std::io::Read;

use axum::Router;
use axum::extract::State;
use axum::http::header;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;

use crate::AppState;

const PUSHER: &str = include_str!("../openapi/pusher.json");
const ADMIN: &str = include_str!("../openapi/admin.json");
// Inflate once when the documentation routes are enabled. Clients need no Brotli support.
fn unpack(data: &[u8]) -> Bytes {
    let mut bytes = Vec::new();
    brotli::Decompressor::new(data, 4096).read_to_end(&mut bytes).expect("embedded Swagger UI asset");
    bytes.into()
}

pub fn routes(state: &AppState) -> Router<AppState> {
    if !state.config.enable_openapi_endpoint {
        return Router::new();
    }
    let mut router = Router::new()
        .route("/openapi/pusher", get(|| async { json(PUSHER.to_owned()) }))
        .route("/openapi/admin", get(admin))
        .route("/swagger-ui", get(|| async { axum::response::Redirect::permanent("/swagger-ui/") }))
        .route("/swagger-ui/", get(ui))
        .route("/swagger-ui/index.html", get(ui));
    macro_rules! asset {
        (@route $name:literal, $mime:literal, $bytes:expr) => {{
            let bytes: Bytes = $bytes;
            router = router.route(concat!("/swagger-ui/", $name), get(move || async move {
                ([(header::CONTENT_TYPE, $mime)], bytes)
            }));
        }};
        ($name:literal, $mime:literal) => {
            asset!(@route $name, $mime, Bytes::from_static(include_bytes!(concat!("../openapi/ui/", $name))))
        };
        ($name:literal, $mime:literal, compressed) => {
            asset!(@route $name, $mime, unpack(include_bytes!(concat!("../openapi/ui/", $name, ".br"))))
        };
    }
    asset!("swagger-ui-bundle.js", "text/javascript", compressed);
    asset!("swagger-ui-standalone-preset.js", "text/javascript", compressed);
    asset!("swagger-ui.css", "text/css", compressed);
    asset!("index.css", "text/css");
    asset!("favicon-16x16.png", "image/png");
    asset!("favicon-32x32.png", "image/png");
    asset!("oauth2-redirect.html", "text/html");
    asset!("oauth2-redirect.js", "text/javascript");
    asset!("swagger-ui-bundle.js.LICENSE.txt", "text/plain");
    asset!("swagger-ui-standalone-preset.js.LICENSE.txt", "text/plain");
    asset!("LICENSE", "text/plain");
    asset!("NOTICE", "text/plain");
    router
}

fn json(body: String) -> Response {
    ([(header::CONTENT_TYPE, "application/json; charset=utf-8")], body).into_response()
}

/// Swagger 2 uses the public Admin address. Relative components inherit the browser's origin.
async fn admin(State(state): State<AppState>) -> Response {
    let Some(admin_url) = state.config.admin_url.as_deref() else {
        return json(ADMIN.to_owned());
    };
    let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(ADMIN) else { return json(ADMIN.to_owned()) };
    let base = reqwest::Url::parse("http://localhost").unwrap();
    let Ok(url) = base.join(admin_url) else { return json(ADMIN.to_owned()) };
    if !matches!(url.scheme(), "http" | "https") {
        return json(ADMIN.to_owned());
    }
    if !admin_url.starts_with('/') || admin_url.starts_with("//") {
        let mut host = url.host_str().unwrap_or_default().to_owned();
        if let Some(port) = url.port() {
            host.push_str(&format!(":{port}"));
        }
        doc["host"] = host.into();
    }
    if !admin_url.starts_with('/') {
        doc["schemes"] = serde_json::json!([url.scheme()]);
    }
    let path = url.path().trim_end_matches('/');
    if !path.is_empty() {
        doc["basePath"] = path.into();
    }
    json(doc.to_string())
}

async fn ui() -> Html<String> {
    let urls = r#"[{"url":"/openapi/pusher","name":"Front -> Pusher <- Admin"},{"url":"/openapi/admin","name":"Pusher -> Admin"}]"#;
    Html(format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<title>Swagger UI</title>
<link rel="stylesheet" href="./swagger-ui.css">
<link rel="stylesheet" href="./index.css">
<link rel="icon" type="image/png" href="./favicon-16x16.png" sizes="16x16">
<link rel="icon" type="image/png" href="./favicon-32x32.png" sizes="32x32">
</head>
<body>
<div id="swagger-ui"></div>
<script src="./swagger-ui-bundle.js" charset="UTF-8"></script>
<script src="./swagger-ui-standalone-preset.js" charset="UTF-8"></script>
<script charset="UTF-8">window.onload = function() {{
    window.ui = SwaggerUIBundle({{
        urls: {urls}, "urls.primaryName": "Pusher -> Admin",
        dom_id: '#swagger-ui',
        deepLinking: true,
        validatorUrl: null,
        presets: [SwaggerUIBundle.presets.apis, SwaggerUIStandalonePreset],
        plugins: [SwaggerUIBundle.plugins.DownloadUrl],
        layout: "StandaloneLayout"
    }});
}};</script>
</body>
</html>"#
    ))
}
