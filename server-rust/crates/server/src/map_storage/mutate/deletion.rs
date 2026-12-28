//! Record only completed removals. A later failure must not hide them from live rooms.
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::Arc;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{StreamExt, stream};
use serde_json::Value;
use wa_core::wam::Wam;

use super::{matching_keys, object_key};
use crate::AppState;
use crate::map_storage::versions::DeferredCleanup;
use crate::map_storage::{self, MapChange, Objects, Storage, WamSnapshot, notify};

struct RemovedUpload {
    map: String,
    generation: u64,
    editor: std::sync::Weak<crate::session::Session>,
}

#[derive(Default)]
struct Deletion {
    maps: HashSet<String>,
    // A dispatched S3 DELETE can lose its response after committing.
    uncertain: Option<String>,
    properties: Vec<Value>,
    files: HashMap<String, RemovedUpload>,
    matrix: HashMap<String, Value>,
}

fn properties(wam: &Wam) -> impl Iterator<Item = &Value> {
    wam.areas().iter().flat_map(|area| area["properties"].as_array().into_iter().flatten())
}

fn room_id(property: &Value) -> Option<&str> {
    property["serverData"]["matrixRoomId"].as_str().filter(|id| !id.is_empty())
}

impl Deletion {
    fn removed(&mut self, key: String, bytes: &[u8]) {
        self.maps.insert(key);
        let Some(wam) = Wam::parse(bytes) else { return };
        for property in properties(&wam) {
            if property["resourceUrl"].as_str().is_none_or(str::is_empty) {
                continue;
            }
            if let Some(id) = room_id(property) {
                self.matrix.insert(id.to_owned(), property.clone());
            } else {
                self.properties.push(property.clone());
            }
        }
    }

    fn has_candidates(&self) -> bool {
        !self.files.is_empty() || !self.matrix.is_empty()
    }

    fn preserve_files(&mut self, wam: &Wam) {
        for property in wam.area_and_entity_properties() {
            if self.files.is_empty() {
                break;
            }
            if let Some((name, kind)) = wa_core::wam::uploaded_file(property)
                && let Some(id) = property["id"].as_str()
                && let Ok(path) = wa_core::wam::uploaded_file_path(name, id, kind)
            {
                self.files.remove(&path);
            }
            // Older copies may have a new property ID but still point at the original upload.
            let (field, folder) = match property["type"].as_str() {
                Some("openFile") => ("link", "/private/files/"),
                Some("playAudio") => ("audioLink", "/assets/sounds/"),
                _ => continue,
            };
            if let Some(url) = property[field].as_str() {
                let path = crate::custom_entities::link_path(url);
                if let Some(start) = path.rfind(folder) {
                    self.files.remove(&path[start + 1..]);
                }
            }
        }
    }

    fn preserve_shared_resources(&mut self, bytes: &[u8]) {
        let Some(wam) = Wam::parse(bytes) else {
            tracing::warn!("Keeping shared resources because a surviving WAM could not be parsed");
            self.files.clear();
            self.matrix.clear();
            return;
        };
        self.preserve_files(&wam);
        for id in properties(&wam).filter_map(room_id) {
            self.matrix.remove(id);
        }
    }

    fn checked_references(&mut self, result: io::Result<()>) {
        if let Err(error) = result {
            tracing::warn!(%error, "Keeping shared resources because surviving WAMs could not be checked");
            self.files.clear();
            self.matrix.clear();
        }
    }

    async fn objects(&mut self, objects: &Objects, path: &str, tenant: &str) -> io::Result<()> {
        let target = object_key(path);
        let keys = if path.ends_with(".wam") {
            vec![target]
        } else {
            matching_keys(objects.list(&target).await?, &target, path.ends_with('/'))
        };
        let result = self.remove_keys(objects, keys).await;
        if self.has_candidates() {
            let checked = self.check_objects(objects, tenant).await;
            self.checked_references(checked);
        }
        result
    }

    async fn remove_keys(&mut self, objects: &Objects, keys: Vec<String>) -> io::Result<()> {
        for key in keys {
            if key.ends_with(".wam") {
                let bytes = objects.get(&key).await?;
                let before = objects.writes();
                if let Err(error) = objects.delete(&key).await {
                    if before != objects.writes() {
                        self.uncertain = Some(key);
                    }
                    return Err(error);
                }
                self.removed(key, &bytes);
            } else {
                objects.delete(&key).await?;
            }
        }
        Ok(())
    }

    async fn check_objects(&mut self, objects: &Objects, tenant: &str) -> io::Result<()> {
        let keys = objects.list(tenant).await?;
        let mut reads = stream::iter(keys.into_iter().filter(|key| key.ends_with(".wam")))
            .map(|key| async move { objects.get(&key).await })
            .buffer_unordered(8);
        while self.has_candidates() {
            let Some(bytes) = reads.next().await else { break };
            self.preserve_shared_resources(&bytes?);
        }
        Ok(())
    }

    fn disk(&mut self, root: &Path, path: &str, tenant: &str) -> io::Result<()> {
        // The configured storage mount may itself be a symlink. Links below it are not mounts.
        let resolved = root.is_symlink().then(|| root.canonicalize()).transpose()?;
        let root = resolved.as_deref().unwrap_or(root);
        let target = map_storage::resolve(root, path.trim_end_matches('/')).ok_or(io::ErrorKind::InvalidInput)?;
        if target.ancestors().skip(1).take_while(|parent| parent.starts_with(root)).any(Path::is_symlink) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let result = self.remove_disk(root, &target, path);
        if self.has_candidates() && (result.is_err() || path != tenant) {
            self.check_disk(root, tenant);
        }
        result
    }

    fn check_disk(&mut self, root: &Path, tenant: &str) {
        let checked = walk(&root.join(tenant), |file, kind| {
            if self.has_candidates() && kind.is_file() && file.extension().is_some_and(|ext| ext == "wam") {
                self.preserve_shared_resources(&std::fs::read(file)?);
            }
            Ok(())
        });
        self.checked_references(checked);
    }

    fn check_pending(&mut self, app: &AppState, tenant: &str) {
        if !self.has_candidates() {
            return;
        }
        let storage = &app.storage;
        let pending: Vec<_> = storage
            .versions
            .lock()
            .revisions
            .iter()
            .filter(|(key, _)| key.starts_with(tenant))
            .filter_map(|(key, state)| Some((key.clone(), state.pending.as_ref()?.snapshot.bytes.clone())))
            .collect();
        for (key, bytes) in pending {
            let Some(wam) = Wam::parse(&bytes) else {
                self.files.clear();
                self.matrix.clear();
                return;
            };
            self.preserve_files(&wam);
            for id in properties(&wam).filter_map(room_id) {
                let Some(property) = self.matrix.remove(id) else { continue };
                let mut versions = storage.versions.lock();
                let Some(state) = versions.revisions.get_mut(&key).filter(|s| s.pending.is_some()) else {
                    // A failed save can roll back when the next claim is rejected during the scan.
                    self.matrix.insert(id.to_owned(), property);
                    continue;
                };
                let deferred = state.deferred.get_or_insert_with(|| {
                    let (rollback, receive) = tokio::sync::oneshot::channel();
                    let app = app.clone();
                    let tenant = tenant.to_owned();
                    storage.spawn_write(async move {
                        if let Ok(matrix) = receive.await {
                            let guard = app.storage.write.lock().await;
                            let deleted = Deletion { matrix, ..Default::default() };
                            deleted.release_unreferenced(&app, tenant, guard).await;
                        }
                    });
                    DeferredCleanup { rooms: HashMap::new(), rollback }
                });
                deferred.rooms.insert(id.to_owned(), property);
            }
        }
    }

    fn remove_disk(&mut self, root: &Path, target: &Path, path: &str) -> io::Result<()> {
        match std::fs::symlink_metadata(target) {
            Err(e) if !path.ends_with(".wam") && e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
            Ok(m) if !m.is_dir() && target == root => return Err(io::ErrorKind::NotADirectory.into()),
            Ok(m) if !m.is_dir() && path.ends_with('/') => return Ok(()),
            Ok(m) if m.is_dir() && path.ends_with(".wam") => return Err(io::ErrorKind::IsADirectory.into()),
            Ok(_) => {}
        }
        walk(target, |file, kind| {
            if kind.is_dir() {
                if file != root {
                    std::fs::remove_dir(file)?;
                }
            } else if kind.is_file() && file.extension().is_some_and(|ext| ext == "wam") {
                let bytes = std::fs::read(file)?;
                std::fs::remove_file(file)?;
                let rel = file.strip_prefix(root).expect("walk stays under storage root");
                self.removed(rel.to_string_lossy().into_owned(), &bytes);
            } else {
                std::fs::remove_file(file)?;
            }
            Ok(())
        })
    }
}

impl Storage {
    pub(crate) async fn save_edit(&self, app: &AppState, path: &str, snapshot: WamSnapshot) -> bool {
        let WamSnapshot { generation, revision, bytes } = snapshot;
        let guard = self.write.lock().await;
        let listing = self.save_locked(path, generation, revision, bytes).await;
        let key = path.trim_start_matches('/');
        let tenant = if app.config.use_domain_name_in_path {
            let Some((domain, _)) = key.split_once('/') else { return listing };
            format!("{domain}/")
        } else {
            String::new()
        };
        let mut deleted = Deletion::default();
        let mut added = Vec::new();
        {
            let mut versions = self.versions.lock();
            if versions.generations.get(key) != Some(&generation) {
                return listing;
            }
            let Some(state) = versions.revisions.get_mut(key) else { return listing };
            if state.written != revision {
                return listing;
            }
            for (path, change) in state.file_changes.extract_if(|_, change| change.revision <= revision) {
                if !change.removed {
                    added.push((path, change.editor));
                } else if let Some(file) = path.strip_prefix(&tenant) {
                    deleted.files.insert(
                        file.to_owned(),
                        RemovedUpload { map: key.to_owned(), generation, editor: change.editor },
                    );
                }
            }
            if let Some(deferred) = state.deferred.take() {
                deleted.matrix = deferred.rooms;
            }
            for (_, property) in state.removed_rooms.extract_if(.., |(at, _)| *at <= revision) {
                if let Some(id) = room_id(&property) {
                    deleted.matrix.insert(id.to_owned(), property);
                }
            }
        }
        for (path, editor) in added {
            self.restore_upload_locked(key, generation, &path, &editor).await;
        }
        if !deleted.has_candidates() {
            return listing;
        }
        deleted.release_unreferenced(app, tenant, guard).await;
        listing
    }
}

impl Deletion {
    async fn release_unreferenced(self, app: &AppState, tenant: String, guard: tokio::sync::MutexGuard<'_, ()>) {
        let mut deleted = self;
        if let Some(objects) = &app.storage.objects {
            let checked = deleted.check_objects(objects, &tenant).await;
            deleted.checked_references(checked);
        } else {
            let root = app.storage.root.clone();
            let tenant = tenant.clone();
            deleted = tokio::task::spawn_blocking(move || {
                match root.canonicalize() {
                    Ok(root) => deleted.check_disk(&root, &tenant),
                    Err(error) => deleted.checked_references(Err(error)),
                }
                deleted
            })
            .await
            .expect("storage task panicked");
        }
        deleted.check_pending(app, &tenant);
        for (file, upload) in deleted.files {
            app.storage
                .retire_upload_locked(&upload.map, upload.generation, format!("{tenant}{file}"), upload.editor)
                .await;
        }
        drop(guard);
        let hooks = crate::room_actor::resource_url::ResourceUrl::new(app.clone());
        for property in deleted.matrix.into_values() {
            hooks.removed(&property).await;
        }
    }
}

/// Visit children before their directory, without following symlinks.
fn walk(start: &Path, mut visit: impl FnMut(&Path, std::fs::FileType) -> io::Result<()>) -> io::Result<()> {
    let mut stack = vec![(start.to_owned(), false)];
    while let Some((path, visited)) = stack.pop() {
        let kind = std::fs::symlink_metadata(&path)?.file_type();
        if kind.is_dir() && !visited {
            let children = std::fs::read_dir(&path)?;
            stack.push((path, true));
            for child in children {
                stack.push((child?.path(), false));
            }
        } else {
            visit(&path, kind)?;
        }
    }
    Ok(())
}

pub(in crate::map_storage) async fn delete(state: AppState, path: String, headers: &HeaderMap) -> Response {
    let domain = map_storage::request_domain(headers, false).to_owned();
    let Some(tenant) = map_storage::domain_dir(&state, headers, true) else {
        return map_storage::invalid_domain();
    };
    state.storage.clone().finish_mutation(apply_delete(state, path, domain, tenant)).await
}

async fn apply_delete(state: AppState, path: String, domain: String, tenant: String) -> Response {
    let Some(reservation) = state.storage.reserve_paths([path.as_str()]) else {
        return (StatusCode::CONFLICT, "Map change pending. Retry the deletion.").into_response();
    };
    let guard = state.storage.write.lock().await;
    let (mut deleted, result) = if let Some(objects) = &state.storage.objects {
        let mut deleted = Deletion::default();
        let result = deleted.objects(objects, &path, &tenant).await;
        (deleted, result)
    } else {
        let root = state.storage.root.clone();
        let rel = path.clone();
        let tenant = tenant.clone();
        tokio::task::spawn_blocking(move || {
            let mut deleted = Deletion::default();
            let result = deleted.disk(&root, &rel, &tenant);
            (deleted, result)
        })
        .await
        .expect("storage task panicked")
    };
    state.storage.invalidate_matching(|key| deleted.maps.contains(key) || deleted.uncertain.as_deref() == Some(key));
    deleted.check_pending(&state, &tenant);
    drop(guard);
    drop(reservation);

    if result.is_ok() || !deleted.maps.is_empty() {
        map_storage::web_hook(&state, &domain, None);
    }
    if !deleted.maps.is_empty() {
        notify(&state, MapChange::DeletedFiles(Arc::new(deleted.maps))).await;
    }
    deleted.properties.extend(deleted.matrix.into_values());
    let hooks = crate::room_actor::resource_url::ResourceUrl::new(state);
    stream::iter(deleted.properties)
        .for_each_concurrent(10, |property| {
            let hooks = &hooks;
            async move { hooks.removed(&property).await }
        })
        .await;
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) if path.ends_with(".wam") && e.kind() == io::ErrorKind::NotFound => {
            (StatusCode::INTERNAL_SERVER_ERROR, "File not found").into_response()
        }
        Err(e) => super::io_failure(e).into_response(),
    }
}
