//! Record only completed removals. A later failure must not hide them from live rooms.
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::Arc;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{StreamExt, stream};
use serde_json::Value;
use sha2::{Digest, Sha256};
use wa_core::wam::Wam;

use super::{matching_keys, object_key};
use crate::AppState;
use crate::map_storage::publication::Origin;
use crate::map_storage::versions::{AttachmentCopies, DeferredCleanup, ResourceKey, ResourceRemovals};
use crate::map_storage::{self, MapChange, Objects, SaveOutcome, Storage, WamSnapshot, files, notify};

enum RemovedUpload {
    Saved { map: String, generation: u64, editor: std::sync::Weak<crate::session::Session>, origin: Option<Origin> },
    Copy(Arc<[u8; 32]>),
}

#[derive(Default)]
struct Deletion {
    aliases: HashSet<String>,
    removed_keys: HashSet<String>,
    // A dispatched S3 DELETE can lose its response after committing.
    uncertain: Option<String>,
    files: HashMap<String, RemovedUpload>,
    resources: ResourceRemovals,
}

fn properties(wam: &Wam) -> impl Iterator<Item = &Value> {
    wam.areas().iter().flat_map(|area| area["properties"].as_array().into_iter().flatten())
}

fn resource_key(property: &Value) -> Option<ResourceKey> {
    if let Some(room) = property["serverData"]["matrixRoomId"].as_str().filter(|id| !id.is_empty()) {
        return Some(ResourceKey::MatrixRoom(room.to_owned()));
    }
    let url = property["resourceUrl"].as_str().filter(|url| !url.is_empty())?;
    Some(ResourceKey::Property { url: url.to_owned(), id: property["id"].as_str()?.to_owned() })
}

impl DeferredCleanup {
    fn new(app: &AppState, tenant: String) -> Self {
        let (rollback, receive) = tokio::sync::oneshot::channel::<(ResourceRemovals, AttachmentCopies)>();
        let state = app.clone();
        app.storage.spawn_write(async move {
            if let Ok((resources, copies)) = receive.await {
                let guard = state.storage.write.lock().await;
                let files = copies.into_iter().map(|(file, hash)| (file, RemovedUpload::Copy(hash))).collect();
                let deleted = Deletion { resources, files, ..Default::default() };
                deleted.release_unreferenced(&state, tenant, guard).await;
            }
        });
        Self { resources: HashMap::new(), copies: HashMap::new(), rollback }
    }
}

impl crate::map_storage::RevisionClaim {
    fn tenant(&self, app: &AppState) -> Option<String> {
        if app.config.use_domain_name_in_path {
            self.rel.split_once('/').map(|(domain, _)| format!("{domain}/"))
        } else {
            Some(String::new())
        }
    }

    pub(crate) fn record_created_resource(&mut self, app: &AppState, property: &Value) {
        let Some(id) = resource_key(property) else { return };
        let Some(tenant) = self.tenant(app) else { return };
        let created = self.created.get_or_insert_with(|| DeferredCleanup::new(app, tenant));
        created.resources.insert(id, property.clone());
    }

    pub(crate) async fn copy_attachment(&mut self, app: &AppState, from: &str, to: &str) -> io::Result<()> {
        let tenant = self.tenant(app).ok_or(io::ErrorKind::InvalidInput)?;
        let storage = &self.storage;
        let _guard = storage.write.lock().await;
        let _disk = storage.disk_guard().await?;
        let bytes = storage.load(&format!("{tenant}{from}")).await?;
        let path = format!("{tenant}{to}");
        let digest = match storage.load(&path).await {
            Ok(existing) if existing == bytes => {
                // Two edits can share a copy before either publishes its map snapshot.
                let versions = storage.versions.lock();
                let Some(owner) = versions.copy_owners.get(&path).and_then(std::sync::Weak::upgrade) else {
                    return Ok(());
                };
                owner
            }
            Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let digest = Arc::new(Sha256::digest(&bytes).into());
                storage.create_attachment(&path, bytes).await?;
                storage.forget_asset(&path);
                let mut versions = storage.versions.lock();
                versions.copy_owners.retain(|_, owner| owner.strong_count() > 0);
                versions.copy_owners.insert(path, Arc::downgrade(&digest));
                digest
            }
            Err(e) => return Err(e),
        };
        let created = self.created.get_or_insert_with(|| DeferredCleanup::new(app, tenant));
        created.copies.insert(to.to_owned(), digest);
        Ok(())
    }
}

impl Deletion {
    fn include_aliases(&mut self, storage: &Storage, tenant: &str) {
        let versions = storage.versions.lock();
        self.aliases.extend(
            versions
                .revisions
                .iter()
                .filter(|(key, state)| state.wam_alias && key.starts_with(tenant))
                .map(|(key, _)| key.clone()),
        );
    }

    fn is_map(&self, path: &str) -> bool {
        path.ends_with(".wam") || self.aliases.contains(path)
    }

    fn removed(&mut self, key: String, bytes: &[u8]) {
        self.removed_keys.insert(key);
        let Some(wam) = Wam::parse(bytes) else { return };
        for property in properties(&wam) {
            if property["resourceUrl"].as_str().is_none_or(str::is_empty) {
                continue;
            }
            if let Some(key) = resource_key(property) {
                self.resources.insert(key, property.clone());
            }
        }
    }

    fn has_candidates(&self) -> bool {
        !self.files.is_empty() || !self.resources.is_empty()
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
            let link = match property["type"].as_str() {
                Some("openFile") => &property["link"],
                Some("playAudio") => &property["audioLink"],
                _ => continue,
            };
            for path in link.as_str().map(files::linked_paths).unwrap_or_default() {
                // Uploads sit in a folder of two segments, under whatever prefix the link was served from.
                if let Some((start, _)) = path.rmatch_indices('/').nth(2) {
                    self.files.remove(&path[start + 1..]);
                }
            }
        }
    }

    fn preserve_shared_resources(&mut self, bytes: &[u8]) {
        let Some(wam) = Wam::parse(bytes) else {
            tracing::warn!("Keeping shared resources because a surviving WAM could not be parsed");
            self.files.clear();
            self.resources.clear();
            return;
        };
        self.preserve_files(&wam);
        for id in properties(&wam).filter_map(resource_key) {
            self.resources.remove(&id);
        }
    }

    fn checked_references(&mut self, result: io::Result<()>) {
        if let Err(error) = result {
            tracing::warn!(%error, "Keeping shared resources because surviving WAMs could not be checked");
            self.files.clear();
            self.resources.clear();
        }
    }

    async fn objects(&mut self, objects: &Objects, path: &str, tenant: &str) -> io::Result<()> {
        let target = object_key(path);
        let result = if path.ends_with(".wam") {
            self.remove_object(objects, target, None).await
        } else {
            let keys = matching_keys(objects.list_versions(&target).await?, &target, path.ends_with('/'));
            self.remove_keys(objects, keys).await
        };
        if self.has_candidates() {
            let checked = self.check_objects(objects, tenant).await;
            self.checked_references(checked);
        }
        result
    }

    async fn remove_keys(&mut self, objects: &Objects, keys: Vec<super::ListedObject>) -> io::Result<()> {
        for (key, tag) in keys {
            self.remove_object(objects, key, objects.verified_tag(tag)?).await?;
        }
        Ok(())
    }

    async fn remove_object(&mut self, objects: &Objects, key: String, listed: Option<String>) -> io::Result<()> {
        let (map, tag) = if self.is_map(&key) {
            let (bytes, observed) = objects.get_versioned(&key, None).await?;
            let observed = objects.verified_tag(observed)?;
            if listed.is_some() && listed != observed {
                return Err(io::ErrorKind::ResourceBusy.into());
            }
            (Some(bytes), observed)
        } else {
            (None, listed)
        };
        let result = match tag {
            Some(tag) => objects.delete_matching(&key, tag).await,
            None => objects.delete(&key).await,
        };
        if let Err(error) = &result {
            if error.kind() == io::ErrorKind::ResourceBusy {
                return result;
            }
            // A missing reply can follow a committed deletion. Only notify peers of a
            // removal when an independent read confirms that the key is gone.
            if !matches!(objects.head(&key).await, Err(StatusCode::NOT_FOUND)) {
                self.uncertain = Some(key);
                return result;
            }
        }
        if let Some(bytes) = map {
            self.removed(key, &bytes);
        } else {
            // A reader may still be registering an extensionless WAM alias.
            self.removed_keys.insert(key);
        }
        result
    }

    async fn check_objects(&mut self, objects: &Objects, tenant: &str) -> io::Result<()> {
        let mut keys = objects.list(tenant).await?;
        keys.retain(|key| self.is_map(key));
        let mut reads = stream::iter(keys).map(|key| async move { objects.get(&key).await }).buffer_unordered(8);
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
            if self.has_candidates()
                && kind.is_file()
                && self.is_map(&file.strip_prefix(root).expect("walk stays under storage root").to_string_lossy())
            {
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
                self.resources.clear();
                return;
            };
            self.preserve_files(&wam);
            for id in properties(&wam).filter_map(resource_key) {
                let Some(property) = self.resources.remove(&id) else { continue };
                let mut versions = storage.versions.lock();
                let Some(state) = versions.revisions.get_mut(&key).filter(|s| s.pending.is_some()) else {
                    // A failed save can roll back when the next claim is rejected during the scan.
                    self.resources.insert(id, property);
                    continue;
                };
                let deferred = state.deferred.get_or_insert_with(|| DeferredCleanup::new(app, tenant.to_owned()));
                deferred.resources.insert(id, property);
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
            Ok(m) if m.is_dir() => {
                super::inspect_disk_tree(target, true)?;
            }
            Ok(_) => {}
        }
        walk(target, |file, kind| {
            let rel = file.strip_prefix(root).expect("walk stays under storage root").to_string_lossy();
            if rel == map_storage::publication::DISK_LOCK {
                return Ok(());
            }
            if kind.is_dir() {
                if file != root {
                    std::fs::remove_dir(file)?;
                }
            } else if kind.is_file() && self.is_map(&rel) {
                let bytes = std::fs::read(file)?;
                std::fs::remove_file(file)?;
                self.removed(rel.into_owned(), &bytes);
            } else {
                std::fs::remove_file(file)?;
                if kind.is_file() {
                    self.removed_keys.insert(rel.into_owned());
                }
            }
            Ok(())
        })
    }
}

impl Storage {
    pub(crate) async fn save_edit(&self, app: &AppState, path: &str, snapshot: WamSnapshot) -> SaveOutcome {
        let WamSnapshot { generation, revision, bytes } = snapshot;
        let guard = self.write.lock().await;
        let key = path.trim_start_matches('/');
        let current = self.coordinated && self.generation(key) == generation;
        let outcome = self.save_locked(path, generation, revision, bytes).await;
        if current && self.generation(key) != generation {
            drop(guard);
            let change = MapChange::PublishedFiles(Arc::new(HashSet::from([key.to_owned()])));
            map_storage::notify_local(app, &change).await;
            return SaveOutcome::NotWritten;
        }
        if matches!(outcome, SaveOutcome::NotWritten) {
            return outcome;
        }
        let tenant = if app.config.use_domain_name_in_path {
            let Some((domain, _)) = key.split_once('/') else { return outcome };
            format!("{domain}/")
        } else {
            String::new()
        };
        let mut deleted = Deletion::default();
        let mut added = Vec::new();
        {
            let mut versions = self.versions.lock();
            if versions.generations.get(key) != Some(&generation) {
                return outcome;
            }
            let Some(state) = versions.revisions.get_mut(key) else { return outcome };
            if state.written != revision {
                return outcome;
            }
            for (path, change) in state.file_changes.extract_if(|_, change| change.revision <= revision) {
                if !change.removed {
                    added.push((path, change.editor));
                } else if let Some(file) = path.strip_prefix(&tenant) {
                    deleted.files.insert(
                        file.to_owned(),
                        RemovedUpload::Saved {
                            map: key.to_owned(),
                            generation,
                            editor: change.editor,
                            origin: change.origin,
                        },
                    );
                }
            }
            if let Some(deferred) = state.deferred.take() {
                deleted.resources = deferred.resources;
            }
            for (_, property) in state.removed_resources.extract_if(.., |(at, _)| *at <= revision) {
                if let Some(id) = resource_key(&property) {
                    deleted.resources.insert(id, property);
                }
            }
        }
        for (path, editor) in added {
            self.restore_upload_locked(key, generation, &path, &editor).await;
        }
        if !deleted.has_candidates() {
            return outcome;
        }
        deleted.release_unreferenced(app, tenant, guard).await;
        outcome
    }
}

impl Deletion {
    async fn release_unreferenced(self, app: &AppState, tenant: String, guard: tokio::sync::MutexGuard<'_, ()>) {
        let disk = match app.storage.disk_guard().await {
            Ok(disk) => disk,
            Err(error) => {
                tracing::warn!(%error, "keeping resources because storage could not be locked");
                return;
            }
        };
        let mut deleted = self;
        deleted.include_aliases(&app.storage, &tenant);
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
            let path = format!("{tenant}{file}");
            match upload {
                RemovedUpload::Saved { map, generation, editor, origin } => {
                    app.storage.retire_upload_locked(&map, generation, path, editor, origin).await;
                }
                RemovedUpload::Copy(digest) => {
                    // A later upload can replace this path while rollback is waiting for the write lock.
                    let owns_copy = app
                        .storage
                        .versions
                        .lock()
                        .copy_owners
                        .get(&path)
                        .is_some_and(|owner| owner.ptr_eq(&Arc::downgrade(&digest)));
                    if !owns_copy || Arc::strong_count(&digest) != 1 {
                        continue;
                    }
                    if app.storage.coordinated
                        && let Some(objects) = &app.storage.objects
                    {
                        if let Ok((bytes, Origin::Object(tag))) = app.storage.read_origin(&path).await
                            && <[u8; 32]>::from(Sha256::digest(&bytes)) == *digest
                            && let Err(error) = objects.delete_matching(&path, tag).await
                        {
                            tracing::warn!(%error, %path, "could not roll back an attachment copy");
                        }
                    } else if let Ok(bytes) = app.storage.load(&path).await
                        && <[u8; 32]>::from(Sha256::digest(&bytes)) == *digest
                    {
                        app.storage.remove_asset_locked(&path).await;
                    }
                }
            }
        }
        drop(disk);
        drop(guard);
        let hooks = crate::room_actor::resource_url::ResourceUrl::new(app.clone());
        for property in deleted.resources.into_values() {
            hooks.removed(&property).await;
        }
    }
}

/// Visit children before their directory, without following symlinks.
pub(in crate::map_storage) fn walk(
    start: &Path,
    mut visit: impl FnMut(&Path, std::fs::FileType) -> io::Result<()>,
) -> io::Result<()> {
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
    let domain = map_storage::request_domain(headers).to_owned();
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
    let mut deleted = Deletion::default();
    deleted.include_aliases(&state.storage, &tenant);
    let (mut deleted, result) = if let Some(objects) = &state.storage.objects {
        let result = deleted.objects(objects, &path, &tenant).await;
        (deleted, result)
    } else {
        let root = state.storage.root.clone();
        let rel = path.clone();
        let tenant = tenant.clone();
        let disk = match state.storage.disk_guard().await {
            Ok(disk) => disk,
            Err(error) => return super::io_failure(error).into_response(),
        };
        tokio::task::spawn_blocking(move || {
            let _disk = disk;
            let result = deleted.disk(&root, &rel, &tenant);
            (deleted, result)
        })
        .await
        .expect("storage task panicked")
    };
    // A reader may have opened an alias before the DELETE and still be validating its bytes.
    state.storage.invalidate_matching(|key| {
        deleted.removed_keys.contains(key)
            || deleted.uncertain.as_deref() == Some(key)
            || (result.is_ok() && !key.ends_with(".wam") && map_storage::concerns(&path, key))
    });
    deleted.check_pending(&state, &tenant);
    drop(guard);
    drop(reservation);

    if result.is_ok() || !deleted.removed_keys.is_empty() {
        map_storage::web_hook(&state, &domain, None);
    }
    if !deleted.removed_keys.is_empty() {
        notify(&state, MapChange::DeletedFiles(Arc::new(deleted.removed_keys))).await;
    }
    let hooks = crate::room_actor::resource_url::ResourceUrl::new(state);
    stream::iter(deleted.resources.into_values())
        .for_each_concurrent(10, |property| {
            let hooks = &hooks;
            async move { hooks.removed(&property).await }
        })
        .await;
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) if path.ends_with(".wam") && e.kind() == io::ErrorKind::NotFound => super::missing_wam(),
        Err(e) => super::io_failure(e).into_response(),
    }
}
