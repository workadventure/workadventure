use std::collections::HashMap;
use std::sync::Arc;

use super::Storage;

#[derive(Clone, Copy, Default)]
pub(super) struct RevisionState {
    pub(super) claimed: u64,
    pub(super) written: u64,
    pub(super) patching: bool,
    /// Newest edit affecting the map list. A later save may include several edits.
    pub(super) listing_revision: Option<u64>,
}

#[derive(Default)]
pub(super) struct Versions {
    pub(super) generations: HashMap<String, u64>,
    pub(super) revisions: HashMap<String, RevisionState>,
}

/// A revision reserved for one WAM edit. Dropping an uncommitted claim releases it.
pub(crate) struct RevisionClaim {
    pub(super) storage: Arc<Storage>,
    pub(super) rel: String,
    pub(super) generation: u64,
    pub(super) base: u64,
    pub(super) revision: u64,
    pub(super) committed: bool,
}

impl RevisionClaim {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn mark_listing_change(&self) {
        let mut versions = self.storage.versions.lock();
        if versions.generations.get(&self.rel).copied().unwrap_or(0) == self.generation
            && let Some(state) = versions.revisions.get_mut(&self.rel)
        {
            state.listing_revision = Some(self.revision);
        }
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
        let key = self.rel.trim_start_matches('/');
        let mut versions = self.storage.versions.lock();
        if versions.generations.get(key).copied().unwrap_or(0) == self.generation
            && let Some(state) = versions.revisions.get_mut(key)
            && state.claimed == self.revision
            && state.written < self.revision
        {
            state.claimed = self.base;
            drop(versions);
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
        versions.generations.entry(key.to_owned()).or_default();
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
