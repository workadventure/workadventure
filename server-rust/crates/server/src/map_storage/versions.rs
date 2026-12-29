use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use wa_core::wam::History;
use wa_proto::messages::EditMapCommandMessage;

use super::Storage;
use super::publication::Origin;

/// Shared between the save queue and readers until this revision reaches storage.
#[derive(Clone)]
pub(crate) struct WamSnapshot {
    pub generation: u64,
    pub revision: u64,
    pub bytes: axum::body::Bytes,
}

pub(super) struct FileChange {
    pub revision: u64,
    pub editor: Weak<crate::session::Session>,
    pub removed: bool,
    pub origin: Option<Origin>,
}

pub(super) struct PendingSave {
    pub(super) snapshot: WamSnapshot,
    _guard: tokio::sync::watch::Receiver<bool>,
}

#[derive(PartialEq, Eq, Hash)]
pub(super) enum ResourceKey {
    MatrixRoom(String),
    Property { url: String, id: String },
}

pub(super) type ResourceRemovals = HashMap<ResourceKey, serde_json::Value>;

pub(super) type AttachmentCopies = HashMap<String, Arc<[u8; 32]>>;

pub(super) struct DeferredCleanup {
    pub(super) copies: AttachmentCopies,
    pub(super) resources: ResourceRemovals,
    pub(super) rollback: tokio::sync::oneshot::Sender<(ResourceRemovals, AttachmentCopies)>,
}

impl DeferredCleanup {
    fn recheck(self) {
        let _ = self.rollback.send((self.resources, self.copies));
    }
}

#[derive(Default)]
pub(super) struct RevisionState {
    pub(super) origin: Option<super::publication::Origin>,
    // Only validated aliases participate in resource checks alongside canonical WAMs.
    pub(super) wam_alias: bool,
    pub(super) pending: Option<PendingSave>,
    // Already committed elsewhere, but temporarily protected by this file's pending snapshot.
    pub(super) deferred: Option<DeferredCleanup>,
    // A successful covering write transfers ownership to the map.
    pub(super) creations: Vec<(u64, DeferredCleanup)>,
    pub(super) claimed: u64,
    pub(super) written: u64,
    pub(super) patching: bool,
    /// A newer claim may still save this edit, or be rejected and leave it stranded.
    pub(super) failed_revision: Option<u64>,
    /// Newest edit affecting the map list. A later save may include several edits.
    pub(super) listing_revision: Option<u64>,
    // A watch channel can skip intermediate saves. Keep removals until a covering write succeeds.
    pub(super) file_changes: HashMap<String, FileChange>,
    pub(super) removed_resources: Vec<(u64, serde_json::Value)>,
}

/// Room URL locks are independent, but all aliases of a physical WAM share a replay cursor.
/// The replay window survives eviction of the parsed map and its room URL slots.
pub struct MapHistory {
    generation: u64,
    commands: History<EditMapCommandMessage>,
}

impl MapHistory {
    pub(crate) fn record(&mut self, generation: u64, now: u64, command: EditMapCommandMessage) {
        if generation == self.generation {
            self.commands.push(now, command.id.clone(), command);
        }
    }

    pub(crate) fn after(&mut self, now: u64, known: Option<&str>) -> Vec<EditMapCommandMessage> {
        self.commands.after(now, known).into_iter().cloned().collect()
    }
}

pub type SharedHistory = Arc<parking_lot::Mutex<MapHistory>>;

#[derive(Default)]
pub(super) struct Versions {
    pub(super) copy_owners: HashMap<String, Weak<[u8; 32]>>,
    pub(super) undo: super::attachments::UndoFiles,
    pub(super) generations: HashMap<String, u64>,
    // A reopened path must not reuse a generation from an evicted snapshot.
    generation_floor: u64,
    retained_after_sweep: usize,
    pub(super) revisions: HashMap<String, RevisionState>,
    reserved: HashSet<String>,
    histories: HashMap<String, SharedHistory>,
}

impl Versions {
    pub(super) fn generation(&mut self, key: &str) -> u64 {
        if let Some(&generation) = self.generations.get(key) {
            return generation;
        }
        // Batch scans even when the number of active rooms exceeds the idle cache.
        if self.generations.len() >= self.retained_after_sweep + super::MAX_CACHED_MAP_SLOTS {
            self.sweep_idle(crate::clock::monotonic_ms());
        }
        self.generations.insert(key.to_owned(), self.generation_floor);
        self.generation_floor
    }

    pub(super) fn sweep_idle(&mut self, now: u64) {
        self.histories
            .retain(|_, history| Arc::strong_count(history) > 1 || history.lock().commands.has_recent_commands(now));
        self.generations.retain(|key, generation| {
            if self.histories.contains_key(key)
                || self.revisions.get(key).is_some_and(|state| state.patching || state.claimed != state.written)
                || self.reserved.iter().any(|prefix| super::concerns(prefix, key))
            {
                return true;
            }
            self.generation_floor = self.generation_floor.max(*generation + 1);
            self.revisions.remove(key);
            false
        });
        self.retained_after_sweep = self.generations.len();
    }

    pub(super) fn is_reserved(&self, key: &str) -> bool {
        self.reserved.iter().any(|prefix| super::concerns(prefix, key))
    }

    /// After a replacement or rollback, old room snapshots must stay stale even if revision numbers repeat.
    pub(super) fn advance_generation(&mut self, key: &str) {
        let generation = self.generations.get_mut(key).expect("only tracked maps can be invalidated");
        *generation += 1;
        if let Some(state) = self.revisions.get_mut(key) {
            state.origin = None;
            state.wam_alias = false;
            state.claimed = state.written;
            state.pending = None;
            state.failed_revision = None;
            state.listing_revision = None;
            state.file_changes.clear();
            state.removed_resources.clear();
            if let Some(deferred) = state.deferred.take() {
                deferred.recheck();
            }
            for (_, creation) in state.creations.drain(..) {
                creation.recheck();
            }
        }
        if let Some(history) = self.histories.get(key) {
            let mut history = history.lock();
            history.generation = *generation;
            history.commands.clear();
        }
    }
}

impl Storage {
    pub(crate) fn register_wam_alias(&self, key: &str, generation: u64) {
        let mut versions = self.versions.lock();
        if versions.generations.get(key) == Some(&generation) {
            versions.revisions.entry(key.to_owned()).or_default().wam_alias = true;
        }
    }

    pub(crate) fn map_history(&self, rel: &str) -> SharedHistory {
        let key = rel.trim_start_matches('/');
        let mut versions = self.versions.lock();
        if let Some(history) = versions.histories.get(key) {
            return history.clone();
        }
        let generation = versions.generation(key);
        let history = Arc::new(parking_lot::Mutex::new(MapHistory { generation, commands: History::default() }));
        versions.histories.insert(key.to_owned(), history.clone());
        history
    }
}

/// A revision reserved for one WAM edit. Dropping an uncommitted claim releases it.
pub(crate) struct RevisionClaim {
    pub(super) storage: Arc<Storage>,
    pub(super) rel: String,
    pub(super) generation: u64,
    pub(super) base: u64,
    pub(super) revision: u64,
    pub(super) committed: bool,
    pub(crate) editor: Weak<crate::session::Session>,
    pub(crate) added_files: Vec<String>,
    pub(crate) removed_files: Vec<String>,
    pub(super) removal_origins: HashMap<String, Origin>,
    pub(crate) removed_resources: Vec<serde_json::Value>,
    pub(super) created: Option<DeferredCleanup>,
    pub(super) guard: tokio::sync::watch::Receiver<bool>,
}

impl RevisionClaim {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn mark_listing_change(&self) {
        let mut versions = self.storage.versions.lock();
        if versions.generations.get(&self.rel) == Some(&self.generation)
            && let Some(state) = versions.revisions.get_mut(&self.rel)
        {
            state.listing_revision = Some(self.revision);
        }
    }

    /// Record replay before exposing the revision to the next writer.
    pub(crate) fn publish(mut self, bytes: Vec<u8>, now: u64, command: EditMapCommandMessage) -> Option<WamSnapshot> {
        let snapshot = WamSnapshot { generation: self.generation, revision: self.revision, bytes: bytes.into() };
        {
            let mut versions = self.storage.versions.lock();
            if versions.generations.get(&self.rel) != Some(&self.generation) {
                return None;
            }
            if let Some(history) = versions.histories.get(&self.rel) {
                history.lock().record(self.generation, now, command);
            }
            let state = versions.revisions.get_mut(&self.rel)?;
            for (paths, removed) in [(&mut self.removed_files, true), (&mut self.added_files, false)] {
                for path in paths.drain(..) {
                    let origin = self.removal_origins.remove(&path);
                    state.file_changes.insert(
                        path,
                        FileChange { revision: self.revision, editor: self.editor.clone(), removed, origin },
                    );
                }
            }
            if let Some(created) = self.created.take() {
                state.creations.push((self.revision, created));
            }
            state.removed_resources.extend(self.removed_resources.drain(..).map(|p| (self.revision, p)));
            state.pending = Some(PendingSave { snapshot: snapshot.clone(), _guard: self.guard.clone() });
        }
        self.commit();
        Some(snapshot)
    }

    pub(crate) fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for RevisionClaim {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        if let Some(created) = self.created.take() {
            created.recheck();
        }
        let key = self.rel.trim_start_matches('/');
        let mut versions = self.storage.versions.lock();
        if versions.generations.get(key) == Some(&self.generation)
            && let Some(state) = versions.revisions.get_mut(key)
            && state.claimed == self.revision
            && state.written < self.revision
        {
            if state.failed_revision == Some(self.base) {
                versions.advance_generation(key);
            } else {
                state.claimed = self.base;
            }
        }
    }
}

// A patch must exclude every room revision, including a rolled-back save's old number.
pub(super) struct PatchGuard<'a> {
    storage: &'a Storage,
    key: &'a str,
}

impl Storage {
    pub(super) fn reserve_patch<'a>(&'a self, rel: &'a str) -> Option<PatchGuard<'a>> {
        let key = rel.trim_start_matches('/');
        let mut versions = self.versions.lock();
        versions.generation(key);
        let state = versions.revisions.entry(key.to_owned()).or_default();
        if state.patching || state.claimed != state.written {
            return None;
        }
        state.patching = true;
        Some(PatchGuard { storage: self, key })
    }
}

impl Drop for PatchGuard<'_> {
    fn drop(&mut self) {
        if let Some(state) = self.storage.versions.lock().revisions.get_mut(self.key) {
            state.patching = false;
        }
    }
}

/// Keep editor claims out of a delete, move or copy until storage invalidation finishes.
pub(super) struct PathReservation<'a, const N: usize> {
    storage: &'a Storage,
    paths: [&'a str; N],
}

impl Storage {
    pub(super) fn reserve_paths<'a, const N: usize>(&'a self, paths: [&'a str; N]) -> Option<PathReservation<'a, N>> {
        let mut versions = self.versions.lock();
        if paths.iter().any(|path| versions.reserved.contains(*path))
            || versions.revisions.iter().any(|(key, state)| {
                state.claimed != state.written && paths.iter().any(|prefix| super::concerns(prefix, key))
            })
        {
            return None;
        }
        versions.reserved.extend(paths.map(str::to_owned));
        Some(PathReservation { storage: self, paths })
    }
}

impl<const N: usize> Drop for PathReservation<'_, N> {
    fn drop(&mut self) {
        let mut versions = self.storage.versions.lock();
        for path in self.paths {
            versions.reserved.remove(path);
        }
    }
}
