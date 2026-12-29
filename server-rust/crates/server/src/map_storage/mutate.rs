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
mod tests {
    use super::*;
    use crate::config::{Config, Env};
    use axum::http::Method;
    use std::sync::Arc;

    #[test]
    fn object_mutations_respect_component_and_tenant_boundaries() {
        let path = object_key("host//./maps/");
        let keys = ["host/maps", "host/maps/a.wam", "host/maps2/b.wam", "host/maps/c/a.tmj"]
            .map(|key| (key.to_owned(), Some(format!("version-{key}"))));
        assert_eq!(matching_keys(keys.to_vec(), &path, false), keys[..1]);
        assert_eq!(matching_keys(keys.to_vec(), &path, true), [keys[1].clone(), keys[3].clone()]);
        let tenants = ["host2/a.wam", "host/a.wam"].map(|key| (key.to_owned(), None));
        assert_eq!(matching_keys(tenants.to_vec(), "host", true), tenants[1..]);
        assert_eq!(matching_keys(keys.to_vec(), "", true), keys);
    }

    #[test]
    fn patch_resolves_editor_defaults_before_testing_or_replacing_fields() {
        let mut map = Wam::fresh("./map.tmj", b"{}").into_document();
        map["areas"] = json!([{"id":"a","name":"area","x":0,"y":0,"height":32,"width":32,"visible":true,
        "properties":[
            {"id":"1","type":"highlight","opacity":0},
            {"id":"2","type":"listenerMegaphone","speakerZoneName":"main"},
            {"id":"3","type":"speakerMegaphone","name":"main","chatEnabled":true},
            {"id":"4","type":"restrictedRightsPropertyData"},
            {"id":"5","type":"personalAreaPropertyData","accessClaimMode":"dynamic","ownerId":null},
            {"id":"6","type":"tooltipPropertyData","content":"Welcome"},
            {"id":"7","type":"areaDescriptionProperties"}
        ]}]);
        map["entities"] = json!({"desk":{"prefabRef":{"id":"1","collectionName":"furniture"},"x":1,"y":2,
        "properties":[
            {"id":"8","type":"openWebsite","link":null},
            {"id":"9","type":"openFile","name":null},
            {"id":"10","type":"entityDescriptionProperties"},
            {"id":"11","type":"playAudio","audioLink":"./intro.mp3"}
        ]}});
        let ops = [
            json!({"op":"test","path":"/areas/0/properties/1/raiseHandEnabled","value":true}),
            json!({"op":"replace","path":"/areas/0/properties/1/allowTalking","value":true}),
            json!({"op":"add","path":"/areas/0/properties/3/readTags/-","value":"team"}),
            json!({"op":"replace","path":"/entities/desk/properties/2/searchable","value":true}),
        ];
        let bytes = patch_document(&serde_json::to_vec(&map).unwrap(), &ops).unwrap();
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        let area = &doc["areas"][0]["properties"];
        assert_eq!(
            area[0],
            json!({"id":"1","type":"highlight","opacity":0,"gradientWidth":10,"duration":250,"color":"#000000"})
        );
        assert_eq!(area[1]["allowTalking"], true);
        assert_eq!(area[1]["chatEnabled"], false);
        assert_eq!(area[2]["chatEnabled"], true);
        assert_eq!(area[2]["seeAttendees"], false);
        assert_eq!(area[3]["readTags"], json!(["team"]));
        assert_eq!(area[3]["writeTags"], json!([]));
        assert_eq!(area[4]["allowedTags"], json!([]));
        assert_eq!(area[5]["duration"], 5000);
        assert_eq!(area[6]["searchable"], false);
        let entity = &doc["entities"]["desk"]["properties"];
        assert_eq!(
            entity[0],
            json!({"id":"8","type":"openWebsite","link":null,"newTab":false,"application":"website","forceNewTab":false,"hideUrl":false})
        );
        assert_eq!(
            entity[1],
            json!({"id":"9","type":"openFile","name":null,"link":"https://workadventu.re","newTab":false,"hideUrl":false})
        );
        assert_eq!(entity[2]["searchable"], true);
        assert!(entity[3].get("volume").is_none());
        assert_eq!(patch_document(&bytes, &[]).unwrap(), bytes);
    }

    #[test]
    fn patch_resolves_livekit_defaults_for_areas_and_entities_on_older_maps() {
        let mut map: Value = serde_json::from_slice(&Wam::fresh("./map.tmj", b"{}").to_json()).unwrap();
        let room = json!({"id":"p","type":"livekitRoomProperty","roomName":"call",
            "livekitRoomConfig":{"startWithAudioMuted":false,"startWithVideoMuted":true}});
        map["areas"] =
            json!([{"id":"a","name":"area","x":0,"y":0,"height":32,"width":32,"visible":true,"properties":[room]}]);
        map["entities"] =
            json!({"desk":{"prefabRef":{"id":"1","collectionName":"furniture"},"x":1,"y":2,"properties":[room]}});
        let ops = [
            json!({"op":"replace","path":"/areas/0/properties/0/livekitRoomConfig/raiseHandEnabled","value":false}),
            json!({"op":"replace","path":"/entities/desk/properties/0/livekitRoomConfig/disableChat","value":true}),
        ];
        let output = patch_document(&serde_json::to_vec(&map).unwrap(), &ops).unwrap();
        let doc: Value = serde_json::from_slice(&output).unwrap();
        let area = &doc["areas"][0]["properties"][0]["livekitRoomConfig"];
        assert_eq!(area["raiseHandEnabled"], false);
        assert_eq!(area["disableChat"], false);
        let entity = &doc["entities"]["desk"]["properties"][0]["livekitRoomConfig"];
        assert_eq!(entity["disableChat"], true);
        assert_eq!(entity["raiseHandEnabled"], true);
        assert_eq!(patch_document(&output, &[]).unwrap(), output);
    }

    #[tokio::test]
    async fn s3_delete_waits_for_an_accepted_map_edit_before_contacting_the_bucket() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
        let bucket = axum::Router::new().fallback(move |method: Method| {
            tx.send(method).unwrap();
            async { StatusCode::OK }
        });
        tokio::spawn(async move { axum::serve(listener, bucket).await.unwrap() });
        let vars = [
            ("SECRET_KEY", "test"),
            ("AWS_URL", endpoint.as_str()),
            ("AWS_BUCKET", "maps"),
            ("AWS_ACCESS_KEY_ID", "test"),
            ("AWS_SECRET_ACCESS_KEY", "test"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let state = AppState::new(Config::load(Env::new(vars)).unwrap());
        let key = "office/floor.wam";
        let edit = state.storage.claim(key, state.storage.generation(key), 0).unwrap();
        for path in [key, "office", "office/", ""] {
            assert_eq!(delete(state.clone(), path.into(), &HeaderMap::new()).await.status(), StatusCode::CONFLICT);
        }
        assert!(requests.try_recv().is_err());
        drop(edit);
        assert_eq!(delete(state, key.into(), &HeaderMap::new()).await.status(), StatusCode::NO_CONTENT);
        assert_eq!(requests.try_recv().unwrap(), Method::GET);
        assert_eq!(requests.try_recv().unwrap(), Method::DELETE);
    }

    async fn room_cleanup_fixture()
    -> (AppState, std::path::PathBuf, String, tokio::sync::mpsc::UnboundedReceiver<Value>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rooms) = tokio::sync::mpsc::unbounded_channel();
        let hook = axum::Router::new().route(
            "/hook",
            axum::routing::delete(move |axum::Json(property): axum::Json<Value>| {
                tx.send(property["serverData"]["matrixRoomId"].clone()).unwrap();
                async { StatusCode::NO_CONTENT }
            }),
        );
        tokio::spawn(async move { axum::serve(listener, hook).await.unwrap() });
        let root = std::env::temp_dir().join(format!("wa-delete-{}", uuid::Uuid::new_v4()));
        let vars = [
            ("SECRET_KEY", "test"),
            ("STORAGE_DIRECTORY", root.to_str().unwrap()),
            ("WHITELISTED_RESOURCE_URLS", &endpoint),
            ("ENABLE_BEARER_AUTHENTICATION", "true"),
            ("AUTHENTICATION_TOKEN", "fixture"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let state = AppState::new(Config::load(Env::new(vars)).unwrap());
        (state, root, endpoint, rooms)
    }

    #[tokio::test]
    async fn a_pending_undo_preserves_the_uploaded_sound() {
        let (state, root, _, _rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let key = "office/floor.wam";
        let path = "assets/sounds/bell-p.ogg";
        storage.put_asset(path.into(), b"sound".to_vec()).await.unwrap();
        let generation = storage.generation(key);
        let mut removal = storage.claim(key, generation, 0).unwrap();
        removal.removed_files.push(path.into());
        let first = removal.publish(Wam::fresh("./t.tmj", b"{}").to_json(), 0, Default::default()).unwrap();
        let mut restored = Wam::fresh("./t.tmj", b"{}").into_document();
        restored["areas"] = json!([{"id":"desk","properties":[{"id":"p","type":"playAudio","audioName":"bell.ogg"}]}]);
        let undo = storage
            .claim(key, generation, 1)
            .unwrap()
            .publish(serde_json::to_vec(&restored).unwrap(), 1, Default::default())
            .unwrap();
        storage.save_edit(&state, key, first).await;
        storage.save_edit(&state, key, undo).await;
        assert_eq!(storage.revision(key), 2);
        assert_eq!(storage.read(path).await.unwrap(), b"sound");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn http_replacements_survive_delayed_attachment_cleanup() {
        use std::io::{Cursor, Write};
        let (state, root, _, _rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let key = "office/floor.wam";
        let mut removal = storage.claim(key, storage.generation(key), 0).unwrap();
        let files = ["assets/sounds/put.ogg", "assets/sounds/copy.ogg", "archive/audio.ogg"];
        for path in files {
            removal.removed_files.push(path.into());
        }
        let untouched = "other/audio.ogg";
        storage.put_asset(untouched.into(), b"old".to_vec()).await.unwrap();
        removal.removed_files.push(untouched.into());
        let snapshot = removal.publish(Wam::fresh("./t.tmj", b"{}").to_json(), 0, Default::default()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = crate::map_storage::router(state.clone());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::new();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("audio.ogg", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"new").unwrap();
        let mut body = b"--X\r\nContent-Disposition: form-data; name=\"directory\"\r\n\r\narchive\r\n--X\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
        body.extend(zip.finish().unwrap().into_inner());
        body.extend_from_slice(b"\r\n--X--\r\n");
        for request in [
            http.put(format!("{base}/{}", files[0])).header("content-type", "application/octet-stream").body("new"),
            http.post(format!("{base}/copy")).json(&json!({"source":files[0],"destination":files[1]})),
            http.post(format!("{base}/upload")).header("content-type", "multipart/form-data; boundary=X").body(body),
        ] {
            let response = request.bearer_auth("fixture").send().await.unwrap();
            assert!(response.status().is_success(), "{response:?}");
        }
        storage.save_edit(&state, key, snapshot).await;
        assert_eq!(storage.revision(key), 1);
        let mut received = Vec::new();
        for path in files {
            let response = http.get(format!("{base}/{path}")).send().await.unwrap();
            received.push((response.status(), response.bytes().await.unwrap().to_vec()));
        }
        assert_eq!(received, vec![(StatusCode::OK, b"new".to_vec()); 3]);
        assert!(storage.read(untouched).await.is_none());
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn delayed_cleanup_preserves_another_replicas_replacement() {
        let root = tempfile::tempdir().unwrap();
        let replica = || {
            let vars = [
                ("SECRET_KEY", "test"),
                ("STORAGE_DIRECTORY", root.path().to_str().unwrap()),
                ("SERVER_MODERATION_TOKEN", "read"),
                ("SERVER_MAP_CHANGE_TOKEN", "maps"),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
            AppState::new(Config::load(Env::new(vars)).unwrap())
        };
        let editor = replica();
        let peer = replica();
        let storage = &editor.storage;
        let key = "office.wam";
        let replaced = "private/files/report-p.pdf";
        let orphan = "private/files/report-q.pdf";
        let wam = Wam::fresh("./t.tmj", b"{}").to_json();
        storage.put_asset(key.into(), wam.clone()).await.unwrap();
        for path in [replaced, orphan] {
            storage.put_asset(path.into(), b"old".to_vec()).await.unwrap();
        }
        let (generation, revision, _) = storage.read_versioned(key).await;
        let mut removal = storage.claim(key, generation, revision).unwrap();
        removal.removed_files = vec![replaced.into(), orphan.into()];
        removal.observe_removals(&[replaced.into(), orphan.into()]).await;
        let snapshot = removal.publish(wam, 0, Default::default()).unwrap();
        peer.storage.put_asset(replaced.into(), b"new".to_vec()).await.unwrap();
        storage.save_edit(&editor, key, snapshot).await;
        assert_eq!(storage.read(replaced).await.as_deref(), Some(b"new".as_slice()));
        assert!(storage.read(orphan).await.is_none());
    }

    #[tokio::test]
    async fn a_replacement_upload_survives_a_delayed_save() {
        let (state, root, _, _rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let key = "office/floor.wam";
        let path = "private/files/report-p.pdf";
        let mut removal = storage.claim(key, storage.generation(key), 0).unwrap();
        removal.removed_files.push(path.into());
        let snapshot = removal.publish(Wam::fresh("./t.tmj", b"{}").to_json(), 0, Default::default()).unwrap();
        storage.put_asset(path.into(), b"replacement".to_vec()).await.unwrap();
        storage.save_edit(&state, key, snapshot).await;
        assert_eq!(storage.revision(key), 1);
        assert_eq!(storage.read(path).await.unwrap(), b"replacement");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn overlapping_edits_keep_a_shared_copy_until_the_last_rollback() {
        let (state, root, _, _rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let source = "assets/sounds/note-src.mp3";
        let copy = "assets/sounds/note-copy.mp3";
        storage.put_asset(source.into(), b"original".to_vec()).await.unwrap();
        let claim = |key: &str| storage.claim(key, storage.generation(key), 0).unwrap();
        let mut first = claim("first.wam");
        let mut second = claim("second.wam");
        first.copy_attachment(&state, source, copy).await.unwrap();
        second.copy_attachment(&state, source, copy).await.unwrap();
        let owner = storage.versions.lock().copy_owners[copy].clone();
        assert_eq!(owner.strong_count(), 2);
        drop(first);
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while owner.strong_count() > 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(storage.read(copy).await.unwrap(), b"original");
        drop(second);
        tokio::time::timeout(std::time::Duration::from_secs(3), storage.drain()).await.unwrap();
        assert!(!root.join(copy).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_rejected_copy_preserves_replacements_and_already_existing_files() {
        let (state, root, _, _rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let key = "office/floor.wam";
        let source = "assets/sounds/note-src.mp3";
        let reused = "assets/sounds/note-reused.mp3";
        let replaced = "assets/sounds/note-replaced.mp3";
        storage.put_asset(source.into(), b"original".to_vec()).await.unwrap();
        storage.put_asset(reused.into(), b"original".to_vec()).await.unwrap();
        let mut edit = storage.claim(key, storage.generation(key), 0).unwrap();
        edit.copy_attachment(&state, source, reused).await.unwrap();
        edit.copy_attachment(&state, source, replaced).await.unwrap();
        std::fs::write(root.join(replaced), b"new").unwrap();
        let reuploaded = "assets/sounds/note-reuploaded.mp3";
        edit.copy_attachment(&state, source, reuploaded).await.unwrap();
        storage.put_asset(reuploaded.into(), b"original".to_vec()).await.unwrap();
        drop(edit);
        tokio::time::timeout(std::time::Duration::from_secs(3), storage.drain()).await.unwrap();
        assert_eq!(storage.read(reused).await.unwrap(), b"original");
        assert_eq!(storage.read(replaced).await.unwrap(), b"new");
        assert_eq!(storage.read(reuploaded).await.unwrap(), b"original");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_failed_edit_releases_only_new_resources_without_surviving_references() {
        let (state, root, endpoint, mut rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let key = "office/floor.wam";
        let room = |id: &str| {
            json!({"id":"chat","type":"matrixRoomPropertyData","resourceUrl":format!("{endpoint}/hook"),
            "serverData":{"matrixRoomId":id}})
        };
        let mut saved = Wam::fresh("./map.tmj", b"{}").into_document();
        saved["areas"] = json!([{"id":"area","properties":[room("!saved:d")]}]);
        storage.store(key, serde_json::to_vec(&saved).unwrap()).await.unwrap();
        let mut edit = storage.claim(key, storage.generation(key), 0).unwrap();
        edit.record_created_resource(&state, &room("!saved:d"));
        edit.record_created_resource(&state, &room("!new:d"));
        let snapshot = edit.publish(Wam::fresh("./map.tmj", b"{}").to_json(), 0, Default::default()).unwrap();
        std::fs::create_dir(root.join("office/floor.wam.tmp")).unwrap();
        storage.save_edit(&state, key, snapshot).await;
        assert_eq!(storage.revision(key), 0);
        tokio::time::timeout(std::time::Duration::from_secs(3), storage.drain()).await.unwrap();
        assert_eq!(rooms.try_recv().unwrap(), "!new:d");
        assert!(rooms.try_recv().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_failed_undo_rechecks_the_room_removed_by_the_previous_save() {
        let (state, root, endpoint, mut rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let key = "office/floor.wam";
        let property = json!({"id":"chat","type":"matrixRoomPropertyData","resourceUrl":format!("{endpoint}/hook"),
            "serverData":{"matrixRoomId":"!undo:d"}});
        let mut restored = Wam::fresh("./map.tmj", b"{}").into_document();
        restored["areas"] = json!([{"id":"area","properties":[property]}]);
        let restored = serde_json::to_vec(&restored).unwrap();
        storage.store(key, restored.clone()).await.unwrap();
        let generation = storage.generation(key);
        let mut removal = storage.claim(key, generation, 0).unwrap();
        removal.removed_resources.push(property);
        let empty = Wam::fresh("./map.tmj", b"{}").to_json();
        let first = removal.publish(empty.clone(), 0, Default::default()).unwrap();
        let undo = storage.claim(key, generation, 1).unwrap().publish(restored, 1, Default::default()).unwrap();
        storage.save_edit(&state, key, first).await;
        assert!(rooms.try_recv().is_err());
        // Refuse the atomic write without disturbing the last committed version.
        std::fs::create_dir(root.join("office/floor.wam.tmp")).unwrap();
        storage.save_edit(&state, key, undo).await;
        assert_eq!(storage.read(key).await.unwrap(), empty);
        tokio::time::timeout(std::time::Duration::from_secs(3), storage.drain()).await.unwrap();
        assert_eq!(rooms.try_recv().unwrap(), "!undo:d");
        assert!(rooms.try_recv().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn editor_coalesces_cleanup_and_discards_rolled_back_removals() {
        let (state, root, endpoint, mut rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let key = "office/floor.wam";
        let property = json!({"id":"chat","type":"matrixRoomPropertyData","resourceUrl":format!("{endpoint}/hook"),
            "serverData":{"matrixRoomId":"!editor:d"}});
        let empty = Wam::fresh("./map.tmj", b"{}").to_json();
        let mut restored = Wam::fresh("./map.tmj", b"{}").into_document();
        restored["areas"] = json!([{"id":"area","properties":[property]}]);
        let restored = serde_json::to_vec(&restored).unwrap();
        let edit = |base, remove, bytes: Vec<u8>| {
            let mut claim = storage.claim(key, storage.generation(key), base).unwrap();
            if remove {
                claim.removed_resources.push(property.clone());
            }
            claim.publish(bytes, 0, Default::default()).unwrap()
        };

        // A failed write rolls back the generation. A later successful write must not inherit its cleanup.
        std::fs::create_dir_all(root.join(key)).unwrap();
        let failed = edit(0, true, empty.clone());
        storage.save_edit(&state, key, failed).await;
        assert_eq!(storage.revision(key), 0);
        std::fs::remove_dir(root.join(key)).unwrap();
        storage.save_edit(&state, key, edit(0, false, empty.clone())).await;
        assert!(rooms.try_recv().is_err());

        // The watch receiver can skip a removal which is undone before it reaches disk.
        edit(1, true, empty.clone());
        storage.save_edit(&state, key, edit(2, false, restored)).await;
        assert!(rooms.try_recv().is_err());

        // An unrelated superseding edit still owns the deferred cleanup exactly once.
        let skipped = edit(3, true, empty.clone());
        storage.save_edit(&state, key, edit(4, false, empty)).await;
        assert_eq!(rooms.try_recv().unwrap(), "!editor:d");
        storage.save_edit(&state, key, skipped).await;
        assert!(rooms.try_recv().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn disk_delete_waits_for_an_accepted_map_edit_and_cleans_up_the_saved_room_once() {
        let (state, root, endpoint, mut rooms) = room_cleanup_fixture().await;
        let storage = &state.storage;
        let key = "office/floor.wam";
        let mut map = Wam::fresh("./map.tmj", b"{}").into_document();
        let original = serde_json::to_vec(&map).unwrap();
        storage.store(key, original.clone()).await.unwrap();
        map["areas"] = json!([{"id":"area","properties":[{
            "id":"chat","type":"matrixRoomPropertyData","resourceUrl":format!("{endpoint}/hook"),
            "serverData":{"matrixRoomId":"!new:d"}
        }]}]);
        let generation = storage.generation(key);
        let edit = storage.claim(key, generation, 0).unwrap();
        let snapshot = edit.publish(serde_json::to_vec(&map).unwrap(), 0, Default::default()).unwrap();
        for path in [key, "office", "office/", ""] {
            assert_eq!(delete(state.clone(), path.into(), &HeaderMap::new()).await.status(), StatusCode::CONFLICT);
        }
        assert_eq!(std::fs::read(root.join(key)).unwrap(), original);
        assert_eq!(storage.generation(key), generation);
        assert!(rooms.try_recv().is_err());
        storage.save(key, generation, snapshot.revision, snapshot.bytes).await;
        assert_eq!(delete(state.clone(), key.into(), &HeaderMap::new()).await.status(), StatusCode::NO_CONTENT);
        assert!(!root.join(key).exists());
        assert_eq!(rooms.try_recv().unwrap(), "!new:d");
        assert!(rooms.try_recv().is_err());

        // A copy may reference a room before its first save, even without its own cleanup URL.
        storage.store(key, serde_json::to_vec(&map).unwrap()).await.unwrap();
        let copy = "other/copy.wam";
        map["areas"][0]["properties"][0]["resourceUrl"] = Value::Null;
        let edit = storage.claim(copy, storage.generation(copy), 0).unwrap();
        let snapshot = edit.publish(serde_json::to_vec(&map).unwrap(), 0, Default::default()).unwrap();
        assert_eq!(delete(state.clone(), "office/".into(), &HeaderMap::new()).await.status(), StatusCode::NO_CONTENT);
        assert!(rooms.try_recv().is_err());
        storage.save_edit(&state, copy, snapshot).await;
        assert!(root.join(copy).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn deleting_a_linked_storage_root_empties_only_the_configured_directory() {
        use std::os::unix::fs::symlink;

        let dir = std::env::temp_dir().join(format!("wa-linked-{}", uuid::Uuid::new_v4()));
        let storage = dir.join("storage");
        let link = dir.join("maps");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&storage).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(storage.join("a.wam"), b"{}").unwrap();
        std::fs::write(outside.join("keep.wam"), b"{}").unwrap();
        symlink(&storage, &link).unwrap();
        symlink(&outside, storage.join("nested")).unwrap();
        let vars =
            [("SECRET_KEY".into(), "test".into()), ("STORAGE_DIRECTORY".into(), link.to_string_lossy().into_owned())];
        let state = AppState::new(Config::load(Env::new(vars.into_iter().collect())).unwrap());
        assert!(!delete(state.clone(), "nested/keep.wam".into(), &HeaderMap::new()).await.status().is_success());
        assert_eq!(delete(state, String::new(), &HeaderMap::new()).await.status(), StatusCode::NO_CONTENT);
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_dir(storage).unwrap().count(), 0);
        assert!(outside.join("keep.wam").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn failed_wam_deletion_keeps_revisions_and_cancelled_requests_finish_accepted_writes() {
        let root = std::env::temp_dir().join(format!("wa-delete-{}", uuid::Uuid::new_v4()));
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("STORAGE_DIRECTORY".into(), root.to_string_lossy().into_owned())]
                .into_iter()
                .collect(),
        ))
        .unwrap();
        let state = AppState::new(config);
        let storage = &state.storage;
        let key = "office.wam";
        let headers = HeaderMap::new();
        let generation = storage.generation(key);
        for response in [
            apply_patch(state.clone(), key.into(), String::new(), vec![]).await,
            delete(state.clone(), key.into(), &headers).await,
        ] {
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        }
        assert_eq!(storage.generation(key), generation);
        let edit = storage.claim(key, generation, 0).unwrap();
        let revision = edit.revision();
        edit.commit();
        assert_eq!(delete(state.clone(), key.into(), &headers).await.status(), StatusCode::CONFLICT);
        assert_eq!(storage.generation(key), generation);
        assert_eq!(storage.latest_revision(key), revision);
        storage.save(key, generation, revision, Wam::fresh("./map.tmj", b"{}").to_json()).await;
        assert!(root.join(key).exists());
        let guard = storage.hold_writes().await;
        let mut request = Box::pin(delete(state.clone(), key.into(), &headers));
        tokio::select! {
            biased;
            _ = &mut request => panic!("deletion completed while writes were locked"),
            () = tokio::task::yield_now() => {}
        }
        drop(request);
        drop(guard);
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while storage.generation(key) == generation {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(!root.join(key).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn accepted_relocations_finish_and_notify_after_the_client_disconnects() {
        use futures_util::FutureExt;
        let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let api = axum::Router::new().route(
            "/hook",
            axum::routing::post(move |axum::Json(body): axum::Json<Value>| async move {
                let (respond, wait) = tokio::sync::oneshot::channel();
                tx.send((body, respond)).unwrap();
                wait.await.unwrap();
                StatusCode::NO_CONTENT
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, api).await });
        let root = std::env::temp_dir().join(format!("wa-relocate-{}", uuid::Uuid::new_v4()));
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("STORAGE_DIRECTORY".into(), root.to_string_lossy().into_owned()),
                ("WEB_HOOK_URL".into(), url),
            ]
            .into_iter()
            .collect(),
        ))
        .unwrap();
        let state = AppState::new(config);
        let storage = &state.storage;
        let source = "office.wam";
        storage.store(source, b"source".to_vec()).await.unwrap();
        let source_generation = storage.generation(source);
        for (copy, destination) in [(true, "copy.wam"), (false, "moved.wam")] {
            let generation = storage.generation(destination);
            let guard = storage.hold_writes().await;
            let body = json!({"source": source, "destination": destination}).to_string();
            let request = Request::post(if copy { "/copy" } else { "/move" })
                .header(header::HOST, "maps.test")
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.into())
                .unwrap();
            let mut request = Box::pin(relocate(state.clone(), request, copy));
            tokio::select! {
                biased;
                _ = &mut request => panic!("relocation completed while writes were locked"),
                () = tokio::task::yield_now() => {}
            }
            drop(request);
            let mut drain = std::pin::pin!(storage.drain());
            if !copy {
                assert!(drain.as_mut().now_or_never().is_none(), "the detached move is pending");
            }
            drop(guard);
            let (event, respond) =
                tokio::time::timeout(std::time::Duration::from_secs(3), events.recv()).await.unwrap().unwrap();
            if !copy {
                assert!(drain.as_mut().now_or_never().is_none(), "the webhook is pending");
            }
            respond.send(()).unwrap();
            if !copy {
                tokio::time::timeout(std::time::Duration::from_secs(3), drain).await.unwrap();
            }
            assert_eq!(event, json!({"domain":"maps.test", "action":"update"}));
            assert_eq!(storage.load(destination).await.unwrap(), b"source");
            assert_ne!(storage.generation(destination), generation);
            assert_eq!(storage.generation(source) == source_generation, copy);
            assert_eq!(root.join(source).exists(), copy);
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn relocation_excludes_new_editor_claims_only_under_the_reserved_paths() {
        let storage = Arc::new(super::super::Storage::new("maps"));
        let guard = storage.reserve_paths(["office/", "target"]).unwrap();
        assert!(storage.claim("office/floor.wam", 0, 0).is_none());
        assert!(storage.claim("target/floor.wam", 0, 0).is_none());
        assert!(storage.claim("office2/floor.wam", 0, 0).is_some());
        assert!(storage.claim("target2/floor.wam", 0, 0).is_some());
        drop(guard);
        assert!(storage.claim("office/floor.wam", 0, 0).is_some());
    }

    #[tokio::test]
    async fn relocation_never_discards_a_pending_map_edit_or_copies_stale_bytes() {
        let root = std::env::temp_dir().join(format!("wa-move-{}", uuid::Uuid::new_v4()));
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("STORAGE_DIRECTORY".into(), root.to_string_lossy().into_owned())]
                .into_iter()
                .collect(),
        ))
        .unwrap();
        let state = AppState::new(config);
        let storage = &state.storage;
        let key = "office/floor.wam";
        storage.store(key, b"old".to_vec()).await.unwrap();
        let generation = storage.generation(key);
        let edit = storage.claim(key, generation, 0).unwrap();
        let revision = edit.revision();
        edit.commit();

        for copy in [true, false] {
            let response =
                apply_relocation(state.clone(), "office/".into(), "target".into(), "maps.test".into(), copy).await;
            assert_eq!(response.status(), StatusCode::CONFLICT);
            assert!(!root.join("target").exists());
            assert_eq!(storage.latest_revision(key), revision);
            assert_eq!(storage.generation(key), generation);
        }
        storage.save(key, generation, revision, b"edited".to_vec()).await;
        let response =
            apply_relocation(state.clone(), "office/".into(), "target".into(), "maps.test".into(), false).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(storage.load("target/floor.wam").await.unwrap(), b"edited");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn patch_cannot_discard_an_acknowledged_room_edit_waiting_for_storage() {
        let root = std::env::temp_dir().join(format!("wa-patch-{}", uuid::Uuid::new_v4()));
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("STORAGE_DIRECTORY".into(), root.to_string_lossy().into_owned())]
                .into_iter()
                .collect(),
        ))
        .unwrap();
        let state = AppState::new(config);
        let storage = &state.storage;
        let key = "office.wam";
        let original = Wam::fresh("./map.tmj", b"{}").to_json();
        storage.store(key, original.clone()).await.unwrap();
        let generation = storage.generation(key);
        let edit = storage.claim(key, generation, 0).unwrap();
        let revision = edit.revision();
        edit.commit();

        let request = || {
            Request::builder()
                .header(header::CONTENT_TYPE, "application/json-patch+json")
                .body(axum::body::Body::from(r#"[{"op":"add","path":"/metadata/name","value":"Office"}]"#))
                .unwrap()
        };
        assert_eq!(patch(state.clone(), key.into(), request()).await.status(), StatusCode::CONFLICT);
        assert_eq!(storage.generation(key), generation);
        assert_eq!(storage.latest_revision(key), revision);
        let mut edited: Value = serde_json::from_slice(&original).unwrap();
        edited["lastCommandId"] = json!("room-edit");
        storage.save(key, generation, revision, serde_json::to_vec(&edited).unwrap()).await;
        assert_eq!(patch(state.clone(), key.into(), request()).await.status(), StatusCode::OK);
        let stored: Value = serde_json::from_slice(&storage.load(key).await.unwrap()).unwrap();
        assert_eq!(stored["lastCommandId"], "room-edit");
        assert_eq!(stored["metadata"]["name"], "Office");
        assert_eq!(storage.latest_revision(key), revision);
        assert!(storage.claim(key, generation, revision).is_none());
        assert!(storage.claim(key, storage.generation(key), revision).is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn patch_prepares_vendor_and_validates_the_result_before_a_write() {
        let wam = Wam::fresh("./map.tmj", b"{}").to_json();
        let output = patch_document(&wam, &[json!({"op":"add","path":"/vendor/test","value":true})]).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&output).unwrap()["vendor"]["test"], true);
        let (status, body) = patch_document(&wam, &[json!({"op":"replace","path":"/mapUrl","value":42})]).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(serde_json::from_str::<Value>(&body).unwrap()["map"].is_array());
        let (_, body) = patch_document(&wam, &[json!({"op":"remove","path":"/missing"})]).unwrap_err();
        assert!(serde_json::from_str::<Value>(&body).unwrap()["patch"].is_string());
    }

    #[tokio::test]
    async fn object_move_copies_the_whole_tree_before_removing_sources() {
        let requests = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let log = requests.clone();
        let mock = axum::Router::new().fallback(move |req: Request| {
            let log = log.clone();
            async move {
                let path = req.uri().path();
                if req.method() == Method::GET {
                    let contents = if req.uri().query().unwrap_or_default().contains("prefix=old") {
                        "<Contents><Key>old/map.wam</Key></Contents><Contents><Key>old/img/a.png</Key></Contents><Contents><Key>older/keep.png</Key></Contents>"
                    } else {
                        ""
                    };
                    return format!("<ListBucketResult><IsTruncated>false</IsTruncated>{contents}</ListBucketResult>").into_response();
                }
                log.lock().push(format!("{} {path}", req.method()));
                if req.method() == Method::PUT {
                    return "<CopyObjectResult><ETag>test</ETag></CopyObjectResult>".into_response();
                }
                StatusCode::NO_CONTENT.into_response()
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
        let vars = [
            ("SECRET_KEY", "test"),
            ("AWS_URL", endpoint.as_str()),
            ("AWS_BUCKET", "maps"),
            ("AWS_ACCESS_KEY_ID", "test"),
            ("AWS_SECRET_ACCESS_KEY", "test"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let objects = Objects::from_config(&Config::load(Env::new(vars)).unwrap()).unwrap();
        let conflict = relocate_objects(&objects, "new", "old", true).await.unwrap_err();
        assert_eq!(conflict.0, StatusCode::CONFLICT);
        assert!(relocate_objects(&objects, "old", "new", false).await.unwrap());
        assert_eq!(
            *requests.lock(),
            [
                "PUT /maps/new/map.wam",
                "PUT /maps/new/img/a.png",
                "DELETE /maps/old/map.wam",
                "DELETE /maps/old/img/a.png"
            ]
        );
    }
}
