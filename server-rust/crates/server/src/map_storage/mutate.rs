use std::path::Path;

use axum::extract::{FromRequest, Multipart, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use wa_core::wam::Wam;

use super::files::authorized_rel_path;
use crate::map_storage::{MAX_UPLOAD, MapChange, notify, unauthorized, validation_error, write_atomic};
use crate::{AppState, json_patch};

/// BODY_PARSER_JSON_SIZE_LIMIT, as body-parser reads it ("100mb", "1gb", "500kb", or bytes); 100 MiB by default.
fn json_limit(state: &AppState) -> usize {
    let raw =
        state.config.raw.get("BODY_PARSER_JSON_SIZE_LIMIT").map(|v| v.trim().to_ascii_lowercase()).unwrap_or_default();
    let split = raw.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(raw.len());
    let (n, unit) = raw.split_at(split);
    let scale = match unit.trim() {
        "" | "b" => 1.0,
        "kb" => 1024.0,
        "mb" => 1024.0 * 1024.0,
        "gb" => 1024.0 * 1024.0 * 1024.0,
        _ => return 100 * 1024 * 1024,
    };
    n.parse::<f64>().map_or(100 * 1024 * 1024, |n| (n * scale) as usize)
}

/// A JSON body as `bodyParser.json` takes it: only `application/json` and `application/json-patch+json` are read
/// (anything else is an empty body), and one over the limit is a 413.
async fn json_body(state: &AppState, request: Request) -> Result<Option<Value>, Box<Response>> {
    let json = request.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| {
        let t = v.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        t == "application/json" || t == "application/json-patch+json"
    });
    if !json {
        return Ok(None);
    }
    let body = axum::body::to_bytes(request.into_body(), json_limit(state))
        .await
        .map_err(|_| Box::new((StatusCode::PAYLOAD_TOO_LARGE, "request entity too large").into_response()))?;
    // Strict, as body-parser: an object or an array.
    match serde_json::from_slice::<Value>(&body) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => Ok(Some(v)),
        _ => Err(Box::new((StatusCode::BAD_REQUEST, "Invalid JSON body").into_response())),
    }
}

async fn extract_upload_bytes(state: &AppState, request: Request) -> Result<Vec<u8>, Box<Response>> {
    let multipart = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("multipart/form-data"));
    if multipart {
        let Ok(mut form) = Multipart::from_request(request, state).await else {
            return Err(Box::new((StatusCode::BAD_REQUEST, "Invalid multipart body").into_response()));
        };
        let mut file = None;
        while let Ok(Some(field)) = form.next_field().await {
            if field.name() == Some("file") {
                file = field.bytes().await.ok();
            }
        }
        let Some(file) = file else {
            let refusal = validation_error("request", "No file was uploaded", "");
            return Err(Box::new((StatusCode::BAD_REQUEST, axum::Json(refusal)).into_response()));
        };
        Ok(file.to_vec())
    } else {
        axum::body::to_bytes(request.into_body(), MAX_UPLOAD)
            .await
            .map(|b| b.to_vec())
            .map_err(|e| Box::new((StatusCode::BAD_REQUEST, e.to_string()).into_response()))
    }
}

fn invalid_wam(details: &str) -> Response {
    (StatusCode::BAD_REQUEST, axum::Json(validation_error("map", "Invalid WAM file format.", details))).into_response()
}

/// `PUT /<path>`: a multipart `file`, or the raw body. A WAM must be valid; its rooms reload.
pub(super) async fn put(state: AppState, path: String, request: Request) -> Response {
    if let Err(refused) = authorized_rel_path(&state, request.headers(), &path).await {
        return *refused;
    }
    let bytes = match extract_upload_bytes(&state, request).await {
        Ok(bytes) => bytes,
        Err(refused) => return *refused,
    };
    let wam = path.ends_with(".wam");
    if wam && let Err(details) = Wam::parse(&bytes).ok_or("Not a JSON object".to_owned()).and_then(|w| w.check()) {
        return invalid_wam(&details);
    }
    let rel = path.clone();
    let written = state
        .storage
        .change(&[path.as_str()], move |root| match crate::map_storage::resolve(root, &rel) {
            Some(full) => write_atomic(&full, &bytes),
            None => Err(std::io::ErrorKind::InvalidInput.into()),
        })
        .await;
    if let Err(e) = written {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    if wam {
        notify(&state, MapChange::Replaced(path)).await;
    }
    "File successfully uploaded.".into_response()
}

/// `PATCH <path>.wam`: a JSON Patch applied to the (migrated) WAM, which must stay valid.
pub(super) async fn patch(state: AppState, path: String, request: Request) -> Response {
    if let Some(refused) = unauthorized(&state, request.headers()).await {
        return refused;
    }
    if !path.ends_with(".wam") || path.contains("..") {
        return (
            StatusCode::NOT_FOUND,
            [(header::CACHE_CONTROL, axum::http::HeaderValue::from_static("no-store"))],
            format!("Cannot PATCH {path}"),
        )
            .into_response();
    }
    let body = match json_body(&state, request).await {
        Ok(body) => body,
        Err(refused) => return *refused,
    };
    let Some(Value::Array(ops)) = body else {
        let refusal = json!({"patch": "Invalid patch: expected an array of operations"});
        return (StatusCode::BAD_REQUEST, axum::Json(refusal)).into_response();
    };
    let rel = path.clone();
    let patched = state
        .storage
        .change_if(
            &[path.as_str()],
            move |root| -> Result<(), Box<Response>> {
                let Some(full) = crate::map_storage::resolve(root, &rel) else {
                    return Err(Box::new((StatusCode::INTERNAL_SERVER_ERROR, "File not found").into_response()));
                };
                let current = match std::fs::read(&full) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        if error.kind() != std::io::ErrorKind::NotFound {
                            tracing::warn!(%rel, error = %error, "could not read a storage file");
                        }
                        return Err(Box::new((StatusCode::INTERNAL_SERVER_ERROR, "File not found").into_response()));
                    }
                };
                let Some(wam) = Wam::parse(&current) else {
                    return Err(Box::new(invalid_wam("The stored file is not a JSON object")));
                };
                let mut doc: Value = serde_json::from_slice(&wam.to_json()).unwrap_or_default();
                for key in ["vendor", "metadata"] {
                    if doc.get(key).is_none() {
                        doc[key] = json!({});
                    }
                }
                if let Err(error) = json_patch::apply(&mut doc, &ops) {
                    return Err(Box::new(
                        (StatusCode::BAD_REQUEST, axum::Json(json!({ "patch": error }))).into_response(),
                    ));
                }
                let bytes = doc.to_string().into_bytes();
                if let Err(details) = Wam::parse(&bytes).ok_or("Not a JSON object".to_owned()).and_then(|w| w.check()) {
                    return Err(Box::new(invalid_wam(&details)));
                }
                write_atomic(&full, &bytes).map_err(|_| {
                    Box::new((StatusCode::INTERNAL_SERVER_ERROR, "Could not write the file").into_response())
                })
            },
            Result::is_ok,
        )
        .await;
    if let Err(refused) = patched {
        return *refused;
    }
    notify(&state, MapChange::Replaced(path)).await;
    axum::Json(json!({"success": true})).into_response()
}

/// `DELETE /<path>`: a file or a directory; the root is emptied, not removed. A deleted WAM's users are told.
pub(super) async fn delete(state: AppState, path: String, headers: &HeaderMap) -> Response {
    if let Err(refused) = authorized_rel_path(&state, headers, &path).await {
        return *refused;
    }
    let wam = path.ends_with(".wam");
    let stored = if wam { state.storage.read(&path).await } else { None };
    if wam && stored.is_none() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "File not found").into_response();
    }
    // The resourceUrls of its area properties are told the properties are gone (UploadController).
    let told: Vec<Value> = stored
        .and_then(|b| Wam::parse(&b))
        .map(|w| {
            w.areas()
                .iter()
                .flat_map(|a| a["properties"].as_array().cloned().unwrap_or_default())
                .filter(|p| p["resourceUrl"].as_str().is_some_and(|u| !u.is_empty()))
                .collect()
        })
        .unwrap_or_default();
    let rel = path.clone();
    let removed = state
        .storage
        .change(&[path.as_str()], move |root| -> std::io::Result<()> {
            let trimmed = rel.trim_matches('/').trim_start_matches("./");
            if trimmed.is_empty() || trimmed == "." {
                for e in std::fs::read_dir(root)?.flatten() {
                    let p = e.path();
                    if p.is_dir() { std::fs::remove_dir_all(p)? } else { std::fs::remove_file(p)? }
                }
                return Ok(());
            }
            let full = crate::map_storage::resolve(root, trimmed).ok_or(std::io::ErrorKind::InvalidInput)?;
            match std::fs::metadata(&full) {
                Ok(m) if m.is_dir() => std::fs::remove_dir_all(full),
                Ok(_) => std::fs::remove_file(full),
                Err(_) => Ok(()),
            }
        })
        .await;
    if let Err(e) = removed {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    if wam {
        notify(&state, MapChange::Deleted(path)).await;
    }
    if !told.is_empty() {
        let hooks = crate::room_actor::resource_url::ResourceUrl::new(state.clone());
        tokio::spawn(async move {
            for p in &told {
                hooks.removed(p).await;
            }
        });
    }
    StatusCode::NO_CONTENT.into_response()
}

#[derive(serde::Deserialize)]
pub(in crate::map_storage) struct SourceDestination {
    source: String,
    destination: String,
}

async fn relocate(state: AppState, headers: HeaderMap, body: axum::body::Bytes, copy: bool) -> Response {
    if let Some(refused) = unauthorized(&state, &headers).await {
        return refused;
    }
    let Ok(SourceDestination { source, destination }) = serde_json::from_slice(&body) else {
        return (StatusCode::BAD_REQUEST, "Invalid request :source and destination are required").into_response();
    };
    if source.contains("..") || destination.contains("..") {
        return (StatusCode::BAD_REQUEST, "Invalid directory").into_response();
    }
    let dir = match crate::map_storage::domain_dir(&state, &headers, true) {
        Some(dir) => dir,
        None => return crate::map_storage::invalid_domain(),
    };
    let (source, destination) =
        (format!("{dir}{}", source.trim_start_matches('/')), format!("{dir}{}", destination.trim_start_matches('/')));
    let prefixes = if copy { vec![destination.clone()] } else { vec![source.clone(), destination.clone()] };
    let prefix_refs: Vec<&str> = prefixes.iter().map(String::as_str).collect();
    let (from_path, to_path) = (source.clone(), destination.clone());
    let done = state
        .storage
        .change_if(
            &prefix_refs,
            move |root| -> Result<bool, (StatusCode, String)> {
                let io = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
                let bad = || (StatusCode::BAD_REQUEST, "Invalid directory".to_owned());
                let from = crate::map_storage::resolve(root, &from_path).ok_or_else(bad)?;
                let to = crate::map_storage::resolve(root, &to_path).ok_or_else(bad)?;
                if to.exists() {
                    return Err((StatusCode::CONFLICT, "Destination already exist!".into()));
                }
                let has_wam = contains_wam(&from).map_err(io)? || to.extension().is_some_and(|ext| ext == "wam");
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(io)?;
                }
                if copy {
                    copy_all(&from, &to).map_err(io)?;
                } else {
                    std::fs::rename(&from, &to).map_err(io)?;
                }
                Ok(has_wam)
            },
            Result::is_ok,
        )
        .await;
    match done {
        Ok(has_wam) if copy => {
            if has_wam {
                notify(&state, MapChange::Replaced(destination)).await;
            }
            (StatusCode::CREATED, "Created").into_response()
        }
        Ok(has_wam) => {
            if has_wam {
                notify(&state, MapChange::Deleted(source)).await;
                notify(&state, MapChange::Replaced(destination)).await;
            }
            "OK".into_response()
        }
        Err((status, message)) => (status, message).into_response(),
    }
}

fn contains_wam(path: &Path) -> std::io::Result<bool> {
    if path.is_dir() {
        for entry in std::fs::read_dir(path)? {
            if contains_wam(&entry?.path())? {
                return Ok(true);
            }
        }
        Ok(false)
    } else {
        Ok(path.extension().is_some_and(|extension| extension == "wam"))
    }
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)?.flatten() {
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

pub(in crate::map_storage) async fn move_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    relocate(state, headers, body, false).await
}

pub(in crate::map_storage) async fn copy_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    relocate(state, headers, body, true).await
}
