use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding {
    Brotli,
    Gzip,
    Identity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    Allowed,
    Forbidden,
}

pub fn negotiate(headers: &HeaderMap) -> Coding {
    let mut explicit_brotli = None;
    let mut explicit_gzip = None;
    let mut wildcard = None;
    for value in headers.get_all(header::ACCEPT_ENCODING) {
        let Ok(value) = value.to_str() else { continue };
        for encoding in value.split(',') {
            let mut parts = encoding.split(';');
            let name = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            let quality = quality(parts);
            match name.as_str() {
                "br" => update_quality(&mut explicit_brotli, quality),
                "gzip" | "x-gzip" => update_quality(&mut explicit_gzip, quality),
                "*" => update_quality(&mut wildcard, quality),
                _ => {}
            }
        }
    }
    let brotli_quality = explicit_brotli.or(wildcard).unwrap_or(0.0);
    let gzip_quality = explicit_gzip.or(wildcard).unwrap_or(0.0);
    if brotli_quality <= 0.0 && gzip_quality <= 0.0 {
        Coding::Identity
    } else if brotli_quality >= gzip_quality {
        Coding::Brotli
    } else {
        Coding::Gzip
    }
}

fn update_quality(current: &mut Option<f64>, candidate: f64) {
    *current = Some(current.map_or(candidate, |current| current.max(candidate)));
}

fn quality<'a>(parameters: impl Iterator<Item = &'a str>) -> f64 {
    let mut result = 1.0;
    for parameter in parameters {
        let parameter = parameter.trim();
        let (name, value) = match parameter.split_once('=') {
            Some((name, value)) => (name.trim(), value.trim()),
            None => (parameter, ""),
        };
        if name.eq_ignore_ascii_case("q") {
            result = if valid_quality(value) { value.parse::<f64>().unwrap_or(0.0).min(1.0) } else { 0.0 };
        }
    }
    result
}

fn valid_quality(value: &str) -> bool {
    let mut parts = value.split('.');
    let integer = parts.next().unwrap_or_default();
    let fraction = parts.next();
    !integer.is_empty()
        && integer.bytes().all(|byte| byte.is_ascii_digit())
        && fraction.is_none_or(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        && parts.next().is_none()
}

pub fn send_document(request_headers: &HeaderMap, body: String, compression: Compression) -> Response {
    let plain = body.into_bytes();
    let selected = match compression {
        Compression::Allowed => negotiate(request_headers),
        Compression::Forbidden => Coding::Identity,
    };
    let (payload, coding) = if selected == Coding::Identity {
        (plain, Coding::Identity)
    } else if let Some(encoded) = encode(selected, &plain).filter(|encoded| encoded.len() < plain.len()) {
        (encoded, selected)
    } else {
        (plain, Coding::Identity)
    };

    let mut response = Response::new(Body::from(payload));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    response.headers_mut().insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    match coding {
        Coding::Brotli => {
            response.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
        }
        Coding::Gzip => {
            response.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        }
        Coding::Identity => {}
    }
    response
}

fn encode(coding: Coding, body: &[u8]) -> Option<Vec<u8>> {
    match coding {
        Coding::Identity => Some(body.to_vec()),
        Coding::Gzip => {
            let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(6));
            encoder.write_all(body).ok()?;
            encoder.finish().ok()
        }
        Coding::Brotli => {
            let mut bytes = Vec::new();
            let parameters = brotli::enc::BrotliEncoderParams {
                quality: 4,
                mode: brotli::enc::backward_references::BrotliEncoderMode::BROTLI_MODE_TEXT,
                size_hint: body.len(),
                ..brotli::enc::BrotliEncoderParams::default()
            };
            let mut encoder = brotli::CompressorWriter::with_params(&mut bytes, 4096, &parameters);
            encoder.write_all(body).ok()?;
            drop(encoder);
            Some(bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Coding, Compression, negotiate, send_document};
    use axum::body::to_bytes;
    use axum::http::{HeaderMap, HeaderValue, header};
    use std::io::Read;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn negotiation_respects_quality_clamping_invalid_values_and_brotli_ties() {
        for (value, expected) in [
            ("br, gzip", Coding::Brotli),
            ("gzip;q=0.8, br;q=0.8", Coding::Brotli),
            ("gzip;q=2", Coding::Gzip),
            ("gzip;q=.5", Coding::Identity),
            ("gzip;q=1.", Coding::Identity),
            ("br;q=invalid, gzip;q=0", Coding::Identity),
            ("br;q=0", Coding::Identity),
        ] {
            assert_eq!(negotiate(&headers(value)), expected, "Accept-Encoding: {value}");
        }
    }

    #[test]
    fn explicit_codings_override_wildcards_and_x_gzip_aliases_gzip() {
        assert_eq!(negotiate(&headers("br;q=0, *;q=1")), Coding::Gzip);
        assert_eq!(negotiate(&headers("*;q=1, gzip;q=0")), Coding::Brotli);
        assert_eq!(negotiate(&headers("x-gzip;q=0.7")), Coding::Gzip);
    }

    #[test]
    fn repeated_header_values_and_case_and_spaces_are_parsed() {
        let mut headers = HeaderMap::new();
        headers.append(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip;q=0.3"));
        headers.append(header::ACCEPT_ENCODING, HeaderValue::from_static("Br; Q = 0.9"));
        assert_eq!(negotiate(&headers), Coding::Brotli);
    }

    #[tokio::test]
    async fn document_adapter_compresses_gzip_and_sets_cache_headers() {
        let body = "<html><p>repeat this compressible document </p></html>".repeat(100);
        let response = send_document(&headers("gzip"), body.clone(), Compression::Allowed);
        assert_eq!(response.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html; charset=utf-8");
        let compressed = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let mut decoder = flate2::read::GzDecoder::new(compressed.as_ref());
        let mut decoded = String::new();
        decoder.read_to_string(&mut decoded).unwrap();
        assert_eq!(decoded, body);
    }

    #[tokio::test]
    async fn document_adapter_compresses_brotli() {
        let body = "<html><p>repeat this compressible document </p></html>".repeat(100);
        let response = send_document(&headers("br"), body.clone(), Compression::Allowed);
        assert_eq!(response.headers()[header::CONTENT_ENCODING], "br");
        let compressed = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let mut decoder = brotli::Decompressor::new(compressed.as_ref(), 4096);
        let mut decoded = String::new();
        decoder.read_to_string(&mut decoded).unwrap();
        assert_eq!(decoded, body);
    }

    #[tokio::test]
    async fn forbidden_and_non_smaller_documents_use_identity_encoding() {
        let forbidden = send_document(&headers("br, gzip"), "identity body".into(), Compression::Forbidden);
        assert!(forbidden.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(to_bytes(forbidden.into_body(), usize::MAX).await.unwrap(), "identity body");

        let short = send_document(&headers("gzip"), "x".into(), Compression::Allowed);
        assert!(short.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(to_bytes(short.into_body(), usize::MAX).await.unwrap(), "x");
    }

    #[test]
    fn no_accepted_coding_falls_back_to_identity_and_always_varies() {
        let response = send_document(&HeaderMap::new(), "identity".into(), Compression::Allowed);
        assert!(response.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(response.headers()[header::VARY], "Accept-Encoding");
    }
}
