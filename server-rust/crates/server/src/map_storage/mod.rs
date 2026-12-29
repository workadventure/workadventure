//! map-storage: the map files over HTTP (serving, upload of a zip, PUT/PATCH/DELETE of single files, move, copy,
//! download, the map list, the private files of the editor), and the WAM files the rooms save. Storage uses the configured
//! S3 bucket or the local STORAGE_DIRECTORY. It has its own listener
//! (SERVER_MAP_STORAGE_PORT), the way the socle routes the map-storage host.

mod bearer;
mod digest;
mod file_rights;
pub(crate) use file_rights::MapFiles;
mod files;
mod index;
pub(crate) use index::IndexEdit;
mod mutate;
mod objects;
mod publication;
mod read;
mod tiled;

pub(crate) fn is_tiled_map(map: &serde_json::Value) -> bool {
    tiled::errors(map).is_none()
}
mod attachments;
mod upload;
mod validate;
mod versions;

use objects::Objects;
pub use versions::SharedHistory;
use versions::Versions;
pub(crate) use versions::{RevisionClaim, WamSnapshot};

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use base64::Engine;
use dashmap::DashMap;
use wa_core::wam::Wam;

use crate::AppState;
use crate::error::ErrorReport;
use crate::room_actor::RoomCmd;

const MAX_CACHED_MAP_SLOTS: usize = 1024;

pub(crate) type Refusal = (StatusCode, String);

/// A map as the editor left it (MapsManager keeps its maps in memory): it outlives its room, so that a user
/// arriving just after the last one left still gets the recent edits.
pub struct CachedMap {
    pub wam: Option<Wam>,
    pub history: SharedHistory,
    pub generation: u64,
    pub revision: u64,
}

/// Room lifetimes are independent even when two public URLs share one physical WAM.
/// Revisions and edit history remain keyed by path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MapRef {
    pub path: String,
    pub room_url: String,
}

/// A successor for the same room and WAM waits for the previous actor's cache.
pub type MapSlot = Arc<tokio::sync::Mutex<Option<CachedMap>>>;

pub(crate) type WriteGuard = tokio::sync::watch::Receiver<bool>;

pub(crate) enum SaveOutcome {
    NotWritten,
    Published { listing_changed: bool },
}

pub struct Storage {
    grants: Option<crate::grants::Grants>,
    challenges: digest::Challenges,
    uploads: upload::UploadQueue,
    // One initial notification per physical map directory, shared by reads and writes.
    announced_lists: dashmap::DashSet<String>,
    listing_reads: Arc<tokio::sync::Semaphore>,
    root: PathBuf,
    objects: Option<Objects>,
    pub(crate) coordinated: bool,
    /// Changes to the stored files and room saves never overlap.
    write: tokio::sync::Mutex<()>,
    /// Receivers belong to accepted work, never to idle rooms.
    draining: tokio::sync::watch::Sender<bool>,
    /// Per-file HTTP generations and accepted/persisted WAM revisions.
    versions: parking_lot::Mutex<Versions>,
    maps: DashMap<MapRef, MapSlot>,
}

/// An interrupted multi-key request may have already changed the bucket. Invalidate before
/// releasing the write lock so a delayed room save cannot overwrite the new objects.
struct BucketChange<'a> {
    storage: &'a Storage,
    prefixes: &'a [&'a str],
    before: Option<u64>,
}

impl Drop for BucketChange<'_> {
    fn drop(&mut self) {
        if self.before != self.storage.objects.as_ref().map(Objects::writes) {
            self.storage.invalidate(self.prefixes);
        }
    }
}

impl Storage {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_read_limit(root.into(), crate::config::DEFAULT_FS_READS)
    }

    fn with_read_limit(root: PathBuf, limit: usize) -> Self {
        Self {
            root,
            listing_reads: Arc::new(tokio::sync::Semaphore::new(limit)),
            grants: None,
            challenges: digest::Challenges::default(),
            uploads: upload::UploadQueue::new(),
            announced_lists: dashmap::DashSet::new(),
            objects: None,
            coordinated: false,
            write: tokio::sync::Mutex::new(()),
            draining: tokio::sync::watch::Sender::new(false),
            versions: parking_lot::Mutex::new(Versions::default()),
            maps: DashMap::new(),
        }
    }

    pub fn from_config(config: &crate::config::Config) -> Self {
        Self {
            grants: crate::grants::Grants::for_config(config),
            objects: Objects::from_config(config),
            coordinated: config.moderation.as_ref().is_some_and(crate::moderation_peers::Settings::coordinates_maps),
            ..Self::with_read_limit((&config.storage_directory).into(), config.max_simultaneous_fs_reads)
        }
    }

    /// Call after the listeners stop accepting requests, under the shared shutdown deadline.
    pub async fn drain(&self) {
        self.draining.send_replace(true);
        self.draining.closed().await;
    }

    pub(crate) fn track_write(&self) -> WriteGuard {
        self.draining.subscribe()
    }

    fn spawn_write<T: Send + 'static>(
        &self,
        task: impl Future<Output = T> + Send + 'static,
    ) -> tokio::task::JoinHandle<T> {
        let guard = self.track_write();
        tokio::spawn(async move {
            let result = task.await;
            drop(guard);
            result
        })
    }

    async fn finish_mutation(&self, task: impl Future<Output = Response> + Send + 'static) -> Response {
        self.spawn_write(task).await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
    }

    pub fn generation(&self, rel: &str) -> u64 {
        self.versions.lock().generation(rel.trim_start_matches('/'))
    }

    pub fn map_slot(&self, map: &MapRef) -> MapSlot {
        let slot = self.maps.entry(map.clone()).or_default().clone();
        self.sweep_idle_map_slots();
        slot
    }

    pub(crate) fn sweep_idle_map_slots(&self) {
        if self.maps.len() > MAX_CACHED_MAP_SLOTS {
            self.maps.retain(|_, slot| Arc::strong_count(slot) > 1);
        }
    }

    /// After rejecting parent segments, only disk reads also reject dots inside names.
    fn allows_asset_name(&self, path: &str) -> bool {
        self.objects.is_some() || !path.contains("..")
    }

    /// A storage path, or None if it climbs out of the root.
    pub fn path(&self, rel: &str) -> Option<PathBuf> {
        resolve(&self.root, rel)
    }

    async fn load(&self, rel: &str) -> std::io::Result<Vec<u8>> {
        let path = self.path(rel).ok_or(std::io::ErrorKind::InvalidInput)?;
        match &self.objects {
            Some(objects) => objects.get(rel).await,
            None => tokio::fs::read(path).await,
        }
    }

    async fn store(&self, rel: &str, bytes: impl Into<Bytes>) -> std::io::Result<()> {
        let bytes = bytes.into();
        let path = self.path(rel).ok_or(std::io::ErrorKind::InvalidInput)?;
        match &self.objects {
            Some(objects) => objects.put(rel, bytes).await,
            None => {
                tokio::task::spawn_blocking(move || write_atomic(&path, &bytes)).await.map_err(std::io::Error::other)?
            }
        }
    }

    /// None when absent or unreadable. Log failures other than missing files.
    pub async fn read(&self, rel: &str) -> Option<Vec<u8>> {
        match self.load(rel).await {
            Ok(b) => Some(b),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(%rel, error = %e, "could not read a storage file");
                }
                None
            }
        }
    }

    /// The newest revision successfully persisted.
    pub fn revision(&self, rel: &str) -> u64 {
        self.versions.lock().revisions.get(rel.trim_start_matches('/')).map_or(0, |state| state.written)
    }

    /// The newest edit accepted from any room using this physical WAM file.
    pub fn latest_revision(&self, rel: &str) -> u64 {
        self.versions.lock().revisions.get(rel.trim_start_matches('/')).map_or(0, |state| state.claimed)
    }

    /// Reserves the next physical-file revision if this room's copy is still current.
    pub(crate) fn claim(self: &Arc<Self>, rel: &str, generation: u64, base: u64) -> Option<RevisionClaim> {
        self.path(rel)?;
        let guard = self.track_write();
        if *guard.borrow() {
            return None;
        }
        let key = rel.trim_start_matches('/').to_owned();
        let revision = base.checked_add(1)?;
        {
            let mut versions = self.versions.lock();
            if versions.is_reserved(&key) || versions.generation(&key) != generation {
                return None;
            }
            let state = versions.revisions.entry(key.clone()).or_default();
            if state.patching || state.claimed != base {
                return None;
            }
            state.claimed = revision;
        }
        Some(RevisionClaim {
            storage: self.clone(),
            rel: key,
            generation,
            base,
            revision,
            committed: false,
            editor: Default::default(),
            added_files: Vec::new(),
            removed_files: Vec::new(),
            removal_origins: Default::default(),
            removed_resources: Vec::new(),
            created: None,
            guard,
        })
    }

    /// Aliases can point to arbitrary assets. Bound reads before attempting WAM validation.
    pub(crate) async fn read_wam_bytes(&self, path: &str) -> Option<Vec<u8>> {
        if path.ends_with(".wam") {
            return self.read(path).await;
        }
        self.read_limited(path, crate::room_map::MAX_MAP).await.ok().flatten()
    }

    /// Rooms may use an acknowledged edit while disk or S3 is still saving it.
    /// HTTP file reads continue to serve only persisted content.
    pub async fn read_versioned(&self, rel: &str) -> (u64, u64, Option<Bytes>) {
        let key = rel.trim_start_matches('/');
        let pending = || Some(self.versions.lock().revisions.get(key)?.pending.as_ref()?.snapshot.clone());
        if let Some(edit) = pending() {
            return (edit.generation, edit.revision, Some(edit.bytes));
        }
        if self.coordinated {
            return self.read_shared(key).await;
        }
        let (generation, revision) = {
            let _guard = self.write.lock().await;
            let mut versions = self.versions.lock();
            let generation = versions.generation(key);
            let revision = versions.revisions.get(key).map_or(0, |state| state.written);
            (generation, revision)
        };
        let bytes = self.read_wam_bytes(rel).await;
        // An edit can be accepted while this read waits for storage.
        if let Some(edit) = pending() {
            return (edit.generation, edit.revision, Some(edit.bytes));
        }
        (generation, revision, bytes.map(Bytes::from))
    }

    /// Writes a claimed revision only if the file generation is unchanged and no newer claim superseded it.
    /// Returns true when this write made an editor change to the map list visible.
    pub async fn save(&self, rel: &str, generation: u64, revision: u64, bytes: impl Into<Bytes>) -> bool {
        let _guard = self.write.lock().await;
        matches!(
            self.save_locked(rel, generation, revision, bytes.into()).await,
            SaveOutcome::Published { listing_changed: true }
        )
    }

    async fn save_locked(&self, rel: &str, generation: u64, revision: u64, bytes: Bytes) -> SaveOutcome {
        let key = rel.trim_start_matches('/');
        let accepted = {
            let versions = self.versions.lock();
            versions.generations.get(key) == Some(&generation)
                && versions.revisions.get(key).is_some_and(|state| {
                    revision <= state.claimed
                        && revision > state.written
                        && state.failed_revision.is_none_or(|failed| revision > failed)
                })
        };
        if !accepted {
            return SaveOutcome::NotWritten;
        }
        let result = self.save_if_current(key, bytes).await;
        {
            let mut versions = self.versions.lock();
            let state = versions.revisions.get_mut(key).expect("accepted revision exists");
            match result {
                Ok(origin) => {
                    state.origin = origin;
                    state.written = revision;
                    state.creations.retain(|(at, _)| *at > revision);
                    state.pending.take_if(|edit| edit.snapshot.revision <= revision);
                    state.failed_revision = None;
                    SaveOutcome::Published {
                        listing_changed: state.listing_revision.take_if(|changed| *changed <= revision).is_some(),
                    }
                }
                Err(error) => {
                    tracing::error!(%rel, error = %error, "could not save the WAM file");
                    if state.claimed == revision {
                        versions.advance_generation(key);
                    } else {
                        state.failed_revision = Some(revision);
                    }
                    SaveOutcome::NotWritten
                }
            }
        }
    }

    /// Holds every write, as a slow disk would (tests).
    #[doc(hidden)]
    pub async fn hold_writes(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.write.lock().await
    }

    /// A file the map editor stores (custom entity images, private files), outside the WAM.
    pub async fn put_asset(&self, rel: String, bytes: Vec<u8>) -> std::io::Result<()> {
        let _guard = self.write.lock().await;
        let _disk = self.disk_guard().await?;
        self.store(&rel, bytes).await?;
        self.forget_asset(&rel);
        Ok(())
    }

    fn forget_asset(&self, rel: &str) {
        // A replacement upload can reuse a name while the previous edit is waiting for disk.
        let mut versions = self.versions.lock();
        versions.undo.forget_matching(|path| path == rel);
        versions.copy_owners.remove(rel);
        for state in versions.revisions.values_mut() {
            state.file_changes.remove(rel);
        }
    }

    pub async fn remove_asset(&self, rel: &str) {
        let _guard = self.write.lock().await;
        self.remove_asset_locked(rel).await;
    }

    async fn remove_asset_locked(&self, rel: &str) {
        if let Some(path) = self.path(rel) {
            let removed = match &self.objects {
                Some(objects) => objects.delete(rel).await,
                None => tokio::fs::remove_file(path).await,
            };
            if let Err(e) = removed
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(%rel, error = %e, "could not remove an asset");
            }
        }
    }

    fn map_entry(bytes: &[u8]) -> Option<serde_json::Value> {
        let wam = Wam::parse_checked(bytes).ok()?;
        let (areas, entities) = wam.search_counts();
        let wam = wam.into_document();
        let mut metadata = wam["metadata"].as_object().cloned().unwrap_or_default();
        metadata.insert("areasSearchable".into(), areas.into());
        metadata.insert("entitiesSearchable".into(), entities.into());
        let mut entry = serde_json::json!({"mapUrl": wam["mapUrl"], "metadata": metadata});
        if let Some(vendor) = wam.get("vendor") {
            entry["vendor"] = vendor.clone();
        }
        Some(entry)
    }

    /// A public listing must contain only paths the room picker can open.
    /// The private namespace starts at the tenant root, even on shared storage.
    fn public_map_path(path: &str) -> bool {
        path.ends_with(".wam")
            && !files::is_private_path(path)
            && !path.contains(['\\', '\0'])
            && !path.split('/').any(|part| part.starts_with(upload::STAGING_PREFIX))
    }

    // New exits default to the first room. Use directory order regardless of storage backend.
    fn sort_rooms(maps: &mut [(String, serde_json::Value)]) {
        maps.sort_unstable_by(|(a, _), (b, _)| a.split('/').cmp(b.split('/')));
    }

    /// List WAM metadata without fetching other tenants' files.
    pub async fn wam_list(&self, prefix: &str) -> std::io::Result<Vec<(String, serde_json::Value)>> {
        if let Some(objects) = &self.objects {
            use futures_util::{StreamExt, stream};
            // Fail a bucket listing error, but isolate unreadable files just like the disk walk.
            let keys = objects.list(prefix).await?;
            let mut maps = stream::iter(
                keys.into_iter().filter(|key| key.strip_prefix(prefix).is_some_and(Self::public_map_path)),
            )
            .map(|key| async move {
                let _permit = self.listing_reads.acquire().await.expect("listing semaphore stays open");
                let bytes = self.read(&key).await?;
                Self::map_entry(&bytes).map(|entry| (key, entry))
            })
            .buffer_unordered(8)
            .filter_map(std::future::ready)
            .collect::<Vec<_>>()
            .await;
            Self::sort_rooms(&mut maps);
            return Ok(maps);
        }
        let start = self.path(prefix).ok_or(std::io::ErrorKind::InvalidInput)?;
        let prefix = if prefix.is_empty() { String::new() } else { format!("{}/", prefix.trim_end_matches('/')) };
        // A disk walk reads one file at a time. Keep its slot even if the HTTP caller disconnects.
        let permit = self.listing_reads.clone().acquire_owned().await.expect("listing semaphore stays open");
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut maps = Vec::new();
            // The configured mount itself may be a link, but a tenant folder may not.
            if !prefix.is_empty() && start.is_symlink() {
                return maps;
            }
            let mut stack = vec![(start, String::new())];
            while let Some((d, parent)) = stack.pop() {
                let read = match std::fs::read_dir(&d) {
                    Ok(r) => r,
                    Err(e) => {
                        tracing::warn!(dir = %d.display(), error = %e, "cannot read a map directory");
                        continue;
                    }
                };
                for e in read.flatten() {
                    let Ok(kind) = e.file_type() else { continue };
                    let Ok(name) = e.file_name().into_string() else { continue };
                    // Disk reads reject consecutive dots anywhere in the requested path.
                    if name.contains("..") {
                        continue;
                    }
                    let path = e.path();
                    if kind.is_dir() {
                        if name.starts_with(upload::STAGING_PREFIX)
                            || name.contains('\\')
                            || (parent.is_empty() && files::is_private_path(&name))
                        {
                            continue;
                        }
                        stack.push((path, format!("{parent}{name}/")));
                        continue;
                    }
                    if !kind.is_file() || !name.ends_with(".wam") {
                        continue;
                    }
                    let rel = format!("{parent}{name}");
                    if !Self::public_map_path(&rel) {
                        continue;
                    }
                    match std::fs::read(&path).ok().and_then(|data| Self::map_entry(&data)) {
                        Some(entry) => maps.push((format!("{prefix}{rel}"), entry)),
                        None => tracing::warn!(path = %path.display(), "skipping an unreadable or invalid WAM file"),
                    }
                }
            }
            Self::sort_rooms(&mut maps);
            maps
        })
        .await
        .map_err(std::io::Error::other)
    }

    /// Runs a change of the files under `prefixes` off the runtime: no room save from before it lands after it.
    async fn change_disk<T: Send + 'static>(
        &self,
        prefixes: &[&str],
        f: impl FnOnce(&Path) -> Result<T, Refusal> + Send + 'static,
    ) -> Result<T, Refusal> {
        let _guard = self.write.lock().await;
        let root = self.root.clone();
        let disk = self.disk_guard().await.map_err(mutate::io_failure)?;
        let result = tokio::task::spawn_blocking(move || {
            let _disk = disk;
            f(&root)
        })
        .await
        .expect("storage task panicked");
        if result.is_ok() {
            self.invalidate(prefixes);
        }
        result
    }

    async fn change_objects<T>(
        &self,
        prefixes: &[&str],
        change: impl Future<Output = Result<T, Refusal>>,
    ) -> Result<T, Refusal> {
        let _guard = self.write.lock().await;
        let _disk = self.disk_guard().await.map_err(mutate::io_failure)?;
        let _bucket_change =
            BucketChange { storage: self, prefixes, before: self.objects.as_ref().map(Objects::writes) };
        let result = change.await?;
        if self.objects.is_none() {
            self.invalidate(prefixes);
        }
        Ok(result)
    }

    fn invalidate(&self, prefixes: &[&str]) {
        self.invalidate_matching(|rel| prefixes.iter().any(|prefix| concerns(prefix, rel)));
    }

    fn invalidate_matching(&self, matches: impl Fn(&str) -> bool) {
        self.invalidate_files(matches, false);
    }

    fn invalidate_files(&self, matches: impl Fn(&str) -> bool, from_peer: bool) -> Vec<String> {
        let mut versions = self.versions.lock();
        // HTTP writes can replace an attachment independently of its WAM. A delayed
        // save, rollback or undo must not act on the new occupant of that path.
        versions.undo.forget_matching(&matches);
        versions.copy_owners.retain(|path, _| !matches(path));
        for state in versions.revisions.values_mut() {
            state.file_changes.retain(|path, _| !matches(path));
        }
        let changed: Vec<String> = versions.generations.keys().filter(|rel| matches(rel)).cloned().collect();
        let mut deferred = Vec::new();
        for rel in changed {
            // A delayed notification may describe the very version we edited.
            // Let the conditional save decide whether that version is still current.
            if from_peer && self.coordinated && versions.revisions.get(&rel).is_some_and(|s| s.pending.is_some()) {
                deferred.push(rel);
                continue;
            }
            versions.advance_generation(&rel);
        }
        deferred
    }
}

/// USE_DOMAIN_NAME_IN_PATH (PathMapper): each tenant's files under the folder of its domain. The domain of a
/// request: for the authenticated REST calls `X-Map-Storage-Host`, then `X-Forwarded-Host`, then `Host`; for reads
/// `X-Forwarded-Host`, then `Host` (Express's `req.hostname` behind a trusted proxy). Without the option: "".
// The ingress sets X-Forwarded-Host; X-Map-Storage-Host only matters to the authenticated calls (the admin's).
pub(crate) fn domain_dir(state: &AppState, headers: &HeaderMap, rest: bool) -> Option<String> {
    if !state.config.use_domain_name_in_path {
        return Some(String::new());
    }
    domain_folder(if rest { request_domain(headers) } else { request_hostname(headers) })
}

// Authentication and write notifications must address the same world, including a forwarded port.
fn request_domain(headers: &HeaderMap) -> &str {
    crate::http::first_hop(headers, "x-map-storage-host")
        .or_else(|| crate::http::first_hop(headers, "x-forwarded-host"))
        .unwrap_or_else(|| request_hostname(headers))
}

fn request_hostname(headers: &HeaderMap) -> &str {
    let get = |name: &str| crate::http::first_hop(headers, name);
    let host = get("x-forwarded-host").or_else(|| get("host")).unwrap_or_default();
    host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|c| c.is_ascii_digit())).map_or(host, |(host, _)| host)
}

pub(crate) fn invalid_domain() -> Response {
    (StatusCode::BAD_REQUEST, "Invalid domain").into_response()
}

/// The folder of a domain (the port dropped), refused if it could climb out.
pub fn domain_folder(host: &str) -> Option<String> {
    let domain = host
        .rsplit_once(':')
        .filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
        .map_or(host, |(h, _)| h)
        .to_ascii_lowercase();
    (!domain.is_empty() && domain != "." && !domain.contains("..") && !domain.contains('/') && !domain.contains('\\'))
        .then(|| format!("{domain}/"))
}

/// The world folder of a map (mapPathUsingDomainWithPrefix with the map's host): with USE_DOMAIN_NAME_IN_PATH the
/// folder of the WAM URL's host, where the editor's files go and are served from; else the root.
pub fn world_folder(config: &crate::config::Config, wam_url: &str) -> String {
    if !config.use_domain_name_in_path {
        return String::new();
    }
    reqwest::Url::parse(wam_url).ok().and_then(|u| domain_folder(u.host_str()?)).unwrap_or_default()
}

/// The storage key of a WAM URL, as the rooms and the private files find it (mapPathUsingUrl): its path
/// without its public mount, under the folder of its host with USE_DOMAIN_NAME_IN_PATH.
pub fn wam_key_of_url(config: &crate::config::Config, url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let dir = if config.use_domain_name_in_path { domain_folder(parsed.host_str()?)? } else { String::new() };
    storage_key(&url_prefix(config, &parsed)?, &dir, &files::served_path(parsed.path()))
}

/// A proxy may strip the public mount before forwarding to an unprefixed storage service.
pub(crate) fn url_prefix(config: &crate::config::Config, url: &reqwest::Url) -> Option<String> {
    if config.map_storage_prefix.is_empty()
        && let Some(public) = &config.public_map_storage_url
        && public.origin() == url.origin()
    {
        return files::decode(public.path().trim_end_matches('/'));
    }
    files::decode(&config.map_storage_prefix)
}

fn strip_mount<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    path.strip_prefix(prefix).filter(|rest| rest.starts_with('/') || rest.is_empty())
}

pub(crate) fn within_mount(path: &str, prefix: &str) -> Option<bool> {
    Some(strip_mount(&files::decode(path)?, prefix).is_some())
}

pub(crate) fn public_mount(config: &crate::config::Config, url: &reqwest::Url) -> Option<String> {
    let public = config.public_map_storage_url.as_ref()?;
    if public.origin() != url.origin() {
        return None;
    }
    let prefix = files::decode(public.path().trim_end_matches('/'))?;
    within_mount(url.path(), &prefix)?.then_some(prefix)
}

pub(crate) fn storage_key(prefix: &str, dir: &str, path: &str) -> Option<String> {
    let path = files::decode(path)?;
    let path = strip_mount(&path, prefix).unwrap_or(&path).trim_start_matches('/');
    objects::key(&format!("{dir}{path}")).ok()
}

/// Convert a physical key to a URL path without escaping its directory separators.
pub(crate) fn encode_path(key: &str) -> percent_encoding::PercentEncode<'_> {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'/').remove(b'-').remove(b'.').remove(b'_').remove(b'~');
    utf8_percent_encode(key, ESCAPE)
}

pub(crate) fn local_storage_key(path: &str) -> Option<String> {
    objects::key(&files::decode(path)?).ok()
}

pub(crate) fn local_wam_key(path: &str) -> Option<String> {
    // LocalAdmin treats all public storage paths except Tiled rooms as potential WAMs.
    // An alias must also pass full WAM validation when its contents are loaded.
    local_storage_key(&files::served_path(path))
        .filter(|key| !key.is_empty() && !key.ends_with('/') && !key.ends_with(".tmj") && !files::is_private_path(key))
}

pub(crate) fn resolve(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel = Path::new(rel.trim_start_matches('/'));
    rel.components()
        .all(|c| matches!(c, Component::Normal(name) if !name.to_string_lossy().starts_with(upload::STAGING_PREFIX)))
        .then(|| root.join(rel))
}

/// Through a temporary file, so a reader never sees half a file.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// What happened to map files, for the rooms that use them (`prefix` matches a WAM path or a directory).
#[derive(Debug, Clone)]
pub enum MapChange {
    /// handleMapStorageUploadMapDetected: reload, and ask the users to refresh.
    Replaced(String),
    /// Exact physical keys from a file or ZIP publication, shared by all room mailboxes.
    PublishedFiles(Arc<std::collections::HashSet<String>>),
    /// handleMapStorageDeleteMapDetected: tell the users, and close their connections.
    Deleted(String),
    /// Exact files removed by a DELETE, including a partially completed batch.
    DeletedFiles(Arc<std::collections::HashSet<String>>),
}

/// Whether `rel` is the file `prefix`, or under the directory `prefix` ("" is everything).
fn concerns(prefix: &str, rel: &str) -> bool {
    let prefix = prefix.trim_start_matches('/');
    if prefix.is_empty() || prefix.ends_with('/') {
        return rel.starts_with(prefix);
    }
    rel == prefix || rel.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

impl MapChange {
    pub fn concerns(&self, wam: &str) -> bool {
        match self {
            MapChange::Replaced(prefix) | MapChange::Deleted(prefix) => concerns(prefix, wam),
            MapChange::PublishedFiles(paths) | MapChange::DeletedFiles(paths) => paths.contains(wam),
        }
    }
}

async fn notify(state: &AppState, change: MapChange) {
    tokio::join!(notify_local(state, &change), crate::moderation_peers::relay_map_change(state, &change));
}

async fn notify_local(state: &AppState, change: &MapChange) {
    let sends = state.rooms.live().into_iter().map(|room| async move {
        let _ = room.send(RoomCmd::MapFiles(change.clone())).await;
    });
    futures_util::future::join_all(sends).await;
}

pub(crate) async fn receive_map_change(state: &AppState, mut change: MapChange) {
    {
        let _guard = state.storage.write.lock().await;
        let deferred = state.storage.invalidate_files(|key| change.concerns(key), true);
        if let MapChange::PublishedFiles(paths) = &mut change {
            // A conditional save will request a refresh itself if it loses the race.
            for key in deferred {
                Arc::make_mut(paths).remove(&key);
            }
            if paths.is_empty() {
                return;
            }
        }
    }
    if matches!(change, MapChange::Deleted(_) | MapChange::DeletedFiles(_)) {
        reconcile_peer_deletion(state, &change).await;
    } else {
        notify_local(state, &change).await;
    }
}

/// Another writer may have recreated a map while this notice waited for storage.
/// Only disconnect players when storage confirms that their file is gone.
async fn reconcile_peer_deletion(state: &AppState, change: &MapChange) {
    use futures_util::{StreamExt, stream};
    use std::collections::HashSet;

    let storage = &state.storage;
    let paths: HashSet<_> = storage
        .maps
        .iter()
        .filter(|slot| Arc::strong_count(slot.value()) > 1 && change.concerns(&slot.key().path))
        .map(|slot| slot.key().path.clone())
        .collect();
    let mut checks = stream::iter(paths)
        .map(|path| async move {
            let missing = match &storage.objects {
                Some(objects) => matches!(objects.head(&path).await, Err(StatusCode::NOT_FOUND)),
                None => match storage.path(&path) {
                    Some(file) => matches!(tokio::fs::try_exists(file).await, Ok(false)),
                    None => false,
                },
            };
            (path, missing)
        })
        .buffer_unordered(8);
    let mut deleted = HashSet::new();
    let mut replaced = HashSet::new();
    while let Some((path, missing)) = checks.next().await {
        if missing {
            deleted.insert(path);
        } else {
            replaced.insert(path);
        }
    }
    if !deleted.is_empty() {
        notify_local(state, &MapChange::DeletedFiles(Arc::new(deleted))).await;
    }
    if !replaced.is_empty() {
        notify_local(state, &MapChange::PublishedFiles(Arc::new(replaced))).await;
    }
}

/// MapListService sends one update per cache regeneration, or a map path for a WAM PUT/PATCH.
pub(crate) fn web_hook(state: &AppState, domain: &str, map: Option<&str>) {
    send_map_update(state, domain, map, false);
}

fn send_map_update(state: &AppState, domain: &str, map: Option<&str>, initial: bool) {
    let env = |k: &str| state.config.raw.get(k).filter(|v| !v.is_empty()).cloned();
    let Some(url) = env("WEB_HOOK_URL") else { return };
    if matches!(env("ENABLE_WEB_HOOK").as_deref(), Some("false" | "0")) {
        return;
    }
    let directory = if state.config.use_domain_name_in_path {
        let Some(folder) = domain_folder(domain) else { return };
        folder
    } else {
        String::new()
    };
    let first = state.storage.announced_lists.insert(directory);
    if initial && !first {
        return;
    }
    let mut body = serde_json::json!({"domain": domain, "action": "update"});
    if let Some(path) = map {
        let relative = if state.config.use_domain_name_in_path {
            path.split_once('/').map_or(path, |(_, file)| file)
        } else {
            path
        };
        body["mapPath"] = relative.into();
    }
    let mut request = state.http.post(url).json(&body).timeout(std::time::Duration::from_secs(10));
    if let Some(token) = env("WEB_HOOK_API_TOKEN") {
        request = request.header(header::AUTHORIZATION, token);
    }
    let observability = state.observability.clone();
    state.storage.spawn_write(async move {
        if let Err(e) = crate::admin_api::send_for_headers(request).await.and_then(reqwest::Response::error_for_status)
        {
            let message = match e.status() {
                Some(status) => format!("Map update webhook returned HTTP {}", status.as_u16()),
                None => "Map update webhook request failed".to_owned(),
            };
            tracing::error!(error = %e.without_url(), "the map-storage web hook failed");
            observability.capture_map_error(ErrorReport::new("WebhookError", message, "map-storage.webhook"));
        }
    });
}

async fn multipart_file(mut field: axum::extract::multipart::Field<'_>, limit: usize) -> Result<Vec<u8>, Refusal> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(|e| (e.status(), e.body_text()))? {
        if chunk.len() > limit - bytes.len() {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                format!("File too large. Files should be less than {limit} bytes."),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn ping(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    if let Some(objects) = &state.storage.objects
        && !objects.health().await
    {
        return (StatusCode::SERVICE_UNAVAILABLE, "S3 unreachable").into_response();
    }
    "pong".into_response()
}

async fn live(axum::extract::State(state): axum::extract::State<AppState>) -> Response {
    if let Some(objects) = &state.storage.objects
        && !objects.live().await
    {
        return (StatusCode::SERVICE_UNAVAILABLE, "S3 connection pool wedged").into_response();
    }
    "ok".into_response()
}

async fn observe_map_request(
    axum::extract::State(telemetry): axum::extract::State<Arc<crate::observability::Observability>>,
    request: Request,
    next: Next,
) -> Response {
    if matches!(request.uri().path(), "/ping" | "/health/live") {
        return next.run(request).await;
    }
    let transaction = crate::observability::MapTransaction::start(&request, telemetry.map_trace_rate);
    let response = next.run(request).await;
    if let Some(transaction) = transaction {
        telemetry.capture_map_transaction(transaction.finish(response.status()));
    }
    if response.status().is_server_error() {
        telemetry.capture_map_error(ErrorReport::new(
            "HttpError",
            format!("HTTP {} response", response.status().as_u16()),
            "map-storage.http",
        ));
    }
    response
}

pub fn router(state: AppState) -> Router {
    let router: Router<AppState> = Router::new()
        .route("/upload", post(upload::upload))
        .route("/download", get(upload::download))
        .route("/validate", get(validate::handle))
        .route("/move", post(files::move_file))
        .route("/copy", post(files::copy_file))
        .route_layer(middleware::from_fn_with_state(state.clone(), require_auth))
        .route("/ping", get(ping))
        .route("/health/live", get(live))
        .route("/upload-endpoint", get(files::upload_endpoint))
        .route("/maps", get(files::maps))
        .route("/private/files/{*path}", get(files::private_file))
        .method_not_allowed_fallback(files::any)
        .fallback(files::any)
        // Allow form headers and the directory field in addition to the file itself.
        .layer(DefaultBodyLimit::max(state.config.max_uncompressed_size.saturating_add(1024 * 1024)))
        .layer(middleware::from_fn(cors));
    let router = if state.observability.captures_map_errors() {
        router.layer(middleware::from_fn_with_state(state.observability.clone(), observe_map_request))
    } else {
        router
    };
    // PATH_PREFIX: like the TS map-storage, the proxy normally strips it (Traefik, single-domain ingress); a proxy that
    // forwards it as is still reaches the same routes.
    let prefix = state.config.map_storage_prefix.clone();
    let router = if prefix.is_empty() || prefix == "/" { router } else { router.clone().nest(&prefix, router) };
    router.with_state(state)
}

/// `cors()` with its defaults, and `nosniff` everywhere.
async fn cors(request: Request, next: Next) -> Response {
    let preflight = (request.method() == Method::OPTIONS)
        .then(|| request.headers().get(header::ACCESS_CONTROL_REQUEST_HEADERS).cloned());
    let mut response = match preflight {
        Some(asked) => {
            let mut r = StatusCode::NO_CONTENT.into_response();
            let h = r.headers_mut();
            h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET,HEAD,PUT,PATCH,POST,DELETE"));
            if let Some(asked) = asked {
                h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, asked);
            }
            r
        }
        None => next.run(request).await,
    };
    let h = response.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    response
}

async fn require_auth(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(refused) = unauthorized(&state, &request).await {
        return refused;
    }
    next.run(request).await
}

// OriginalUri keeps the path prefix and the raw query that the client signed.
fn unauthorized<'a>(state: &'a AppState, request: &'a Request) -> impl Future<Output = Option<Response>> + 'a {
    let uri = request.extensions().get::<axum::extract::OriginalUri>().map_or(request.uri(), |original| &original.0);
    let target = uri.path_and_query().map_or("/", |path| path.as_str());
    authenticate(state, request.headers(), request.method(), target)
}

async fn authenticate(state: &AppState, headers: &HeaderMap, method: &Method, target: &str) -> Option<Response> {
    let auth = headers.get(header::AUTHORIZATION).and_then(|v| std::str::from_utf8(v.as_bytes()).ok()).unwrap_or("");
    let schemes = &state.config.map_auth;
    if let Some((user, password)) = &schemes.digest
        && state.storage.challenges.verify(auth, method.as_str(), target, user, password)
    {
        return None;
    }
    let (scheme, credentials) = auth.split_once(' ').unwrap_or_default();
    let token = credentials.trim();
    if let Some(expected) = &schemes.basic
        && scheme.eq_ignore_ascii_case("Basic")
        && base64::engine::general_purpose::STANDARD.decode(token).is_ok_and(|decoded| &decoded == expected)
    {
        return None;
    }
    if let Some(bearer) = &schemes.bearer
        && scheme.eq_ignore_ascii_case("Bearer")
        && !token.is_empty()
    {
        if bearer.token.as_deref() == Some(token) {
            return None;
        }
        // A26: another bearer may be one the admin knows, for this domain.
        if let Some(validator) = &bearer.validator
            && bearer::authorized(state, validator, request_domain(headers), token).await
        {
            return None;
        }
    }
    let mut response = (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    let headers = response.headers_mut();
    if schemes.digest.is_some() {
        headers.append(header::WWW_AUTHENTICATE, state.storage.challenges.issue());
    }
    if schemes.basic.is_some() {
        headers.append(header::WWW_AUTHENTICATE, HeaderValue::from_static(r#"Basic realm="Users""#));
    }
    if schemes.bearer.is_some() {
        headers.append(header::WWW_AUTHENTICATE, HeaderValue::from_static(r#"Bearer realm="Users""#));
    }
    Some(response)
}

/// map-storage's validation errors: `{"<file>": {"<category>": [{type, message, details}]}}`.
fn validation_error(category: &str, message: &str, details: &str) -> serde_json::Value {
    serde_json::json!({ category: [{"type": "error", "message": message, "details": details}] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn shared_disk(dir: &tempfile::TempDir) -> Arc<Storage> {
        use crate::config::{Config, Env};
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "fixture".into()),
                ("SERVER_MODERATION_TOKEN".into(), "read".into()),
                ("SERVER_MAP_CHANGE_TOKEN".into(), "maps".into()),
                ("STORAGE_DIRECTORY".into(), dir.path().to_string_lossy().into_owned()),
            ]
            .into_iter()
            .collect(),
        ))
        .unwrap();
        Arc::new(Storage::from_config(&config))
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shared_disk_keeps_a_covering_edit_after_a_delayed_notice_and_transient_error() {
        let dir = tempfile::tempdir().unwrap();
        let editor = shared_disk(&dir);
        let key = "room.wam";
        std::fs::write(dir.path().join(key), b"replacement").unwrap();
        let (generation, base, _) = editor.read_versioned(key).await;
        let publish = |revision, bytes: &[u8]| {
            editor.claim(key, generation, revision).unwrap().publish(bytes.to_vec(), 0, Default::default()).unwrap()
        };
        let first = publish(base, b"first");
        let second = publish(first.revision, b"both");
        assert_eq!(editor.invalidate_files(|path| path == key, true), [key]);
        let blocker = dir.path().join("room.wam.tmp");
        std::fs::create_dir(&blocker).unwrap();
        editor.save(key, generation, first.revision, first.bytes).await;
        std::fs::remove_dir(blocker).unwrap();
        assert_eq!(editor.read_versioned(key).await.2.unwrap(), "both");
        editor.save(key, generation, second.revision, second.bytes).await;
        assert_eq!(std::fs::read(dir.path().join(key)).unwrap(), b"both");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shared_disk_refuses_stale_saves_before_a_peer_notification() {
        let dir = tempfile::tempdir().unwrap();
        let editor = shared_disk(&dir);
        let key = "room.wam";
        let path = dir.path().join(key);
        for replacement in [Some(b"replaced".as_slice()), None] {
            std::fs::write(&path, b"initial").unwrap();
            let (generation, base, _) = editor.read_versioned(key).await;
            let claim = editor.claim(key, generation, base).unwrap();
            let snapshot = claim.publish(b"stale".to_vec(), 0, Default::default()).unwrap();
            match replacement {
                Some(bytes) => std::fs::write(&path, bytes).unwrap(),
                None => std::fs::remove_file(&path).unwrap(),
            }
            editor.save(key, generation, snapshot.revision, snapshot.bytes).await;
            assert_eq!(std::fs::read(&path).ok().as_deref(), replacement);
            assert_ne!(editor.generation(key), generation);
            assert_eq!(editor.read_versioned(key).await.2.as_deref(), replacement);
        }
    }

    #[tokio::test]
    async fn concurrent_map_lists_share_the_configured_read_limit() {
        use crate::config::{Config, Env};
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("MAX_SIMULTANEOUS_FS_READS".into(), "1".into())].into(),
        ))
        .unwrap();
        let storage = Storage::from_config(&config);
        let slot = storage.listing_reads.acquire().await.unwrap();
        let list = storage.wam_list("missing");
        tokio::pin!(list);
        std::future::poll_fn(|cx| {
            assert!(list.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        assert_eq!(storage.listing_reads.available_permits(), 0);
        drop(slot);
        assert!(list.await.unwrap().is_empty());
        assert_eq!(storage.listing_reads.available_permits(), 1);
    }

    #[tokio::test]
    async fn a_corrupt_json_file_is_never_written_over() {
        let dir = std::env::temp_dir().join(format!("wa-rust-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("c.json"), b"{not json").unwrap();
        let storage = Storage::new(dir.to_str().unwrap());
        let r = storage
            .update_json("c.json", serde_json::json!({}), |d| {
                d["x"] = 1.into();
                Ok(Some(()))
            })
            .await;
        assert!(r.is_err());
        assert_eq!(std::fs::read(dir.join("c.json")).unwrap(), b"{not json");
        // Absent: the default, then written.
        storage
            .update_json("n.json", serde_json::json!({}), |d| {
                d["x"] = 1.into();
                Ok(Some(()))
            })
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("n.json")).unwrap(), r#"{"x":1}"#);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn map_slots_evict_idle_url_caches_after_many_unique_rooms() {
        let storage = Storage::new(".");
        let active_lock = MapRef { path: "active.wam".into(), room_url: "http://play.test/~/active.wam".into() };
        let _active = storage.map_slot(&active_lock).lock_owned().await;
        for index in 0..1_025 {
            let _ = storage.map_slot(&MapRef {
                path: format!("maps/{index}.wam"),
                room_url: format!("http://play.test/~/maps/{index}.wam?x={index}"),
            });
        }
        assert!(storage.maps.contains_key(&active_lock));
        assert!(storage.maps.len() <= 1_025, "idle URL slots were not reclaimed: {}", storage.maps.len());
    }

    #[tokio::test]
    async fn version_sweeps_keep_active_maps_and_never_revive_old_writes() {
        let dir = std::env::temp_dir().join(format!("wa-versions-{}", uuid::Uuid::new_v4()));
        let storage = Arc::new(Storage::new(&dir));
        let active = storage.map_history("open.wam");
        let pending = storage.claim("pending.wam", 0, 0).unwrap();
        let patch = storage.reserve_patch("patch.wam").unwrap();
        let key = "reopened.wam";
        storage.generation(key);
        storage.invalidate(&[key]);
        let stale = storage.generation(key);
        for i in 0..4096 {
            let path = format!("maps/{i}.wam");
            let generation = storage.generation(&path);
            drop(storage.map_history(&path));
            drop(storage.claim(&path, generation, 0).unwrap());
        }
        {
            let versions = storage.versions.lock();
            assert!(versions.generations.len() <= 1024 + 3);
            assert!(versions.revisions.len() <= 1024 + 3);
        }
        assert!(Arc::ptr_eq(&active, &storage.map_history("/open.wam")));
        assert_eq!(storage.generation("open.wam"), 0);
        assert_eq!(storage.latest_revision("pending.wam"), 1);
        assert!(storage.reserve_patch("patch.wam").is_none());
        drop(patch);
        drop(pending);
        let fresh = storage.generation(key);
        assert!(fresh > stale);
        assert!(storage.claim(key, stale, 0).is_none());
        storage.claim(key, fresh, 0).unwrap().commit();
        storage.save(key, stale, 1, b"old".to_vec()).await;
        assert!(!dir.join(key).exists());
        storage.save(key, fresh, 1, b"new".to_vec()).await;
        assert_eq!(std::fs::read(dir.join(key)).unwrap(), b"new");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replay_is_scoped_to_the_physical_tenant_file_and_its_generation() {
        let storage = Storage::new(".");
        let key = "team.test/maps/a.wam";
        let history = storage.map_history(key);
        let alias = storage.map_history("/team.test/maps/a.wam");
        let other = storage.map_history("other.test/maps/a.wam");
        let command = |id: &str| wa_proto::messages::EditMapCommandMessage { id: id.into(), ..Default::default() };
        history.lock().record(0, 10, command("base"));
        assert_eq!(alias.lock().after(20, None), [command("base")]);
        assert!(other.lock().after(20, None).is_empty());
        other.lock().record(0, 21, command("other"));

        storage.invalidate(&[key]);
        history.lock().record(0, 30, command("stale"));
        assert!(alias.lock().after(31, None).is_empty());
        alias.lock().record(1, 40, command("replacement"));
        assert_eq!(history.lock().after(41, None), [command("replacement")]);
        assert_eq!(other.lock().after(41, None), [command("other")]);

        let weak = Arc::downgrade(&alias);
        drop(history);
        drop(alias);
        storage.versions.lock().sweep_idle(40 + wa_core::wam::HISTORY_MS - 1);
        assert!(weak.upgrade().is_some(), "the final edit is still replayable");
        storage.versions.lock().sweep_idle(40 + wa_core::wam::HISTORY_MS);
        assert!(weak.upgrade().is_none(), "expired idle history must be reclaimed");
    }

    #[test]
    fn map_slots_follow_both_room_url_and_physical_path() {
        let storage = Storage::new(".");
        let map = MapRef { path: "maps/t.wam".into(), room_url: "https://play.test/@/world/room".into() };
        let alias = MapRef { room_url: "https://office.test/lobby".into(), ..map.clone() };
        let replacement = MapRef { path: "maps/new.wam".into(), ..map.clone() };
        let slot = storage.map_slot(&map);
        assert!(Arc::ptr_eq(&slot, &storage.map_slot(&map)));
        assert!(!Arc::ptr_eq(&slot, &storage.map_slot(&alias)));
        assert!(!Arc::ptr_eq(&slot, &storage.map_slot(&replacement)));
    }

    #[test]
    fn stale_revision_claims_are_rejected_and_dropped_claims_are_released() {
        let storage = Arc::new(Storage::new("."));
        let rel = "maps/t.wam";
        let generation = storage.generation(rel);
        let first = storage.claim(rel, generation, 0).unwrap();
        assert!(storage.claim(rel, generation, 0).is_none());
        drop(first);
        assert_eq!(storage.latest_revision(rel), 0);
        let accepted = storage.claim(rel, generation, 0).unwrap();
        assert_eq!(accepted.revision(), 1);
        accepted.commit();
        assert_eq!(storage.latest_revision(rel), 1);
        assert_eq!(storage.revision(rel), 0);
    }

    #[tokio::test]
    async fn a_patch_excludes_the_stale_revision_of_a_failed_save() {
        let file = std::env::current_exe().unwrap();
        let storage = Arc::new(Storage::new(file));
        let key = "office.wam";
        let generation = storage.generation(key);
        let edit = storage.claim(key, generation, 0).unwrap();
        edit.mark_listing_change();
        edit.commit();
        let history = storage.map_history(key);
        history.lock().record(generation, 1, Default::default());
        assert!(!storage.save(key, generation, 1, vec![]).await);
        assert!(history.lock().after(2, None).is_empty());
        assert_eq!(storage.latest_revision(key), 0);
        let current = storage.generation(key);
        assert_ne!(current, generation);
        let guard = storage.reserve_patch(key).unwrap();
        assert!(storage.claim(key, current, 1).is_none());
        assert!(storage.claim(key, current, 0).is_none());
        drop(guard);
        assert!(storage.claim(key, current, 0).is_some());
    }

    #[tokio::test]
    async fn shutdown_tracks_a_claim_through_publication_without_waiting_for_idle_rooms() {
        use futures_util::FutureExt;
        let dir = std::env::temp_dir().join(format!("wa-drain-{}", uuid::Uuid::new_v4()));
        let storage = Arc::new(Storage::new(&dir));
        let key = "room.wam";
        let room = MapRef { path: key.into(), room_url: "https://play.test/~/room.wam".into() };
        let _active = storage.map_slot(&room).lock_owned().await;
        let generation = storage.generation(key);
        let claim = storage.claim(key, generation, 0).unwrap();
        let mut drain = std::pin::pin!(storage.drain());
        assert!(drain.as_mut().now_or_never().is_none());
        assert!(storage.claim("new.wam", 0, 0).is_none());
        let edit = claim.publish(b"accepted".to_vec(), 0, Default::default()).unwrap();
        assert!(drain.as_mut().now_or_never().is_none());
        storage.save(key, generation, edit.revision, edit.bytes).await;
        assert!(drain.as_mut().now_or_never().is_some());
        assert_eq!(storage.read(key).await.unwrap(), b"accepted");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn saving_an_older_revision_keeps_the_newer_accepted_map_visible_to_rooms() {
        let dir = std::env::temp_dir().join(format!("wa-pending-{}", uuid::Uuid::new_v4()));
        let storage = Arc::new(Storage::new(&dir));
        let key = "room.wam";
        let generation = storage.generation(key);
        let history = storage.map_history(key);
        let edit = |base, id: &str| {
            storage
                .claim(key, generation, base)
                .unwrap()
                .publish(
                    id.as_bytes().to_vec(),
                    base,
                    wa_proto::messages::EditMapCommandMessage { id: id.to_owned(), ..Default::default() },
                )
                .unwrap()
        };
        let first = edit(0, "first");
        let second = edit(1, "second");
        storage.save(key, generation, first.revision, first.bytes).await;
        assert_eq!(storage.read(key).await.unwrap(), b"first");
        let (current, revision, bytes) = storage.read_versioned(key).await;
        assert_eq!((current, revision), (generation, second.revision));
        assert_eq!(bytes.unwrap(), second.bytes);
        let replay = history.lock().after(2, None);
        assert_eq!(replay.iter().map(|cmd| cmd.id.as_str()).collect::<Vec<_>>(), ["first", "second"]);
        storage.save(key, generation, second.revision, second.bytes).await;
        assert!(storage.versions.lock().revisions[key].pending.is_none());
        assert_eq!(storage.read(key).await.unwrap(), b"second");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn failed_room_snapshot_cannot_overwrite_an_alias_reusing_the_same_revision() {
        let dir = std::env::temp_dir().join(format!("wa-rollback-{}", uuid::Uuid::new_v4()));
        let key = "office.wam";
        let blocker = dir.join("office.wam.tmp");
        std::fs::create_dir_all(&blocker).unwrap();
        std::fs::write(dir.join(key), b"base").unwrap();
        let storage = Arc::new(Storage::new(&dir));
        let stale = storage.generation(key);
        let edit = storage.claim(key, stale, 0).unwrap();
        let revision = edit.revision();
        let snapshot = edit.publish(b"failed".to_vec(), 0, Default::default()).unwrap();
        assert_eq!(storage.read_versioned(key).await.2.as_deref(), Some(b"failed".as_slice()));
        storage.save(key, stale, revision, snapshot.bytes).await;
        std::fs::remove_dir(blocker).unwrap();

        let (fresh, base, bytes) = storage.read_versioned(key).await;
        assert_eq!(bytes.as_deref(), Some(b"base".as_slice()));
        let alias = storage.claim(key, fresh, base).unwrap();
        assert_eq!(alias.revision(), revision);
        alias.commit();
        storage.save(key, stale, revision, b"late".to_vec()).await;
        storage.save(key, fresh, revision, b"alias".to_vec()).await;
        assert!(storage.claim(key, stale, revision).is_none());
        assert_eq!(std::fs::read(dir.join(key)).unwrap(), b"alias");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn rejected_queued_edit_rolls_back_a_failed_base_and_releases_patch() {
        let storage = Arc::new(Storage::new(std::env::current_exe().unwrap()));
        let key = "office.wam";
        let generation = storage.generation(key);
        let history = storage.map_history(key);
        storage.claim(key, generation, 0).unwrap().commit();
        history.lock().record(generation, 1, Default::default());
        let queued = storage.claim(key, generation, 1).unwrap();
        storage.save(key, generation, 1, vec![]).await;
        assert!(storage.reserve_patch(key).is_none());
        drop(queued);
        assert_eq!(storage.latest_revision(key), storage.revision(key));
        assert_ne!(storage.generation(key), generation);
        assert!(history.lock().after(2, None).is_empty());
        assert!(storage.reserve_patch(key).is_some());
    }

    #[tokio::test]
    async fn committed_queued_edit_can_still_persist_a_failed_base_and_its_listing_change() {
        let dir = std::env::temp_dir().join(format!("wa-queued-save-{}", uuid::Uuid::new_v4()));
        let blocker = dir.join("office.wam.tmp");
        std::fs::create_dir_all(&blocker).unwrap();
        let storage = Arc::new(Storage::new(&dir));
        let key = "office.wam";
        let generation = storage.generation(key);
        let edit = storage.claim(key, generation, 0).unwrap();
        edit.mark_listing_change();
        edit.commit();
        let queued = storage.claim(key, generation, 1).unwrap();
        storage.save(key, generation, 1, vec![]).await;
        std::fs::remove_dir(blocker).unwrap();
        queued.commit();
        assert!(storage.save(key, generation, 2, b"both".to_vec()).await);
        assert_eq!(std::fs::read(dir.join(key)).unwrap(), b"both");
        assert_eq!(storage.generation(key), generation);
        assert_eq!(storage.revision(key), 2);
        assert!(storage.reserve_patch(key).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_save_that_finishes_late_never_overwrites_a_newer_one_or_an_http_change() {
        let dir = std::env::temp_dir().join(format!("wa-rust-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let storage = Arc::new(Storage::new(&dir));
        let (rel, read) = ("maps/t.wam", || std::fs::read_to_string(dir.join("maps/t.wam")).unwrap());
        let generation = storage.generation(rel);
        let first = storage.claim(rel, generation, 0).unwrap();
        let revision_1 = first.revision();
        first.mark_listing_change();
        first.commit();
        let second = storage.claim(rel, generation, revision_1).unwrap();
        let revision_2 = second.revision();
        second.commit();
        // The later edit includes the rename. Its save emits one listing notification.
        assert!(storage.save(rel, generation, revision_2, b"v12".to_vec()).await);
        assert!(!storage.save(rel, generation, revision_1, b"v11".to_vec()).await);
        assert_eq!(read(), "v12");
        assert_eq!(storage.revision(rel), revision_2);
        // Files replaced over HTTP: a save from before is dropped, whatever its revision.
        let pending = storage.claim(rel, generation, revision_2).unwrap();
        pending.mark_listing_change();
        pending.publish(b"stale".to_vec(), 0, Default::default()).unwrap();
        storage.change_disk(&["maps"], |_| Ok(())).await.unwrap();
        assert_eq!(storage.read_versioned(rel).await.2.as_deref(), Some(b"v12".as_slice()));
        assert!(!storage.save(rel, generation, revision_2 + 1, b"stale".to_vec()).await);
        assert_eq!(read(), "v12");
        let new_generation = storage.generation(rel);
        let third = storage.claim(rel, new_generation, revision_2).unwrap();
        let revision_3 = third.revision();
        third.commit();
        assert!(!storage.save(rel, new_generation, revision_3, b"v13".to_vec()).await);
        assert_eq!(read(), "v13");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
