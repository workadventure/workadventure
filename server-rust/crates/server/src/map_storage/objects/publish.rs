//! Compensate failed ZIP uploads without buffering the previous maps in memory.
use std::collections::HashSet;
use std::io;

use super::Objects;

pub(super) const BACKUP_PREFIX: &str = ".wa-upload-backup-";
const MAX_KEY_BYTES: usize = 1024;

struct Change {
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
    /// The destination was empty when the write lock was acquired. Finish every copy
    /// before removing sources so each deletion has a recovery copy.
    pub(in crate::map_storage) async fn relocate_keys(&self, paths: &[(String, String)], copy: bool) -> io::Result<()> {
        for (index, (source, target)) in paths.iter().enumerate() {
            if let Err(error) = self.copy(source, target).await {
                self.remove_copies(&paths[..=index]).await;
                return Err(error);
            }
        }
        if copy {
            return Ok(());
        }

        for (index, (source, _)) in paths.iter().enumerate() {
            if let Err(error) = self.delete(source).await {
                // A failed response may arrive after the bucket applied the deletion.
                let mut restored = true;
                for (original, saved) in paths[..=index].iter().rev() {
                    if let Err(failure) = self.copy(saved, original).await {
                        restored = false;
                        tracing::error!(%failure, %original, %saved, "S3 move needs recovery");
                    }
                }
                if restored && rejected_by_bucket(&error) {
                    self.remove_copies(paths).await;
                } else {
                    tracing::warn!(%source, "keeping S3 move destination after uncertain deletion");
                }
                return Err(error);
            }
        }
        Ok(())
    }

    async fn remove_copies(&self, paths: &[(String, String)]) {
        for (_, target) in paths.iter().rev() {
            if let Err(error) = self.delete(target).await {
                tracing::warn!(%error, %target, "failed to remove partial S3 copy");
            }
        }
    }

    pub(in crate::map_storage) async fn publish(
        &self,
        prefix: &str,
        existing: HashSet<String>,
        writes: Vec<(String, Vec<u8>)>,
        deletes: Vec<String>,
        changed: &mut HashSet<String>,
    ) -> io::Result<()> {
        let folder = format!("{BACKUP_PREFIX}{}/", uuid::Uuid::new_v4());
        let mut recovery = format!("{prefix}{folder}");
        let writes = writes.into_iter().map(|(name, bytes)| (format!("{prefix}{name}"), Some(bytes)));
        let deletes = deletes.into_iter().map(|key| (key, None));
        let mut changes = Vec::new();
        for (key, bytes) in writes.chain(deletes) {
            let backup = existing.contains(&key).then(|| format!("{recovery}{}", &key[prefix.len()..]));
            changes.push(Change { key, backup, bytes });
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
        for (index, change) in changes.iter().enumerate() {
            if let Some(backup) = &change.backup
                && let Err(error) = self.copy_keys(&change.key, backup).await
            {
                self.discard_backups(&changes[..=index], manifest.as_deref()).await;
                return Err(error);
            }
        }

        for (index, change) in changes.iter_mut().enumerate() {
            let name = &change.key[prefix.len()..];
            changed.insert(name.to_owned());
            let result = match change.bytes.take() {
                Some(bytes) => self.put(&change.key, bytes).await,
                None => self.delete(&change.key).await,
            };
            if let Err(error) = result {
                // Include the last dispatch because a lost reply does not imply a failed write.
                if self.restore(&changes[..=index]).await && rejected_by_bucket(&error) {
                    changed.clear();
                    self.discard_backups(&changes, manifest.as_deref()).await;
                } else {
                    tracing::error!(%recovery, "S3 map upload needs recovery");
                }
                return Err(error);
            }
        }
        self.discard_backups(&changes, manifest.as_deref()).await;
        Ok(())
    }

    async fn restore(&self, dispatched: &[Change]) -> bool {
        let mut restored = true;
        for change in dispatched.iter().rev() {
            let result = match &change.backup {
                Some(backup) => self.copy_keys(backup, &change.key).await,
                None => self.delete(&change.key).await,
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
