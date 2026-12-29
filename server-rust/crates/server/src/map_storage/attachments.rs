//! Deleted uploads are no longer served. Only the deleting connection can undo
//! that edit, within the same physical WAM generation.
use std::collections::VecDeque;
use std::io;
use std::sync::Weak;
use tokio::io::AsyncReadExt;

use super::Storage;
use crate::session::Session;

const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_FILES: usize = 64;

struct SavedFile {
    map: String,
    generation: u64,
    editor: Weak<Session>,
    path: String,
    bytes: Vec<u8>,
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

    fn take(&mut self, map: &str, generation: u64, path: &str, editor: &Weak<Session>) -> Option<Vec<u8>> {
        let index = self.0.iter().position(|file| {
            file.path == path
                && file.map == map
                && file.generation == generation
                && file.editor.strong_count() > 0
                && file.editor.ptr_eq(editor)
        })?;
        Some(self.0.remove(index)?.bytes)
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

impl Storage {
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

    pub(super) async fn retire_upload_locked(&self, map: &str, generation: u64, path: String, editor: Weak<Session>) {
        if editor.strong_count() > 0 {
            match self.read_limited(&path, MAX_BYTES).await {
                Ok(None) => self.versions.lock().undo.forget_matching(|saved| saved == path),
                Ok(Some(bytes)) => self.versions.lock().undo.remember(SavedFile {
                    map: map.to_owned(),
                    generation,
                    editor,
                    path: path.clone(),
                    bytes,
                }),
                Err(error) => {
                    if error.kind() != std::io::ErrorKind::NotFound {
                        tracing::warn!(%error, %path, "keeping an unreadable upload");
                    }
                    return;
                }
            }
        }
        self.remove_asset_locked(&path).await;
    }

    pub(super) async fn restore_upload_locked(&self, map: &str, generation: u64, path: &str, editor: &Weak<Session>) {
        let Some(bytes) = self.versions.lock().undo.take(map, generation, path, editor) else { return };
        // External uploads can also replace an asset without using put_asset.
        if let Err(error) = self.read_limited(path, 0).await
            && error.kind() == std::io::ErrorKind::NotFound
            && let Err(error) = self.store(path, bytes).await
        {
            tracing::warn!(%error, %path, "could not restore an upload on undo");
        }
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
