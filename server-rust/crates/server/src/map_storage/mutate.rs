use std::path::Path;

use axum::extract::{FromRequest, Multipart, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use wa_core::wam::Wam;

use super::{Objects, Refusal};
use crate::map_storage::{MapChange, notify, validation_error};
use crate::{AppState, json_patch, moderation_peers::map_changes_enabled, request_body::json_bytes};

mod deletion;
pub(super) use deletion::{delete, walk};

fn media_type(headers: &HeaderMap) -> &str {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .unwrap_or_default()
        .trim()
}

fn is_json(headers: &HeaderMap) -> bool {
    let kind = media_type(headers);
    kind.eq_ignore_ascii_case("application/json") || kind.eq_ignore_ascii_case("application/json-patch+json")
}

/// PUT stores the decoded bytes. PATCH needs the parsed operations.
async fn json_body(state: &AppState, request: Request) -> Result<(axum::body::Bytes, Value), Box<Response>> {
    let body = json_bytes(request, state.config.json_body_limit).await?;
    // Strict, as body-parser: an object or an array.
    match serde_json::from_slice::<Value>(&body) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => Ok((body, v)),
        _ => Err(Box::new((StatusCode::BAD_REQUEST, "Invalid JSON body").into_response())),
    }
}

async fn extract_upload_bytes(state: &AppState, path: &str, request: Request) -> Result<Vec<u8>, Box<Response>> {
    if is_json(request.headers()) {
        // WAM validation parses the decoded bytes and reports the location of malformed JSON.
        if path.ends_with(".wam") {
            return json_bytes(request, state.config.json_body_limit).await.map(|bytes| bytes.to_vec());
        }
        let (bytes, _) = json_body(state, request).await?;
        return Ok(bytes.to_vec());
    }
    let kind = media_type(request.headers());
    if kind.eq_ignore_ascii_case("application/octet-stream") {
        let (parts, body) = request.into_parts();
        let bytes = crate::request_body::inflate(&parts.headers, body, state.config.max_uncompressed_size).await?;
        return Ok(bytes.to_vec());
    }
    if kind.eq_ignore_ascii_case("multipart/form-data") {
        let Ok(form) = Multipart::from_request(request, state).await else {
            return Err(Box::new((StatusCode::BAD_REQUEST, "Invalid multipart body").into_response()));
        };
        let (file, _) = super::upload::read_form(form, state.config.max_uncompressed_size)
            .await
            .map_err(|e| Box::new(e.into_response()))?;
        let Some(file) = file else {
            let refusal = validation_error("request", "No file was uploaded", "");
            return Err(Box::new((StatusCode::BAD_REQUEST, axum::Json(refusal)).into_response()));
        };
        return Ok(file);
    }
    let refusal =
        "Unsupported mime-type. Allowed types are application/json, application/octet-stream and multipart/form-data.";
    Err(Box::new((StatusCode::UNSUPPORTED_MEDIA_TYPE, refusal).into_response()))
}

fn invalid_wam(details: &str) -> Response {
    (StatusCode::BAD_REQUEST, axum::Json(validation_error("map", "Invalid WAM file format.", details))).into_response()
}

fn object_key(path: &str) -> String {
    path.split('/').filter(|part| !part.is_empty() && *part != ".").collect::<Vec<_>>().join("/")
}

pub(super) fn io_failure(error: std::io::Error) -> Refusal {
    let status = match error.kind() {
        std::io::ErrorKind::ResourceBusy => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, error.to_string())
}

/// `PUT /<path>`: a multipart `file`, or a JSON or binary body. A WAM must be valid; its rooms reload.
pub(super) async fn put(state: AppState, path: String, request: Request) -> Response {
    let domain = super::request_domain(request.headers()).to_owned();
    let bytes = match extract_upload_bytes(&state, &path, request).await {
        Ok(bytes) => bytes,
        Err(refused) => return *refused,
    };
    if path.ends_with(".json")
        && let Some(error) = super::validate::json_extension_error(&bytes)
    {
        return (StatusCode::BAD_REQUEST, axum::Json(error)).into_response();
    }
    if path.ends_with(".tmj") {
        let map = match super::validate::parse_map(&bytes) {
            Ok(map) => map,
            Err(error) => return (StatusCode::BAD_REQUEST, axum::Json(error)).into_response(),
        };
        let result = super::validate::stored_map(&state, &path, &map).await;
        if result != json!({}) {
            return (StatusCode::BAD_REQUEST, axum::Json(result)).into_response();
        }
    }
    let wam = path.ends_with(".wam");
    if wam && let Err(details) = Wam::parse_checked(&bytes) {
        return invalid_wam(&details);
    }
    state.storage.clone().finish_mutation(apply_put(state, path, domain, bytes)).await
}

async fn apply_put(state: AppState, path: String, domain: String, bytes: Vec<u8>) -> Response {
    let key = object_key(&path);
    let written = state
        .storage
        .change_objects(&[&key], async { state.storage.store(&key, bytes).await.map_err(io_failure) })
        .await;
    if let Err(refusal) = written {
        return refusal.into_response();
    }
    if path.ends_with(".wam") {
        super::web_hook(&state, &domain, Some(&path));
    }
    // A WAM can also be served at an extensionless URL known only to a remote room.
    if path.ends_with(".wam")
        || map_changes_enabled(&state)
        || state.storage.versions.lock().generations.contains_key(&key)
    {
        notify(&state, MapChange::PublishedFiles(std::sync::Arc::new([key].into()))).await;
    }
    "File successfully uploaded.".into_response()
}

fn patch_document(current: &[u8], ops: &[Value]) -> Result<Vec<u8>, Refusal> {
    let invalid = |details: &str| {
        (StatusCode::BAD_REQUEST, validation_error("map", "Invalid WAM file format.", details).to_string())
    };
    let wam = Wam::parse(current).ok_or_else(|| invalid("The stored file is not a JSON object"))?;
    let mut doc = wam.into_patch_document();
    json_patch::apply(&mut doc, ops).map_err(|error| (StatusCode::BAD_REQUEST, json!({"patch": error}).to_string()))?;
    let bytes = doc.to_string().into_bytes();
    Wam::parse_checked(&bytes).map_err(|e| invalid(&e))?;
    Ok(bytes)
}

/// `PATCH <path>.wam`: a JSON Patch applied to the (migrated) WAM, which must stay valid.
pub(super) async fn patch(state: AppState, path: String, request: Request) -> Response {
    let domain = super::request_domain(request.headers()).to_owned();
    let body = if is_json(request.headers()) {
        match json_body(&state, request).await {
            Ok((_, body)) => body,
            Err(refused) => return *refused,
        }
    } else {
        Value::Null
    };
    let Value::Array(ops) = body else {
        let refusal = json!({"patch": "Invalid patch: expected an array of operations"});
        return (StatusCode::BAD_REQUEST, axum::Json(refusal)).into_response();
    };
    // Finish the write, invalidation and notifications even when the HTTP client disconnects.
    state.storage.clone().finish_mutation(apply_patch(state, path, domain, ops)).await
}

fn missing_wam() -> Response {
    (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-store")], "File not found").into_response()
}

async fn apply_patch(state: AppState, path: String, domain: String, ops: Vec<Value>) -> Response {
    let read_failed = |error: std::io::Error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            return (StatusCode::NOT_FOUND, String::new());
        }
        tracing::warn!(%error, "could not read a storage file");
        (StatusCode::INTERNAL_SERVER_ERROR, "Could not read the file".to_owned())
    };
    let write_failed = |error: std::io::Error| {
        tracing::warn!(%error, "could not write a storage file");
        (StatusCode::INTERNAL_SERVER_ERROR, "Could not write the file".to_owned())
    };
    let key = object_key(&path);
    let patched = state
        .storage
        .change_objects(&[&key], async {
            let (current, etag) = if let Some(objects) = &state.storage.objects {
                let (bytes, tag) = objects.get_versioned(&key, None).await.map_err(read_failed)?;
                let tag = tag
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| (StatusCode::BAD_GATEWAY, "Storage omitted the map ETag".into()))?;
                (bytes, Some((objects, tag)))
            } else {
                (state.storage.load(&key).await.map_err(read_failed)?, None)
            };
            let storage = &state.storage;
            let guard = storage
                .reserve_patch(&key)
                .ok_or_else(|| (StatusCode::CONFLICT, "Map edit pending. Retry the patch.".to_owned()))?;
            let bytes = tokio::task::spawn_blocking(move || patch_document(&current, &ops))
                .await
                .map_err(|e| io_failure(std::io::Error::other(e)))??;
            if let Some((objects, tag)) = etag {
                objects.replace(&key, bytes.into(), tag).await.map_err(|error| {
                    if error.kind() == std::io::ErrorKind::ResourceBusy {
                        (StatusCode::CONFLICT, "The map changed. Reload it before retrying the patch.".into())
                    } else {
                        write_failed(error)
                    }
                })?;
            } else {
                storage.store(&key, bytes).await.map_err(write_failed)?;
            }
            Ok(guard)
        })
        .await
        .map(drop);
    if let Err((status, message)) = patched {
        if status == StatusCode::NOT_FOUND {
            return missing_wam();
        }
        if status == StatusCode::BAD_REQUEST {
            return (status, [(header::CONTENT_TYPE, "application/json")], message).into_response();
        }
        return (status, message).into_response();
    }
    super::web_hook(&state, &domain, Some(&path));
    notify(&state, MapChange::PublishedFiles(std::sync::Arc::new([key].into()))).await;
    axum::Json(json!({"success": true})).into_response()
}

type ListedObject = (String, Option<String>);

/// A key and a folder can coexist in S3. A file takes priority on DELETE.
fn matching_keys(mut keys: Vec<ListedObject>, path: &str, directory_only: bool) -> Vec<ListedObject> {
    if path.is_empty() {
        return keys;
    }
    if !directory_only && let Some(index) = keys.iter().position(|(key, _)| key == path) {
        return vec![keys.swap_remove(index)];
    }
    let prefix = format!("{path}/");
    keys.retain(|(key, _)| key.starts_with(&prefix));
    keys
}

#[derive(serde::Deserialize)]
pub(in crate::map_storage) struct SourceDestination {
    source: String,
    destination: String,
}

async fn relocate_objects(objects: &Objects, source: &str, destination: &str, copy: bool) -> Result<bool, Refusal> {
    let existing = objects.list_versions(destination).await.map_err(io_failure)?;
    if !matching_keys(existing, destination, false).is_empty() {
        return Err((StatusCode::CONFLICT, "Destination already exist!".into()));
    }
    let directory_only = source.ends_with('/');
    let source = source.trim_end_matches('/');
    let entries = objects.list_versions(source).await.map_err(io_failure)?;
    let keys = matching_keys(entries, source, directory_only);
    let versions = keys.iter().cloned().collect();
    if keys.is_empty() {
        return Err((StatusCode::NOT_FOUND, "Source not found".into()));
    }
    let paths: Vec<_> = keys
        .into_iter()
        .map(|(key, _)| {
            let target = format!("{destination}{}", &key[source.len()..]);
            (key, target)
        })
        .collect();
    let has_wam = paths.iter().any(|(from, to)| from.ends_with(".wam") || to.ends_with(".wam"));
    objects.relocate_keys(&paths, copy, &versions).await.map_err(io_failure)?;
    Ok(has_wam)
}

async fn relocate(state: AppState, request: Request, copy: bool) -> Response {
    let headers = request.headers().clone();
    let body = match json_bytes(request, state.config.json_body_limit).await {
        Ok(body) => body,
        Err(response) => return *response,
    };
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
    let directory_only = source.ends_with('/');
    let source = object_key(&source);
    let destination = object_key(&destination);
    if source.is_empty()
        || destination.is_empty()
        || (source != destination && Path::new(&destination).starts_with(&source))
    {
        return (StatusCode::BAD_REQUEST, "Invalid directory").into_response();
    }
    let mut source = format!("{dir}{source}");
    if directory_only {
        source.push('/');
    }
    let destination = format!("{dir}{destination}");
    let domain = super::request_domain(&headers).to_owned();
    state.storage.clone().finish_mutation(apply_relocation(state, source, destination, domain, copy)).await
}

async fn apply_relocation(
    state: AppState,
    source: String,
    destination: String,
    domain: String,
    copy: bool,
) -> Response {
    let Some(reservation) = state.storage.reserve_paths([&source, &destination]) else {
        return (StatusCode::CONFLICT, "Map edit pending. Retry the relocation.").into_response();
    };
    let prefixes = if copy { vec![destination.clone()] } else { vec![source.clone(), destination.clone()] };
    let prefix_refs: Vec<&str> = prefixes.iter().map(String::as_str).collect();
    let done = if let Some(objects) = &state.storage.objects {
        state.storage.change_objects(&prefix_refs, relocate_objects(objects, &source, &destination, copy)).await
    } else {
        let (from_path, to_path) = (source.clone(), destination.clone());
        state
            .storage
            .change_disk(&prefix_refs, move |root| -> Result<bool, (StatusCode, String)> {
                let bad = || (StatusCode::BAD_REQUEST, "Invalid directory".to_owned());
                let from = crate::map_storage::resolve(root, &from_path).ok_or_else(bad)?;
                let to = crate::map_storage::resolve(root, &to_path).ok_or_else(bad)?;
                if to.exists() {
                    return Err((StatusCode::CONFLICT, "Destination already exist!".into()));
                }
                if !from.try_exists().map_err(io_failure)? || (from_path.ends_with('/') && !from.is_dir()) {
                    return Err((StatusCode::NOT_FOUND, "Source not found".into()));
                }
                let has_wam = inspect_disk_tree(&from, false).map_err(io_failure)?
                    || to.extension().is_some_and(|ext| ext == "wam");
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(io_failure)?;
                }
                if copy {
                    copy_all(&from, &to).map_err(io_failure)?;
                } else {
                    std::fs::rename(&from, &to).map_err(io_failure)?;
                }
                Ok(has_wam)
            })
            .await
    };
    drop(reservation);
    if done.is_ok() {
        super::web_hook(&state, &domain, None);
    }
    match done {
        Ok(has_wam) if copy => {
            if has_wam || map_changes_enabled(&state) {
                notify(&state, MapChange::Replaced(destination)).await;
            }
            (StatusCode::CREATED, "Created").into_response()
        }
        Ok(has_wam) => {
            if has_wam || map_changes_enabled(&state) {
                notify(&state, MapChange::Deleted(source)).await;
                notify(&state, MapChange::Replaced(destination)).await;
            }
            "OK".into_response()
        }
        Err((status, message)) => (status, message).into_response(),
    }
}

/// Scan the whole source before the first mutation. A recovery directory can be a
/// sibling of the first WAM, and must never be deleted, moved or copied with it.
fn inspect_disk_tree(path: &Path, allow_links: bool) -> std::io::Result<bool> {
    let mut stack = vec![path.to_owned()];
    let mut has_wam = false;
    while let Some(item) = stack.pop() {
        let kind = std::fs::symlink_metadata(&item)?.file_type();
        if kind.is_dir() {
            for entry in std::fs::read_dir(&item)? {
                let entry = entry?;
                super::upload::check_recovery_directory(&entry.file_name())?;
                stack.push(entry.path());
            }
        } else if kind.is_file() {
            has_wam |= item.extension().is_some_and(|extension| extension == "wam");
        } else if !allow_links {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
    }
    Ok(has_wam)
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let e = entry?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

pub(in crate::map_storage) async fn move_file(State(state): State<AppState>, request: Request) -> Response {
    relocate(state, request, false).await
}

pub(in crate::map_storage) async fn copy_file(State(state): State<AppState>, request: Request) -> Response {
    relocate(state, request, true).await
}

#[cfg(test)]
mod tests;
