//! Express-compatible request decoding for pusher routes and map storage.
use axum::body::{Body, Bytes};
use axum::extract::{FromRequest, Request};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

const PUSHER_BODY_LIMIT: usize = 100 * 1024;
const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";

pub(crate) struct Posted(pub Value);

impl<S: Send + Sync> FromRequest<S> for Posted {
    type Rejection = Response;

    async fn from_request(request: Request, _: &S) -> Result<Self, Response> {
        let (parts, body) = request.into_parts();
        read(&parts.headers, body).await.map(Posted)
    }
}

/// Express raw() removes transport compression but preserves the exact signed bytes.
pub(crate) async fn webhook_bytes(headers: &HeaderMap, body: Body) -> Result<Option<Bytes>, Response> {
    let webhook_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/webhook+json"));
    if !webhook_json {
        return Ok(None);
    }
    inflate(headers, body, PUSHER_BODY_LIMIT).await.map(Some).map_err(|e| *e)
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
    if form {
        let latin1 = match charset(headers).as_str() {
            "utf-8" => false,
            "iso-8859-1" => true,
            _ => return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response()),
        };
        let bytes = inflate(headers, body, PUSHER_BODY_LIMIT).await.map_err(|e| *e)?;
        return parse_form(&bytes, latin1).map_err(IntoResponse::into_response);
    }
    let bytes = decoded_bytes(headers, body, PUSHER_BODY_LIMIT).await.map_err(|e| *e)?;
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_slice(&bytes) {
        Ok(value @ (Value::Object(_) | Value::Array(_))) => Ok(value),
        _ => Err((StatusCode::BAD_REQUEST, "Invalid JSON body").into_response()),
    }
}

pub(crate) fn type_error(field: &str, expected: &str, value: &Value) -> String {
    let received = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    format!("Parameter {field}: Expected {expected}, received {received}")
}

fn charset(headers: &HeaderMap) -> String {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|header| header.to_str().ok())
        .and_then(|s| s.parse::<mime_guess::Mime>().ok())
        .and_then(|mime| mime.get_param("charset").map(|v| v.as_str().to_ascii_lowercase()))
        .unwrap_or_else(|| "utf-8".to_owned())
}

fn form_field(bytes: &[u8], latin1: bool) -> String {
    let raw: Vec<_> = bytes.iter().map(|&c| if c == b'+' { b' ' } else { c }).collect();
    if latin1 {
        return percent_encoding::percent_decode(&raw).map(char::from).collect();
    }
    // qs keeps the entire field when decodeURIComponent fails, including valid escapes.
    let valid = raw
        .iter()
        .enumerate()
        .all(|(i, &c)| c != b'%' || raw.get(i + 1..i + 3).is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)));
    if valid && let Ok(value) = percent_encoding::percent_decode(&raw).decode_utf8() {
        return value.into_owned();
    }
    String::from_utf8_lossy(&raw).into_owned()
}

fn parse_form(bytes: &[u8], latin1: bool) -> Result<Value, StatusCode> {
    let mut body = json!({});
    let bytes = if latin1 { bytes } else { bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes) };
    for (index, pair) in bytes.split(|&c| c == b'&').enumerate() {
        if index >= 1000 {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        if pair.is_empty() {
            continue;
        }
        let mut fields = pair.splitn(2, |&c| c == b'=');
        let key = form_field(fields.next().unwrap_or_default(), latin1);
        if key.is_empty() || key == "__proto__" {
            continue;
        }
        let field = &mut body[key];
        let next = Value::String(form_field(fields.next().unwrap_or_default(), latin1));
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
    let charset = charset(headers);
    let width = match charset.as_str() {
        "utf-8" => 1,
        "utf-16" | "utf-16le" | "utf-16be" => 2,
        "utf-32" | "utf-32le" | "utf-32be" => 4,
        _ => return Err(Box::new(StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response())),
    };
    let body = inflate(headers, body, limit).await?;
    let bytes = if width == 1 {
        body
    } else {
        // Large maps must not hold the async worker while transcoding.
        tokio::task::spawn_blocking(move || wide_json(&body, width, &charset))
            .await
            .map_err(|_| Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response()))?
            .ok_or_else(|| Box::new((StatusCode::BAD_REQUEST, "Invalid Unicode body").into_response()))?
    };
    Ok(if bytes.starts_with(UTF8_BOM) { bytes.slice(UTF8_BOM.len()..) } else { bytes })
}

fn wide_json(body: &[u8], width: usize, charset: &str) -> Option<Bytes> {
    if !body.len().is_multiple_of(width) {
        return None;
    }
    // Without an explicit byte order, use the BOM or the first ASCII JSON delimiter.
    let big_endian = charset.ends_with("be")
        || (!charset.ends_with("le") && (body.starts_with(&[0xfe, 0xff]) || body.first() == Some(&0)));
    let text = if width == 2 {
        let read = if big_endian { u16::from_be_bytes } else { u16::from_le_bytes };
        let units = body.as_chunks::<2>().0.iter().copied().map(read);
        char::decode_utf16(units).collect::<Result<String, _>>().ok()?
    } else {
        let read = if big_endian { u32::from_be_bytes } else { u32::from_le_bytes };
        body.as_chunks::<4>().0.iter().copied().map(read).map(char::from_u32).collect::<Option<String>>()?
    };
    Some(Bytes::from(text))
}

pub(crate) async fn inflate(headers: &HeaderMap, body: Body, limit: usize) -> Result<Bytes, Box<Response>> {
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
