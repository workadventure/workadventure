//! Deleted uploads are no longer served. Only the deleting connection can undo
//! that edit, within the same physical WAM generation.
use axum::body::Bytes;
use std::collections::VecDeque;
use std::io;
use std::sync::Weak;
use tokio::io::AsyncReadExt;

use super::Storage;
use super::publication::Origin;
use crate::session::Session;

const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_FILES: usize = 64;

struct SavedFile {
    map: String,
    generation: u64,
    editor: Weak<Session>,
    path: String,
    bytes: Bytes,
}

#[derive(Default)]
pub(super) struct UndoFiles(VecDeque<SavedFile>);

impl UndoFiles {
    pub(super) fn forget_matching(&mut self, matches: impl Fn(&str) -> bool) {
        self.0.retain(|file| !matches(&file.path) && file.editor.strong_count() > 0);
    }

    fn remember(&mut self, file: SavedFile) {
        self.forget_matching(|path| path == file.path);
        if file.bytes.len() > MAX_BYTES {
            return;
        }
        let mut size = self.0.iter().map(|f| f.bytes.len()).sum::<usize>() + file.bytes.len();
        while self.0.len() >= MAX_FILES || size > MAX_BYTES {
            size -= self.0.pop_front().expect("a single file fits").bytes.len();
        }
        self.0.push_back(file);
    }

    fn get(&self, map: &str, generation: u64, path: &str, editor: &Weak<Session>) -> Option<Bytes> {
        let saved = self.0.iter().find(|file| {
            file.path == path
                && file.map == map
                && file.generation == generation
                && file.editor.strong_count() > 0
                && file.editor.ptr_eq(editor)
        })?;
        Some(saved.bytes.clone())
    }
}

pub(super) async fn read_bounded(
    reader: impl tokio::io::AsyncRead + Unpin,
    limit: usize,
) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes).await?;
    if bytes.len() > limit {
        return Ok(None);
    }
    bytes.shrink_to_fit();
    Ok(Some(bytes))
}

impl super::RevisionClaim {
    pub(crate) async fn observe_removals(&mut self, paths: &[String]) {
        for path in paths {
            let observed = match &self.storage.objects {
                Some(objects) => objects
                    .head(path)
                    .await
                    .ok()
                    .and_then(|head| head.e_tag)
                    .filter(|tag| !tag.is_empty())
                    .map(Origin::Object),
                None => self.storage.read_origin(path).await.ok().map(|(_, origin)| origin),
            };
            if let Some(origin) = observed {
                self.removal_origins.insert(path.clone(), origin);
            }
        }
    }
}

impl Storage {
    pub(super) async fn create_attachment(&self, path: &str, bytes: impl Into<Bytes>) -> io::Result<()> {
        if self.coordinated
            && let Some(objects) = &self.objects
        {
            return objects.create(path, bytes.into()).await;
        }
        self.store(path, bytes).await
    }

    // A missing path is distinct from an oversized upload or a failed read.
    pub(super) async fn read_limited(&self, path: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        if let Some(objects) = &self.objects {
            let (object, _permit) = objects.fetch(path, None, None).await.map_err(|status| {
                if status == axum::http::StatusCode::NOT_FOUND {
                    io::Error::from(io::ErrorKind::NotFound)
                } else {
                    io::Error::other(format!("S3 GetObject: {status}"))
                }
            })?;
            return tokio::time::timeout(objects.request_timeout, read_bounded(object.body.into_async_read(), limit))
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?;
        }
        let path = self.path(path).ok_or(io::ErrorKind::InvalidInput)?;
        let meta = tokio::fs::symlink_metadata(&path).await?;
        if !meta.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if meta.len() > limit as u64 {
            return Ok(None);
        }
        read_bounded(tokio::fs::File::open(path).await?, limit).await
    }

    pub(super) async fn retire_upload_locked(
        &self,
        map: &str,
        generation: u64,
        path: String,
        editor: Weak<Session>,
        origin: Option<Origin>,
    ) {
        let bytes = if self.coordinated {
            // A replacement may already be durable before its notification arrives.
            let Some(expected) = origin else { return };
            let Ok((bytes, current)) = self.read_origin(&path).await else { return };
            if current != expected {
                return;
            }
            if let (Some(objects), Origin::Object(tag)) = (&self.objects, current) {
                if let Err(error) = objects.delete_matching(&path, tag).await {
                    tracing::warn!(%error, %path, "keeping an upload after conditional delete failed");
                    return;
                }
            } else {
                self.remove_asset_locked(&path).await;
            }
            (editor.strong_count() > 0 && bytes.len() <= MAX_BYTES).then_some(bytes)
        } else {
            let bytes = if editor.strong_count() > 0 {
                match self.read_limited(&path, MAX_BYTES).await {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        if error.kind() != std::io::ErrorKind::NotFound {
                            tracing::warn!(%error, %path, "keeping an unreadable upload");
                        }
                        return;
                    }
                }
            } else {
                None
            };
            self.remove_asset_locked(&path).await;
            bytes
        };
        let mut versions = self.versions.lock();
        if let Some(bytes) = bytes {
            versions.undo.remember(SavedFile { map: map.to_owned(), generation, editor, path, bytes: bytes.into() });
        } else {
            versions.undo.forget_matching(|saved| saved == path);
        }
    }

    pub(super) async fn restore_upload_locked(&self, map: &str, generation: u64, path: &str, editor: &Weak<Session>) {
        let Some(bytes) = self.versions.lock().undo.get(map, generation, path, editor) else { return };
        let Ok(_disk) = self.disk_guard().await else { return };
        // External uploads can also replace an asset without using put_asset.
        if let Err(error) = self.read_limited(path, 0).await {
            if error.kind() != io::ErrorKind::NotFound {
                return;
            }
            if let Err(error) = self.create_attachment(path, bytes).await {
                tracing::warn!(%error, %path, "could not restore an upload on undo");
                return;
            }
        }
        self.versions.lock().undo.forget_matching(|saved| saved == path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_reads_never_return_truncated_uploads() {
        let mut source = &b"abcdef"[..];
        assert_eq!(read_bounded(&mut source, 3).await.unwrap(), None);
        assert_eq!(source, b"ef");
        assert_eq!(read_bounded(source, 2).await.unwrap().unwrap(), b"ef");
        assert_eq!(read_bounded(&b""[..], 0).await.unwrap().unwrap(), b"");
    }
}
