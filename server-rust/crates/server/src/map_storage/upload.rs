//! `POST /upload` of a zip and `GET /download` of a directory (UploadController).

mod archive;
mod publish;

use publish::publish_files;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Weak};
use tokio::sync::{Mutex, Semaphore};

use axum::body::Bytes;
use axum::extract::{Multipart, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};
use wa_core::wam::Wam;

use super::{MapChange, Refusal, Storage, notify, validation_error};
use crate::AppState;

/// Bound buffered archives before reading multipart bodies. Once the destination is
/// known, serialize preparation and commit in arrival order for that directory.
pub(super) struct UploadQueue {
    slots: Arc<Semaphore>,
    directories: parking_lot::Mutex<HashMap<String, Weak<Mutex<()>>>>,
}

impl UploadQueue {
    pub(super) fn new() -> Self {
        Self { slots: Arc::new(Semaphore::new(4)), directories: Default::default() }
    }

    fn directory(&self, name: &str) -> Arc<Mutex<()>> {
        let mut directories = self.directories.lock();
        directories.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = directories.get(name).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        directories.insert(name.to_owned(), Arc::downgrade(&lock));
        lock
    }
}

/// A ZIP replaces a directory, so ambiguous destinations must fail before any writes.
/// Only the file counts toward this limit. The request also allows multipart framing.
pub(super) async fn read_form(mut form: Multipart, file_limit: usize) -> Result<(Option<Vec<u8>>, String), Refusal> {
    let (mut file, mut directory) = (None, None);
    while let Some(field) = form.next_field().await.map_err(|e| (e.status(), e.body_text()))? {
        match field.name() {
            Some("file") if file.is_none() => file = Some(super::multipart_file(field, file_limit).await?),
            Some("directory") if directory.is_none() => {
                directory = Some(field.text().await.map_err(|e| (e.status(), e.body_text()))?);
            }
            Some("file" | "directory") => return Err((StatusCode::BAD_REQUEST, "Duplicate upload field".into())),
            _ => {}
        }
    }
    Ok((file, directory.unwrap_or_default()))
}

pub(super) async fn upload(State(state): State<AppState>, headers: HeaderMap, form: Multipart) -> Response {
    let uploads = &state.storage.uploads;
    let slot = uploads.slots.clone().acquire_owned().await.expect("upload queue stays open");
    let limit = state.config.max_uncompressed_size;
    let (zip, directory) = match read_form(form, limit).await {
        Ok(parts) => parts,
        Err(error) => return error.into_response(),
    };
    let Some(zip) = zip else {
        return (StatusCode::BAD_REQUEST, "No file uploaded").into_response();
    };
    if directory.contains("..") {
        return (StatusCode::BAD_REQUEST, "Invalid directory").into_response();
    }
    let directory = match super::domain_dir(&state, &headers, true) {
        Some(dir) => normalize(&dir, &directory),
        None => return super::invalid_domain(),
    };
    let guard = uploads.directory(&directory).lock_owned().await;
    // A blocking task can outlive the request. Keep both permits with the work.
    let prepared = tokio::task::spawn_blocking(move || (prepare(&zip, limit), (slot, guard))).await;
    let (PreparedUpload { files, errors }, permits) = match prepared {
        Ok((Ok(prepared), permits)) => (prepared, permits),
        Ok((Err((status, message)), _)) => return (status, message).into_response(),
        Err(error) => return (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    };
    if !errors.is_empty() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    let template = match upload_template(&state, &directory, &files).await {
        Ok(template) => template,
        Err(refusal) => return refusal.into_response(),
    };
    let domain = super::request_domain(&headers).to_owned();
    // Once accepted, finish the writes, invalidations and notifications even on disconnect.
    state
        .storage
        .clone()
        .finish_mutation(async move {
            let _permits = permits;
            apply_upload(state, domain, directory, files, template).await
        })
        .await
}

async fn apply_upload(
    state: AppState,
    domain: String,
    directory: String,
    files: Vec<(String, Vec<u8>)>,
    template: Template,
) -> Response {
    let (result, changed) = unpack_files(&state.storage, &directory, files, template).await;
    if result.is_ok() {
        super::web_hook(&state, &domain, None);
    }
    // A later write can fail after a WAM was already replaced.
    if !changed.is_empty() {
        notify(&state, MapChange::PublishedFiles(std::sync::Arc::new(changed.into_iter().collect()))).await;
    }
    match result {
        Ok(()) => "File successfully uploaded.".into_response(),
        Err(refusal) => refusal.into_response(),
    }
}

enum Template {
    Default(Vec<String>),
    Admin(HashMap<String, Bytes>),
}

/// Only newly generated WAMs depend on the template service. Validate the response before
/// replacing any files, including on disk where an invalid template would otherwise lose edits.
async fn upload_template(state: &AppState, directory: &str, files: &[(String, Vec<u8>)]) -> Result<Template, Refusal> {
    use crate::config::WamTemplate;
    let url = match &state.config.wam_template {
        WamTemplate::Admin(url) => url,
        WamTemplate::Collections(urls) => return Ok(Template::Default(urls.clone())),
    };
    let names: HashSet<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    // A template can assign map-specific vendor data. Fetch in sequence, keyed by the full archive path.
    let mut templates = HashMap::new();
    let mut listed_wams: Option<HashSet<String>> = None;
    for (name, _) in files {
        let Some(base) = name.strip_suffix(".tmj") else { continue };
        let wam = format!("{base}.wam");
        if names.contains(wam.as_str()) || templates.contains_key(name) {
            continue;
        }
        let path = normalize(directory, &wam);
        if let Some(objects) = &state.storage.objects {
            // A retained WAM only needs to be listed. Publication rechecks the keys under the write lock.
            let keys = match &listed_wams {
                Some(keys) => keys,
                None => {
                    let keys = objects.list(&object_prefix(directory)).await.map_err(super::mutate::io_failure)?;
                    listed_wams.insert(keys.into_iter().filter(|key| key.ends_with(".wam")).collect())
                }
            };
            if keys.contains(&path) {
                continue;
            }
        } else {
            let full = state.storage.path(&path).ok_or((StatusCode::BAD_REQUEST, "Invalid directory".into()))?;
            match tokio::fs::metadata(full).await {
                Ok(meta) if meta.is_file() => continue,
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {}
                Err(_) => return Err((StatusCode::INTERNAL_SERVER_ERROR, "Could not check existing WAM".into())),
            }
        }
        let failed = |_| (StatusCode::INTERNAL_SERVER_ERROR, "Could not get the WAM template".to_owned());
        let bytes = state
            .http
            .get(url.clone())
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(failed)?
            .bytes()
            .await
            .map_err(failed)?;
        if Wam::parse_checked(&bytes).is_err() {
            return Err((StatusCode::INTERNAL_SERVER_ERROR, "Invalid WAM template".into()));
        }
        templates.insert(name.clone(), bytes);
    }
    Ok(Template::Admin(templates))
}

/// The zip's files, skipping directories and anything under a name starting with a dot.
fn entries(zip: &[u8], limit: usize) -> Result<Vec<(String, Vec<u8>)>, Refusal> {
    let bad = |e: zip::result::ZipError| (StatusCode::BAD_REQUEST, format!("Invalid zip file: {e}"));
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).map_err(bad)?;
    let mut files = Vec::new();
    let mut total = 0usize;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(bad)?;
        let name = entry.name().map_err(bad)?.replace('\\', "/");
        if entry.is_dir()
            || name.is_empty()
            || name.starts_with('/')
            || name.ends_with('/')
            || name.split('/').any(|s| s.starts_with('.'))
        {
            continue;
        }
        let name = if name.contains("//") { normalize("", &name) } else { name };
        let mut bytes = Vec::new();
        entry
            .by_ref()
            .take((limit - total).saturating_add(1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        total += bytes.len();
        if total > limit {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("File too large. Unzipped files should be less than {limit} bytes."),
            ));
        }
        files.push((name, bytes));
    }
    Ok(files)
}

struct PreparedUpload {
    files: Vec<(String, Vec<u8>)>,
    errors: Map<String, Value>,
}

fn prepare(zip: &[u8], limit: usize) -> Result<PreparedUpload, Refusal> {
    let files = entries(zip, limit)?;
    let errors = validate(&files)?;
    Ok(PreparedUpload { files, errors })
}

/// Only files in the same upload may satisfy a tileset reference.
fn validate(files: &[(String, Vec<u8>)]) -> Result<Map<String, Value>, Refusal> {
    // Upload replaces the directory. Only plan deletions for an unambiguous set of files.
    let available: HashSet<_> = files.iter().map(|(name, _)| name.as_str()).collect();
    if available.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "No usable files in zip archive".into()));
    }
    if available.len() != files.len() {
        return Err((StatusCode::BAD_REQUEST, "Duplicate file path in zip archive".into()));
    }
    let mut errors = Map::new();
    for (name, bytes) in files {
        if name.ends_with(".json") {
            if let Some(error) = super::validate::json_extension_error(bytes) {
                errors.insert(name.clone(), error);
            }
        } else if name.ends_with(".wam") {
            if let Err(details) = Wam::parse_checked(bytes) {
                errors.insert(name.clone(), validation_error("map", "Invalid WAM file format.", &details));
            }
        } else if name.ends_with(".tmj") {
            let dir = name.rsplit_once('/').map_or("", |(dir, _)| dir);
            let result = match super::validate::parse_map(bytes) {
                Err(error) => error,
                Ok(map) => super::validate::rules(&map, false, |image| {
                    // ZipFileFetcher uses path.normalize, which preserves a trailing slash.
                    !image.ends_with('/') && available.contains(normalize(dir, image).as_str())
                }),
            };
            if result != serde_json::json!({}) {
                errors.insert(name.clone(), result);
            }
        }
    }
    Ok(errors)
}

/// `dir` + a relative path, with `.` and `..` resolved.
fn normalize(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for p in rel.split('/') {
        match p {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// Keep room revisions and replay history for WAMs retained alongside a new TMJ.
/// Even after a partial failure, invalidate the changed files before releasing the lock.
async fn unpack_files(
    storage: &Storage,
    directory: &str,
    files: Vec<(String, Vec<u8>)>,
    template: Template,
) -> (Result<(), Refusal>, Vec<String>) {
    let _guard = storage.write.lock().await;
    let mut changed = HashSet::new();
    let result = if let Some(objects) = &storage.objects {
        unpack_objects(objects, directory, files, template, &mut changed).await
    } else {
        let Some(dir) = storage.path(directory) else {
            return (Err((StatusCode::BAD_REQUEST, "Invalid directory".into())), vec![]);
        };
        let disk = match storage.disk_guard().await {
            Ok(disk) => disk,
            Err(error) => return (Err(super::mutate::io_failure(error)), vec![]),
        };
        let root = storage.root.clone();
        let writes = tokio::task::spawn_blocking(move || {
            let _disk = disk;
            let mut paths = HashSet::new();
            let result = unpack(&root, &dir, files, &template, &mut paths);
            (result, paths)
        })
        .await;
        let (result, paths) = match writes {
            Ok(outcome) => outcome,
            Err(error) => return (Err((StatusCode::INTERNAL_SERVER_ERROR, error.to_string())), vec![]),
        };
        changed = paths;
        result
    };
    let prefix = object_prefix(directory);
    storage.invalidate_matching(|rel| rel.strip_prefix(&prefix).is_some_and(|key| changed.contains(key)));
    // A file can have an active room or a pending save only on a different replica.
    (result, changed.into_iter().map(|key| format!("{prefix}{key}")).collect())
}

/// Plan before pruning. An old file can be the parent of a new map, and an old directory
/// can become a file. Only regular files can supply a WAM retained from the previous upload.
fn unpack(
    root: &Path,
    dir: &Path,
    files: Vec<(String, Vec<u8>)>,
    template: &Template,
    changed: &mut HashSet<String>,
) -> Result<(), Refusal> {
    let io = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    // The configured storage root may be a link. Below it, replace only ordinary directories.
    let mut current = root.to_path_buf();
    for part in dir.strip_prefix(root).expect("resolved upload directory below storage root") {
        current.push(part);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err((StatusCode::CONFLICT, "Unsupported upload directory".into())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => return Err(io(error)),
        }
    }
    let mut existing = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let read = match std::fs::read_dir(&d) {
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io(e)),
        };
        for entry in read {
            let entry = entry.map_err(io)?;
            let path = entry.path();
            let kind = entry.file_type().map_err(io)?;
            if kind.is_dir() {
                check_recovery_directory(&entry.file_name()).map_err(super::mutate::io_failure)?;
                stack.push(path);
            } else if kind.is_file() {
                let rel = path.strip_prefix(dir).expect("entry below upload directory");
                let name = rel.to_str().ok_or((StatusCode::INTERNAL_SERVER_ERROR, "Invalid file name".into()))?;
                if name == super::publication::DISK_LOCK {
                    continue;
                }
                existing.push(name.replace(std::path::MAIN_SEPARATOR, "/"));
            } else {
                return Err((StatusCode::CONFLICT, "Unsupported entry in upload directory".into()));
            }
        }
    }
    let plan = plan_upload("", existing, files, template)?;
    // Stage on the destination filesystem before deleting or replacing anything.
    // The temporary tree is discarded on write errors, including out-of-space failures.
    std::fs::create_dir_all(dir).map_err(io)?;
    let staged = tempfile::Builder::new().prefix(STAGING_PREFIX).tempdir_in(dir).map_err(io)?;
    let mut names = Vec::with_capacity(plan.writes.len());
    for (name, bytes) in plan.writes {
        let path = staged.path().join(&name);
        std::fs::create_dir_all(path.parent().expect("file inside staging directory")).map_err(io)?;
        // Distinct ZIP names can alias on a case-insensitive or normalizing volume.
        let mut file = std::fs::File::create_new(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                (StatusCode::BAD_REQUEST, "Duplicate file path in zip archive".into())
            } else {
                io(error)
            }
        })?;
        file.write_all(&bytes).map_err(io)?;
        names.push(name);
    }
    publish_files(dir, staged.path(), names, plan.deletes, changed).map_err(io)
}

pub(super) fn check_recovery_directory(name: &std::ffi::OsStr) -> std::io::Result<()> {
    if name.to_string_lossy().starts_with(publish::BACKUP_PREFIX) {
        return Err(std::io::Error::new(std::io::ErrorKind::ResourceBusy, "A previous upload needs recovery"));
    }
    Ok(())
}

pub(super) const STAGING_PREFIX: &str = ".wa-upload-";

fn fresh_wam(name: &str, tmj: &[u8], template: &Template) -> Result<Wam, Refusal> {
    let map_url = format!("./{}", super::encode_path(name.rsplit('/').next().unwrap_or(name)));
    match template {
        Template::Admin(templates) => {
            // A concurrent delete must never cause another map's template to be used.
            let bytes =
                templates.get(name).ok_or((StatusCode::CONFLICT, "The stored WAM changed during upload".to_owned()))?;
            Wam::fresh_from_template(bytes, &map_url, tmj)
                .ok_or((StatusCode::INTERNAL_SERVER_ERROR, "Invalid WAM template".to_owned()))
        }
        Template::Default(urls) => Ok(Wam::fresh_with_collections(&map_url, tmj, urls)),
    }
}

fn object_prefix(directory: &str) -> String {
    if directory.is_empty() { String::new() } else { format!("{directory}/") }
}

struct UploadPlan {
    writes: Vec<(String, Vec<u8>)>,
    deletes: Vec<String>,
}

/// Keep the old WAM only if its TMJ returns without a WAM. Prepare all generated
/// files before changing storage, so a bad template leaves the directory intact.
fn plan_upload(
    prefix: &str,
    existing: impl IntoIterator<Item = String>,
    mut files: Vec<(String, Vec<u8>)>,
    template: &Template,
) -> Result<UploadPlan, Refusal> {
    let incoming: HashSet<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    let mut kept = HashSet::new();
    let mut deletes = Vec::new();
    for key in existing {
        let Some(name) = key.strip_prefix(prefix) else { continue };
        if incoming.contains(name) {
            continue;
        }
        if let Some(base) = name.strip_suffix(".wam")
            && incoming.contains(format!("{base}.tmj").as_str())
        {
            kept.insert(name.to_owned());
        } else {
            deletes.push(key);
        }
    }
    let mut generated = Vec::new();
    for (name, tmj) in &files {
        let Some(base) = name.strip_suffix(".tmj") else { continue };
        let wam = format!("{base}.wam");
        if !incoming.contains(wam.as_str()) && kept.insert(wam.clone()) {
            generated.push((wam, fresh_wam(name, tmj, template)?.to_json()));
        }
    }
    // Every TMJ has the same parents as its retained or generated WAM.
    // Neither disk nor object storage should accept a file as a parent directory.
    for name in &incoming {
        for (index, _) in name.match_indices('/') {
            let parent = &name[..index];
            if incoming.contains(parent) || kept.contains(parent) {
                return Err((StatusCode::BAD_REQUEST, "A file cannot also be a directory".into()));
            }
        }
    }
    files.extend(generated);
    Ok(UploadPlan { writes: files, deletes })
}

async fn unpack_objects(
    objects: &super::Objects,
    directory: &str,
    files: Vec<(String, Vec<u8>)>,
    template: Template,
    changed: &mut HashSet<String>,
) -> Result<(), Refusal> {
    let io = super::mutate::io_failure;
    let prefix = object_prefix(directory);
    let existing = objects.list_versions(&prefix).await.map_err(io)?;
    let (plan, existing) = {
        let prefix = prefix.clone();
        tokio::task::spawn_blocking(move || {
            let plan = plan_upload(&prefix, existing.iter().map(|(key, _)| key.clone()), files, &template)?;
            Ok::<_, Refusal>((plan, existing.into_iter().collect()))
        })
        .await
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))??
    };
    objects.publish(&prefix, existing, plan.writes, plan.deletes, changed).await.map_err(io)
}

#[derive(serde::Deserialize)]
pub(super) struct DownloadQuery {
    directory: Option<String>,
}

/// `GET /download?directory=`: the directory as a zip, paths relative to it.
pub(super) async fn download(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<DownloadQuery>,
) -> Response {
    let directory = q.directory.unwrap_or_default();
    if directory.contains("..") {
        return (StatusCode::BAD_REQUEST, "Invalid directory").into_response();
    }
    let scoped = match super::domain_dir(&state, &headers, true) {
        Some(dir) => normalize(&dir, &directory),
        None => return super::invalid_domain(),
    };
    let zipped = if state.storage.objects.is_some() {
        archive::objects(state.storage, &scoped).await
    } else {
        let Some(dir) = state.storage.path(&scoped) else {
            return (StatusCode::BAD_REQUEST, "Invalid directory").into_response();
        };
        archive::directory(dir).await
    };
    let body = match zipped {
        Ok(body) => body,
        Err(error) => {
            tracing::warn!(%error, "Could not create the map archive");
            return (StatusCode::INTERNAL_SERVER_ERROR, "Could not create the archive").into_response();
        }
    };
    let base = directory.rsplit('/').find(|part| !part.is_empty() && *part != ".").unwrap_or("map");
    let disposition = archive_disposition(base);
    ([(header::CONTENT_TYPE, "application/zip".to_owned()), (header::CONTENT_DISPOSITION, disposition)], body)
        .into_response()
}

fn archive_disposition(base: &str) -> String {
    // Quoted filenames need escaping. Send the exact UTF-8 name separately when
    // the ASCII fallback is lossy or a browser might decode literal percent escapes.
    let fallback = base.replace(|c: char| !c.is_ascii() || c.is_ascii_control(), "?");
    let quoted = fallback.replace('\\', "\\\\").replace('"', "\\\"");
    let mut disposition = format!("attachment; filename=\"{quoted}.zip\"");
    if fallback != base || base.contains('%') {
        disposition.push_str(&format!("; filename*=UTF-8''{}.zip", super::encode_path(base)));
    }
    disposition
}

fn archive_name<'a>(prefix: &str, key: &'a str) -> Option<&'a str> {
    let name = key.strip_prefix(prefix)?;
    if name.contains("__cache.json")
        || name.contains(['\\', '\0'])
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("wa-upload-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[tokio::test]
    async fn an_old_file_can_become_a_map_directory_and_a_directory_can_become_a_wam() {
        let root = temp_dir();
        std::fs::write(root.join("assets"), b"old file").unwrap();
        std::fs::create_dir_all(root.join("scene.wam/old")).unwrap();
        std::fs::write(root.join("scene.wam/old/file"), b"old data").unwrap();
        let template = Wam::fresh("./template.tmj", b"{}").to_json();
        let api = axum::Router::new().route("/template", axum::routing::get(move || async move { template }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/template", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, api).await });
        let vars =
            [("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", root.to_str().unwrap()), ("WAM_TEMPLATE_URL", url.as_str())]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
        let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
        let files = vec![("assets/office.tmj".into(), b"{}".to_vec()), ("scene.tmj".into(), b"{}".to_vec())];
        let template = upload_template(&state, "", &files).await.unwrap();
        unpack_files(&state.storage, "", files, template).await.0.unwrap();
        for (key, url) in [("assets/office.wam", "./office.tmj"), ("scene.wam", "./scene.tmj")] {
            let bytes = std::fs::read(root.join(key)).unwrap();
            assert_eq!(Wam::parse(&bytes).unwrap().map_url(), Some(url));
        }
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_tmj_only_update_preserves_pending_edits_and_invalidates_only_changed_wams() {
        let root = temp_dir();
        let storage = std::sync::Arc::new(Storage::new(&root));
        let retained = "world/desk.wam";
        std::fs::create_dir(root.join("world")).unwrap();
        for key in [retained, "world/replaced.wam", "world/deleted.wam", "other/desk.wam"] {
            storage.store(key, b"old".to_vec()).await.unwrap();
            storage.generation(key);
        }
        let replaced = crate::map_storage::local_wam_key("world//replaced.wam").unwrap();
        let previous = storage.generation(&replaced);
        let pending = storage.claim(&replaced, previous, 0).unwrap();
        let stale = pending.revision();
        pending.commit();
        let generation = storage.generation(retained);
        let edit = storage.claim(retained, generation, 0).unwrap();
        let revision = edit.revision();
        edit.commit();
        let files = vec![("desk.tmj".into(), b"{}".to_vec()), ("replaced.wam".into(), b"new".to_vec())];
        let (result, mut changed) = unpack_files(&storage, "world", files, Template::Admin(HashMap::new())).await;
        result.unwrap();
        changed.sort();
        assert_eq!(changed, ["world/deleted.wam", "world/desk.tmj", "world/replaced.wam"]);
        storage.save(&replaced, previous, stale, b"stale".to_vec()).await;
        assert_eq!(storage.load(&replaced).await.unwrap(), b"new");
        storage.save(retained, generation, revision, b"edited".to_vec()).await;
        assert_eq!(storage.load(retained).await.unwrap(), b"edited");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn rejected_disk_preflight_preserves_pending_room_edits() {
        let root = temp_dir();
        let storage = std::sync::Arc::new(Storage::new(&root));
        let rel = "other.wam";
        std::fs::write(root.join(rel), b"old").unwrap();
        let generation = storage.generation(rel);
        let claim = storage.claim(rel, generation, 0).unwrap();
        let revision = claim.revision();
        claim.commit();
        let files = vec![("missing.tmj".into(), b"{}".to_vec())];
        let (result, changed) = unpack_files(&storage, "", files, Template::Admin(HashMap::new())).await;
        assert!(changed.is_empty());
        assert!(matches!(result, Err((StatusCode::CONFLICT, _))));
        assert_eq!(std::fs::read(root.join(rel)).unwrap(), b"old");
        storage.save(rel, generation, revision, b"edited".to_vec()).await;
        assert_eq!(std::fs::read(root.join(rel)).unwrap(), b"edited");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn an_incoming_directory_cannot_displace_a_retained_wam() {
        let root = temp_dir();
        std::fs::write(root.join("scene.wam"), b"saved edits").unwrap();
        let storage = Storage::new(&root);
        let files = vec![("scene.tmj".into(), b"{}".to_vec()), ("scene.wam/asset".into(), vec![])];
        let (result, changed) = unpack_files(&storage, "", files, Template::Admin(HashMap::new())).await;
        assert!(changed.is_empty());
        assert!(matches!(result, Err((StatusCode::BAD_REQUEST, _))));
        assert_eq!(std::fs::read(root.join("scene.wam")).unwrap(), b"saved edits");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn a_failed_upload_write_preserves_edits_and_files_missing_from_the_archive() {
        let root = temp_dir();
        let storage = Storage::new(&root);
        std::fs::write(root.join("scene.wam"), b"edits").unwrap();
        std::fs::write(root.join("old.png"), b"image").unwrap();
        let generation = storage.generation("scene.wam");
        // A component too long for the filesystem fails after a valid first file.
        let files = vec![("scene.wam".into(), b"replacement".to_vec()), ("x".repeat(512), vec![])];
        let (result, changed) = unpack_files(&storage, "", files, Template::Default(vec![])).await;
        assert!(result.is_err());
        assert!(changed.is_empty());
        assert_eq!(storage.generation("scene.wam"), generation);
        assert_eq!(std::fs::read(root.join("scene.wam")).unwrap(), b"edits");
        assert_eq!(std::fs::read(root.join("old.png")).unwrap(), b"image");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn colliding_staged_files_are_rejected_before_publication() {
        let root = temp_dir();
        let storage = Storage::new(&root);
        std::fs::write(root.join("office.wam"), b"edits").unwrap();
        // Use two spellings on case-insensitive volumes. On case-sensitive volumes
        // inject a duplicate past ZIP validation to exercise the same filesystem error.
        let alias = if root.join("Office.wam").exists() { "Office.wam" } else { "office.wam" };
        let files = vec![("office.wam".into(), b"first".to_vec()), (alias.into(), b"second".to_vec())];
        let (result, changed) = unpack_files(&storage, "", files, Template::Default(vec![])).await;
        assert!(matches!(result, Err((StatusCode::BAD_REQUEST, _))));
        assert_eq!(std::fs::read(root.join("office.wam")).unwrap(), b"edits");
        assert!(changed.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_disk_publication_restores_old_edits_and_removes_new_maps() {
        let root = temp_dir();
        let staged = tempfile::tempdir_in(&root).unwrap();
        std::fs::write(root.join("scene.wam"), b"edits").unwrap();
        std::fs::write(staged.path().join("scene.wam"), b"new").unwrap();
        std::fs::create_dir(staged.path().join("new")).unwrap();
        std::fs::write(staged.path().join("new/map.wam"), b"created").unwrap();
        let mut changed = HashSet::new();
        let names = vec!["scene.wam".into(), "new/map.wam".into(), "missing.wam".into()];
        // Simulate loss of the last staged file after the earlier renames succeeded.
        let result = publish_files(&root, staged.path(), names, vec![], &mut changed);
        assert!(result.is_err());
        assert_eq!(std::fs::read(root.join("scene.wam")).unwrap(), b"edits");
        assert!(!root.join("new").exists());
        assert!(changed.is_empty());
        drop(staged);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_disk_publication_reverses_file_directory_swaps_and_deletions() {
        let root = temp_dir();
        let staged = tempfile::tempdir_in(&root).unwrap();
        std::fs::create_dir(root.join("scene.wam")).unwrap();
        std::fs::write(root.join("scene.wam/image.png"), b"image").unwrap();
        std::fs::write(root.join("maps"), b"old file").unwrap();
        std::fs::write(root.join("removed.wam"), b"saved").unwrap();
        std::fs::create_dir(staged.path().join("maps")).unwrap();
        std::fs::write(staged.path().join("maps/new.wam"), b"new").unwrap();
        std::fs::write(staged.path().join("scene.wam"), b"replacement").unwrap();
        let mut changed = HashSet::new();
        let names = vec!["maps/new.wam".into(), "scene.wam".into(), "missing".into()];
        let deletes = vec!["scene.wam/image.png".into(), "maps".into(), "removed.wam".into()];
        assert!(publish_files(&root, staged.path(), names, deletes, &mut changed).is_err());
        assert_eq!(std::fs::read(root.join("scene.wam/image.png")).unwrap(), b"image");
        assert_eq!(std::fs::read(root.join("maps")).unwrap(), b"old file");
        assert_eq!(std::fs::read(root.join("removed.wam")).unwrap(), b"saved");
        assert!(changed.is_empty());
        drop(staged);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn archive_replacement_accepts_a_linked_storage_root_but_requires_ordinary_subdirectories() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let maps = temp.path().join("maps");
        std::fs::create_dir(&maps).unwrap();
        let root = temp.path().join("storage");
        symlink(&maps, &root).unwrap();
        let storage = Storage::new(root);
        let files = vec![("scene.wam".into(), b"saved".to_vec())];
        unpack_files(&storage, "world/floor", files, Template::Default(vec![])).await.0.unwrap();
        symlink("world", maps.join("alias")).unwrap();
        for directory in ["alias", "alias/floor", "alias/new"] {
            let files = vec![("scene.wam".into(), b"replacement".to_vec())];
            let (result, changed) = unpack_files(&storage, directory, files, Template::Default(vec![])).await;
            assert!(matches!(result, Err((StatusCode::CONFLICT, _))));
            assert!(changed.is_empty());
        }
        assert_eq!(std::fs::read(maps.join("world/floor/scene.wam")).unwrap(), b"saved");
        assert!(!maps.join("world/new").exists());
    }

    #[tokio::test]
    async fn a_later_upload_does_not_discard_an_unrecovered_backup() {
        let root = temp_dir();
        let backup = root.join(format!("{}test", publish::BACKUP_PREFIX));
        std::fs::create_dir(&backup).unwrap();
        std::fs::write(backup.join("scene.wam"), b"edits").unwrap();
        let files = vec![("scene.wam".into(), b"new".to_vec())];
        let (result, changed) = unpack_files(&Storage::new(&root), "", files, Template::Default(vec![])).await;
        assert!(matches!(result, Err((StatusCode::CONFLICT, _))));
        assert!(changed.is_empty());
        assert_eq!(std::fs::read(backup.join("scene.wam")).unwrap(), b"edits");
        assert!(!root.join("scene.wam").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn disk_download_round_trips_a_large_file_across_bounded_chunks() {
        use futures_util::StreamExt;

        let root = temp_dir();
        std::fs::create_dir(root.join("assets")).unwrap();
        let data: Vec<_> = (0..100_000_u32).flat_map(u32::to_le_bytes).collect();
        std::fs::write(root.join("assets/tiles.bin"), &data).unwrap();
        let mut body = archive::directory(root.clone()).await.unwrap().into_data_stream();
        let mut zip = Vec::new();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.unwrap();
            assert!(chunk.len() <= 64 * 1024);
            zip.extend_from_slice(&chunk);
        }
        assert!(zip.len() > 64 * 1024);
        assert_eq!(entries(&zip, usize::MAX).unwrap(), vec![("assets/tiles.bin".to_owned(), data)]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn staged_maps_are_not_listed_downloaded_or_addressable() {
        let root = temp_dir();
        let storage = Storage::new(&root);
        let name = format!("{STAGING_PREFIX}test");
        let staged = root.join(&name);
        std::fs::create_dir(&staged).unwrap();
        let wam = Wam::fresh("./scene.tmj", b"{}").to_json();
        std::fs::write(staged.join("scene.wam"), &wam).unwrap();
        std::fs::write(root.join("live.wam"), &wam).unwrap();
        assert!(storage.path(&format!("{name}/scene.wam")).is_none());
        let maps = storage.wam_list("").await.unwrap();
        assert_eq!(maps.len(), 1);
        assert_eq!(maps[0].0, "live.wam");
        let body = archive::directory(root.clone()).await.unwrap();
        let zip = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        assert_eq!(entries(&zip, usize::MAX).unwrap(), vec![("live.wam".to_owned(), wam)]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn object_upload_preserves_only_matching_edits_and_generates_missing_wams_per_directory() {
        let existing = ["world/a/map.wam", "world/b/map.wam", "world/gone.wam", "world/old.png", "world2/map.wam"]
            .map(str::to_owned)
            .to_vec();
        let files = vec![
            ("a/map.tmj".into(), b"{}".to_vec()),
            ("b/map.tmj".into(), b"{}".to_vec()),
            ("b/map.wam".into(), b"provided".to_vec()),
            ("c/map.tmj".into(), b"{}".to_vec()),
        ];
        let vars = [
            ("SECRET_KEY".into(), "test".into()),
            ("ENTITY_COLLECTION_URLS".into(), "https://maps.test/tiles.json,, https://maps.test/desks.json,".into()),
        ]
        .into();
        let state = AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap());
        let template = upload_template(&state, "world/", &files).await.unwrap();
        let plan = plan_upload("world/", existing, files, &template).unwrap();
        assert_eq!(plan.deletes, ["world/gone.wam", "world/old.png"]);
        assert_eq!(plan.writes.len(), 5);
        let writes: std::collections::HashMap<_, _> = plan.writes.into_iter().collect();
        assert!(!writes.contains_key("a/map.wam"));
        assert_eq!(writes["b/map.wam"].as_slice(), b"provided");
        let fresh: Value = serde_json::from_slice(&writes["c/map.wam"]).unwrap();
        assert_eq!(fresh["mapUrl"], "./map.tmj");
        assert_eq!(
            fresh["entityCollections"],
            serde_json::json!([
                {"url":"https://maps.test/tiles.json","type":"file"},
                {"url":"https://maps.test/desks.json","type":"file"}
            ])
        );
    }

    #[test]
    fn a_missing_wam_after_template_preflight_cannot_be_replaced_with_defaults() {
        let files = vec![("map.tmj".into(), b"{}".to_vec())];
        let other = Wam::fresh("./other.tmj", b"{}").to_json();
        let template = Template::Admin([("other/map.tmj".into(), Bytes::from(other))].into());
        let result = plan_upload("", vec![], files, &template);
        assert!(matches!(result, Err((StatusCode::CONFLICT, _))));
    }

    #[test]
    fn invalid_template_rejects_an_object_upload_before_any_writes() {
        let files = vec![("map.tmj".into(), b"{}".to_vec())];
        let template = Template::Admin([("map.tmj".into(), Bytes::from_static(b"invalid"))].into());
        assert!(matches!(plan_upload("", vec![], files, &template), Err((StatusCode::INTERNAL_SERVER_ERROR, _))));
        assert_eq!(object_prefix(&normalize("", "./")), "");
    }

    #[test]
    fn only_relative_files_inside_the_scoped_directory_enter_the_archive() {
        let prefix = object_prefix(&normalize("tenant/", "/./world//"));
        assert_eq!(prefix, "tenant/world/");
        for key in ["tenant/world/", "tenant/world/__cache.json", "tenant/world/../bad", "tenant/world2/map.tmj"] {
            assert_eq!(archive_name(&prefix, key), None);
        }
        assert_eq!(archive_name(&prefix, "tenant/world/sub/map.tmj"), Some("sub/map.tmj"));
    }

    #[test]
    fn a_map_with_a_missing_tileset_image_or_a_json_extension_is_refused() {
        let map = |image: &str| {
            serde_json::json!({"type":"map","tiledversion":"1.10","orientation":"orthogonal",
                "layers": [{"name":"floorLayer","type":"objectgroup","objects":[],"opacity":1,"visible":true}], "tilewidth": 32, "tileheight": 32,
                "tilesets": [{"name": "t", "image": image}]})
            .to_string()
            .into_bytes()
        };
        let files = vec![
            ("maps/ok.tmj".to_owned(), map("../assets/t.png")),
            ("assets/t.png".to_owned(), vec![1]),
            ("maps/outside.tmj".to_owned(), map("../../assets/t.png")),
            ("maps/directory.tmj".to_owned(), map("../assets/t.png/")),
            ("maps/literal.tmj".to_owned(), map("../assets/Floor + 10%.png")),
            ("assets/Floor + 10%.png".to_owned(), vec![2]),
            ("maps/missing.tmj".to_owned(), map("nope.png")),
            ("maps/map.json".to_owned(), map("../assets/t.png")),
            ("maps/bad.wam".to_owned(), b"[]".to_vec()),
        ];
        let errors = validate(&files).unwrap();
        assert_eq!(errors.len(), 5, "{errors:?}");
        assert_eq!(errors["maps/directory.tmj"]["tilesets"][0]["type"], "error");
        assert_eq!(errors["maps/outside.tmj"]["tilesets"][0]["type"], "error");
        assert_eq!(errors["maps/missing.tmj"]["tilesets"][0]["type"], "error");
        assert_eq!(
            errors["maps/map.json"]["map"][0]["message"],
            r#"Invalid file extension. Maps should end with the ".tmj" extension."#
        );
        assert_eq!(errors["maps/bad.wam"]["map"][0]["message"], "Invalid WAM file format.");
        assert_eq!(normalize("maps/sub", "../../assets/./t.png"), "assets/t.png");
    }
}
