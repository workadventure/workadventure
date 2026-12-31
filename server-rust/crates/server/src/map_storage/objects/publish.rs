//! Compensate failed ZIP uploads without buffering the previous maps in memory.
use std::collections::{HashMap, HashSet};
use std::io;

use super::Objects;

pub(super) const BACKUP_PREFIX: &str = ".wa-upload-backup-";
const MAX_KEY_BYTES: usize = 1024;

struct Transfer {
    source: String,
    target: String,
    original: Option<String>,
    copied: Option<String>,
}

struct Change {
    original: Option<String>,
    written: Option<String>,
    saved: Option<String>,
    key: String,
    backup: Option<String>,
    bytes: Option<Vec<u8>>,
}

// A transport timeout or gateway failure can leave the original operation running
// after compensation. Only discard its backup after a terminal client error.
fn rejected_by_bucket(error: &io::Error) -> bool {
    use aws_sdk_s3::error::SdkError;
    use aws_sdk_s3::operation::{delete_object::DeleteObjectError, put_object::PutObjectError};

    let Some(source) = error.get_ref() else { return false };
    let response = if let Some(put) = source.downcast_ref::<SdkError<PutObjectError>>() {
        put.raw_response()
    } else {
        source.downcast_ref::<SdkError<DeleteObjectError>>().and_then(|delete| delete.raw_response())
    };
    response.is_some_and(|r| matches!(r.status().as_u16(), 400..=407 | 409..=499))
}

impl Objects {
    pub(in crate::map_storage) async fn relocate_keys(
        &self,
        paths: &[(String, String)],
        copy: bool,
        versions: &HashMap<String, Option<String>>,
    ) -> io::Result<()> {
        // Validate the entire plan before dispatching any copies.
        let mut transfers = paths
            .iter()
            .map(|(source, target)| {
                Ok(Transfer {
                    source: super::key(source)?,
                    target: super::key(target)?,
                    original: self.verified_tag(versions.get(source).cloned().flatten())?,
                    copied: None,
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        for (index, item) in transfers.iter_mut().enumerate() {
            match self.copy_keys(&item.source, &item.target, item.original.clone(), None).await {
                Ok(tag) => item.copied = tag,
                Err(error) => {
                    // Without a receipt we cannot prove ownership of the last target.
                    let count = index + usize::from(!self.coordinated);
                    self.remove_copies(&transfers[..count]).await;
                    return Err(error);
                }
            }
        }
        if copy {
            return Ok(());
        }
        self.finish_move(&transfers).await
    }

    async fn finish_move(&self, transfers: &[Transfer]) -> io::Result<()> {
        if self.coordinated {
            // The public destination can itself be replaced while the source is being deleted.
            // Reuse ZIP recovery to keep private copies until every destination is verified.
            let existing = transfers.iter().map(|t| (t.source.clone(), t.original.clone())).collect();
            let deletes = transfers.iter().map(|t| t.source.clone()).collect();
            let mut changed = HashSet::new();
            let result = self.publish_checked("", existing, vec![], deletes, &mut changed, transfers).await;
            if result.is_err() && changed.is_empty() {
                self.remove_copies(transfers).await;
            }
            return result;
        }
        for (index, item) in transfers.iter().enumerate() {
            if let Err(error) = self.delete_version(&item.source, item.original.clone()).await {
                let conflict = error.kind() == io::ErrorKind::ResourceBusy;
                let count = index + usize::from(!conflict);
                let mut restored = true;
                for transfer in transfers[..count].iter().rev() {
                    if let Err(failure) =
                        self.copy_keys(&transfer.target, &transfer.source, transfer.copied.clone(), None).await
                    {
                        restored = false;
                        tracing::error!(%failure, original=%transfer.source, saved=%transfer.target, "S3 move needs recovery");
                    }
                }
                if restored && (conflict || rejected_by_bucket(&error)) {
                    self.remove_copies(transfers).await;
                } else {
                    tracing::warn!(source=%item.source, "keeping S3 move destination after uncertain deletion");
                }
                return Err(error);
            }
        }
        Ok(())
    }

    async fn remove_copies(&self, transfers: &[Transfer]) {
        for item in transfers.iter().rev() {
            if let Err(error) = self.delete_version(&item.target, item.copied.clone()).await {
                tracing::warn!(%error, target=%item.target, "failed to remove partial S3 copy");
            }
        }
    }

    pub(in crate::map_storage) async fn publish(
        &self,
        prefix: &str,
        existing: HashMap<String, Option<String>>,
        writes: Vec<(String, Vec<u8>)>,
        deletes: Vec<String>,
        changed: &mut HashSet<String>,
    ) -> io::Result<()> {
        self.publish_checked(prefix, existing, writes, deletes, changed, &[]).await
    }

    async fn publish_checked(
        &self,
        prefix: &str,
        existing: HashMap<String, Option<String>>,
        writes: Vec<(String, Vec<u8>)>,
        deletes: Vec<String>,
        changed: &mut HashSet<String>,
        transfers: &[Transfer],
    ) -> io::Result<()> {
        let folder = format!("{BACKUP_PREFIX}{}/", uuid::Uuid::new_v4());
        let mut recovery = format!("{prefix}{folder}");
        let writes = writes.into_iter().map(|(name, bytes)| (format!("{prefix}{name}"), Some(bytes)));
        let deletes = deletes.into_iter().map(|key| (key, None));
        let mut changes = Vec::new();
        for (key, bytes) in writes.chain(deletes) {
            super::key(&key)?;
            let original = existing.get(&key).map(|tag| self.verified_tag(tag.clone())).transpose()?.flatten();
            let backup = existing.contains_key(&key).then(|| format!("{recovery}{}", &key[prefix.len()..]));
            changes.push(Change { key, backup, bytes, original, written: None, saved: None });
        }

        // A full-length object name leaves no room for a backup prefix. Number the whole
        // transaction to avoid collisions and retain original names for manual recovery.
        let manifest = if changes.iter().filter_map(|c| c.backup.as_ref()).any(|key| key.len() > MAX_KEY_BYTES) {
            // Keep the deepest available directory, leaving room for a decimal u64 index.
            let parent = prefix.rmatch_indices('/').find(|(i, _)| i + 1 + folder.len() + 20 <= MAX_KEY_BYTES);
            recovery = format!("{}{folder}", parent.map_or("", |(i, _)| &prefix[..=i]));
            let mut names = Vec::new();
            for change in &mut changes {
                if let Some(backup) = &mut change.backup {
                    *backup = format!("{recovery}{}", names.len());
                    names.push(&change.key);
                }
            }
            let path = format!("{recovery}manifest.json");
            let bytes = serde_json::to_vec(&names).map_err(io::Error::other)?;
            if let Err(error) = self.put_key(&path, bytes).await {
                self.discard_backups(&[], Some(&path)).await;
                return Err(error);
            }
            Some(path)
        } else {
            None
        };

        // A failed copy may have reached the bucket. Clean up that key too.
        for (index, change) in changes.iter_mut().enumerate() {
            let Some(backup) = &change.backup else { continue };
            match self.copy_keys(&change.key, backup, change.original.clone(), None).await {
                Ok(tag) => change.saved = tag,
                Err(error) => {
                    self.discard_backups(&changes[..=index], manifest.as_deref()).await;
                    return Err(error);
                }
            }
        }

        for (index, change) in changes.iter_mut().enumerate() {
            changed.insert(change.key[prefix.len()..].to_owned());
            let result = match change.bytes.take() {
                Some(bytes) => {
                    let create = (self.coordinated && change.backup.is_none()).then_some("*");
                    self.write_object(&change.key, bytes.into(), change.original.clone(), create)
                        .await
                        .and_then(|tag| self.verified_tag(tag))
                }
                None => self.delete_version(&change.key, change.original.clone()).await.map(|_| None),
            };
            match result {
                Ok(tag) => change.written = tag,
                Err(error) => {
                    // A shared writer can only compensate operations with confirmed receipts.
                    let count = index + usize::from(!self.coordinated);
                    let rejected = if self.coordinated {
                        error.kind() == io::ErrorKind::ResourceBusy
                    } else {
                        rejected_by_bucket(&error)
                    };
                    if self.restore(&changes[..count]).await && rejected {
                        changed.clear();
                        self.discard_backups(&changes, manifest.as_deref()).await;
                    } else {
                        tracing::error!(%recovery, "S3 map upload needs recovery");
                    }
                    return Err(error);
                }
            }
        }
        for transfer in transfers {
            if !self.head(&transfer.target).await.is_ok_and(|object| object.e_tag == transfer.copied) {
                if self.restore(&changes).await {
                    changed.clear();
                    self.discard_backups(&changes, manifest.as_deref()).await;
                } else {
                    tracing::error!(%recovery, "S3 move needs recovery");
                }
                return Err(io::ErrorKind::ResourceBusy.into());
            }
        }
        self.discard_backups(&changes, manifest.as_deref()).await;
        Ok(())
    }

    async fn restore(&self, dispatched: &[Change]) -> bool {
        let mut restored = true;
        for change in dispatched.iter().rev() {
            let result = match &change.backup {
                Some(backup) => {
                    self.copy_keys(backup, &change.key, change.saved.clone(), change.written.clone()).await.map(drop)
                }
                None => self.delete_version(&change.key, change.written.clone()).await,
            };
            if let Err(error) = result {
                restored = false;
                tracing::error!(%error, key = %change.key, "failed to undo S3 map change");
            }
        }
        restored
    }

    async fn discard_backups(&self, changes: &[Change], manifest: Option<&str>) {
        for key in changes.iter().filter_map(|change| change.backup.as_deref()).chain(manifest) {
            if let Err(error) = self.delete_key(key).await {
                tracing::warn!(%error, %key, "failed to remove temporary S3 map copy");
            }
        }
    }
}

#[cfg(test)]
pub(super) async fn check_shared_rollback(store: &Objects, peer: &Objects) {
    let source = "race/source.bin";
    let target = "race/target.bin";
    store.put(source, "base").await.unwrap();
    let original = store.head(source).await.unwrap().e_tag;
    let copied = store.copy_keys(source, target, original.clone(), None).await.unwrap();

    peer.put(target, "new target").await.unwrap();
    let transfer = Transfer { source: source.into(), target: target.into(), original, copied };
    assert_eq!(store.finish_move(&[transfer]).await.unwrap_err().kind(), io::ErrorKind::ResourceBusy);
    assert_eq!(store.get(source).await.unwrap(), b"base");
    assert_eq!(store.get(target).await.unwrap(), b"new target");

    let backup = "race/backup.bin";
    let original = store.head(source).await.unwrap().e_tag;
    let saved = store.copy_keys(source, backup, original.clone(), None).await.unwrap();
    let written = store.write_object(source, "zip".into(), original.clone(), None).await.unwrap();
    peer.put(source, "peer edit").await.unwrap();
    let change = Change { key: source.into(), backup: Some(backup.into()), bytes: None, original, written, saved };
    assert!(!store.restore(&[change]).await);
    assert_eq!(store.get(source).await.unwrap(), b"peer edit");
    assert_eq!(store.get(backup).await.unwrap(), b"base");
}
