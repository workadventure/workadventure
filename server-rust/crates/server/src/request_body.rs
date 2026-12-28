//! Express-compatible request decoding for pusher routes and map storage.
use axum::body::{Body, Bytes};
use axum::extract::{FromRequest, Request};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

pub(crate) struct Posted(pub Value);

impl<S: Send + Sync> FromRequest<S> for Posted {
    type Rejection = Response;

    async fn from_request(request: Request, _: &S) -> Result<Self, Response> {
        let (parts, body) = request.into_parts();
        read(&parts.headers, body).await.map(Posted)
    }
}

/// The pusher installs express.json() and express.urlencoded() with their default limits.
/// Signed LiveKit webhooks keep their own raw body extractor.
pub(crate) async fn read(headers: &HeaderMap, body: Body) -> Result<Value, Response> {
    let media = headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.split(';').next())
        .unwrap_or_default()
        .trim();
    let form = media.eq_ignore_ascii_case("application/x-www-form-urlencoded");
    if !form && !media.eq_ignore_ascii_case("application/json") {
        return Ok(Value::Null);
    }
    let bytes = decoded_bytes(headers, body, 100 * 1024).await.map_err(|e| *e)?;
    if form {
        return parse_form(&bytes).map_err(IntoResponse::into_response);
    }
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_slice(&bytes) {
        Ok(value @ (Value::Object(_) | Value::Array(_))) => Ok(value),
        _ => Err((StatusCode::BAD_REQUEST, "Invalid JSON body").into_response()),
    }
}

fn parse_form(bytes: &[u8]) -> Result<Value, StatusCode> {
    let mut body = json!({});
    for (index, (key, value)) in form_urlencoded::parse(bytes).enumerate() {
        if index >= 1000 {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let field = &mut body[key.as_ref()];
        let next = Value::String(value.into_owned());
        match field {
            Value::Null => *field = next,
            Value::Array(items) => items.push(next),
            _ => *field = Value::Array(vec![field.take(), next]),
        }
    }
    Ok(body)
}

fn too_large() -> Box<Response> {
    Box::new((StatusCode::PAYLOAD_TOO_LARGE, "request entity too large").into_response())
}

pub(crate) async fn json_bytes(request: Request, limit: usize) -> Result<Bytes, Box<Response>> {
    let (parts, body) = request.into_parts();
    decoded_bytes(&parts.headers, body, limit).await
}

async fn decoded_bytes(headers: &HeaderMap, body: Body, limit: usize) -> Result<Bytes, Box<Response>> {
    let body = inflate(headers, body, limit).await?;
    // body-parser removes one leading UTF-8 BOM after enforcing the decoded byte limit.
    const BOM: &[u8] = b"\xef\xbb\xbf";
    Ok(if body.starts_with(BOM) { body.slice(BOM.len()..) } else { body })
}

async fn inflate(headers: &HeaderMap, body: Body, limit: usize) -> Result<Bytes, Box<Response>> {
    use std::io::Read;

    let mut encodings = headers.get_all(header::CONTENT_ENCODING).iter();
    let encoding = encodings.next().map_or("identity", |v| v.to_str().unwrap_or_default()).trim().to_ascii_lowercase();
    if encodings.next().is_some() || !matches!(encoding.as_str(), "identity" | "gzip" | "deflate" | "br") {
        return Err(Box::new((StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported content encoding").into_response()));
    }
    // Bound both the wire buffer (including compression overhead) and the decoded document.
    let wire_limit = if encoding == "identity" { limit } else { limit.saturating_add(64 * 1024) };
    let body = axum::body::to_bytes(body, wire_limit).await.map_err(|_| too_large())?;
    if encoding == "identity" {
        return Ok(body);
    }
    tokio::task::spawn_blocking(move || {
        let decoder: Box<dyn Read + '_> = match encoding.as_str() {
            "gzip" => Box::new(flate2::read::MultiGzDecoder::new(body.as_ref())),
            "deflate" => Box::new(flate2::read::ZlibDecoder::new(body.as_ref())),
            "br" => Box::new(brotli::Decompressor::new(body.as_ref(), 4096)),
            _ => unreachable!(),
        };
        let mut decoded = Vec::new();
        decoder
            .take(limit.saturating_add(1) as u64)
            .read_to_end(&mut decoded)
            .map_err(|_| Box::new((StatusCode::BAD_REQUEST, "Invalid compressed body").into_response()))?;
        if decoded.len() > limit {
            return Err(too_large());
        }
        Ok(decoded.into())
    })
    .await
    .map_err(|_| Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response()))?
}
