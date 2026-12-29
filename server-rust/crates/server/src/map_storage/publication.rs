//! Compare an editor snapshot against the persisted version it was based on.
//! Peer notifications can arrive after a competing write has already committed.
use std::fs::File;
use std::io;
use std::time::Duration;

use axum::body::Bytes;
use sha2::{Digest, Sha256};

use super::Storage;

// The upload prefix keeps this inode outside the public storage namespace.
pub(super) const DISK_LOCK: &str = ".wa-upload-lock";

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Origin {
    Disk([u8; 32]),
    Object(String),
}

impl Storage {
    // Take the process write lock first. Directory locks can be local to each
    // NFS client. Use one writable, persistent file across renames and root clears.
    pub(super) async fn disk_guard(&self) -> io::Result<Option<File>> {
        if !self.coordinated || self.objects.is_some() {
            return Ok(None);
        }
        tokio::fs::create_dir_all(&self.root).await?;
        let path = self.root.join(DISK_LOCK);
        match tokio::fs::symlink_metadata(&path).await {
            Ok(meta) if !meta.is_file() => return Err(io::ErrorKind::InvalidInput.into()),
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut lock = tokio::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .await?
            .into_std()
            .await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (file, result) = tokio::task::spawn_blocking(move || {
                let result = lock.try_lock();
                (lock, result)
            })
            .await
            .map_err(io::Error::other)?;
            match result {
                Ok(()) => return Ok(Some(file)),
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
                Err(std::fs::TryLockError::WouldBlock) if tokio::time::Instant::now() >= deadline => {
                    return Err(io::ErrorKind::ResourceBusy.into());
                }
                Err(std::fs::TryLockError::WouldBlock) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
            lock = file;
        }
    }

    pub(super) async fn read_origin(&self, key: &str) -> io::Result<(Vec<u8>, Origin)> {
        if let Some(objects) = &self.objects {
            let limit = (!key.ends_with(".wam")).then_some(crate::room_map::MAX_MAP);
            let (bytes, tag) = objects.get_versioned(key, limit).await?;
            let tag = tag.filter(|v| !v.is_empty()).ok_or_else(|| io::Error::other("Missing S3 ETag"))?;
            return Ok((bytes, Origin::Object(tag)));
        }
        let bytes = self.read_wam_bytes(key).await.ok_or(io::ErrorKind::NotFound)?;
        let stamp = Origin::Disk(Sha256::digest(&bytes).into());
        Ok((bytes, stamp))
    }

    pub(super) async fn read_shared(&self, key: &str) -> (u64, u64, Option<Bytes>) {
        loop {
            let before = {
                let mut versions = self.versions.lock();
                (versions.generation(key), versions.revisions.get(key).map_or(0, |s| s.written))
            };
            let read = self.read_origin(key).await;
            let _guard = self.write.lock().await;
            let mut versions = self.versions.lock();
            let generation = versions.generation(key);
            let state = versions.revisions.entry(key.into()).or_default();
            if let Some(edit) = &state.pending {
                let snapshot = &edit.snapshot;
                return (snapshot.generation, snapshot.revision, Some(snapshot.bytes.clone()));
            }
            let revision = state.written;
            if before != (generation, revision) {
                continue;
            }
            let (bytes, origin) = match read {
                Ok(data) => data,
                Err(error) => {
                    tracing::warn!(%key,%error,"Unable to read shared WAM version");
                    return (generation, revision, None);
                }
            };
            if state.origin.as_ref().is_some_and(|old| old != &origin) {
                versions.advance_generation(key);
            }
            versions.revisions.get_mut(key).unwrap().origin = Some(origin);
            return (versions.generation(key), revision, Some(bytes.into()));
        }
    }

    pub(super) async fn save_if_current(&self, key: &str, bytes: Bytes) -> io::Result<Option<Origin>> {
        if !self.coordinated {
            self.store(key, bytes).await?;
            return Ok(None);
        }
        let origin = self.versions.lock().revisions.get(key).and_then(|state| state.origin.clone());
        match (origin, &self.objects) {
            (Some(Origin::Disk(expected)), None) => {
                let _lock = self.disk_guard().await?;
                let (_, current) = self.read_origin(key).await?;
                if current != Origin::Disk(expected) {
                    return Err(io::ErrorKind::ResourceBusy.into());
                }
                let updated = Origin::Disk(Sha256::digest(&bytes).into());
                self.store(key, bytes).await?;
                Ok(Some(updated))
            }
            (Some(Origin::Object(etag)), Some(objects)) => {
                let updated = objects
                    .replace(key, bytes, etag)
                    .await?
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| io::Error::other("Missing S3 ETag after save"))?;
                Ok(Some(Origin::Object(updated)))
            }
            _ => Err(io::ErrorKind::ResourceBusy.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Storage;
    use crate::config::{Config, Env};
    use axum::http::{HeaderMap, Method, StatusCode, header};
    use axum::response::IntoResponse;
    use std::sync::Arc;

    async fn shared_storage(app: axum::Router) -> Arc<Storage> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY", "fixture"),
                ("SERVER_MODERATION_TOKEN", "reader"),
                ("SERVER_MAP_CHANGE_TOKEN", "maps"),
                ("AWS_BUCKET", "maps"),
                ("AWS_ACCESS_KEY_ID", "fixture"),
                ("AWS_SECRET_ACCESS_KEY", "fixture"),
                ("AWS_URL", &endpoint),
                ("S3_REQUEST_TIMEOUT", "2000"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
        ))
        .unwrap();
        Arc::new(Storage::from_config(&config))
    }

    #[tokio::test]
    async fn attachment_cleanup_and_restore_use_bucket_preconditions() {
        let (sent, mut calls) = tokio::sync::mpsc::unbounded_channel();
        let app = axum::Router::new().fallback(move |method: Method, headers: HeaderMap| {
            let sent = sent.clone();
            async move {
                match method {
                    Method::HEAD | Method::GET => ([(header::ETAG, r#""old""#)], "old").into_response(),
                    Method::DELETE | Method::PUT => {
                        sent.send((method, headers)).unwrap();
                        // A peer replaced the file after the last read.
                        (StatusCode::PRECONDITION_FAILED, "<Error><Code>PreconditionFailed</Code></Error>")
                            .into_response()
                    }
                    _ => StatusCode::BAD_REQUEST.into_response(),
                }
            }
        });
        let storage = shared_storage(app).await;
        let key = "office.wam";
        let path = "private/files/report-p.pdf";
        let generation = storage.generation(key);
        let mut claim = storage.claim(key, generation, 0).unwrap();
        claim.observe_removals(&[path.into()]).await;
        let origin = claim.removal_origins.remove(path).unwrap();
        storage.retire_upload_locked(key, generation, path.into(), Default::default(), Some(origin)).await;
        let (method, headers) = calls.try_recv().unwrap();
        assert_eq!(method, Method::DELETE);
        assert_eq!(headers[header::IF_MATCH], r#""old""#);
        let error = storage.create_attachment(path, b"old".to_vec()).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::ResourceBusy);
        let (method, headers) = calls.try_recv().unwrap();
        assert_eq!(method, Method::PUT);
        assert_eq!(headers[header::IF_NONE_MATCH], "*");
        assert!(calls.try_recv().is_err());
    }

    #[tokio::test]
    async fn shared_s3_saves_chain_etags_and_refuse_external_replacements() {
        let version = Arc::new(parking_lot::Mutex::new(1u32));
        let stored = version.clone();
        let app = axum::Router::new().fallback(move |method: Method, headers: HeaderMap| {
            let stored = stored.clone();
            async move {
                let mut value = stored.lock();
                if method == Method::PUT {
                    if headers.get(header::IF_MATCH).and_then(|h| h.to_str().ok())
                        != Some(format!("\"{}\"", *value).as_str())
                    {
                        return (StatusCode::PRECONDITION_FAILED, "<Error><Code>PreconditionFailed</Code></Error>")
                            .into_response();
                    }
                    *value += 1;
                }
                ([(header::ETAG, format!("\"{}\"", *value))], value.to_string()).into_response()
            }
        });
        let editor = shared_storage(app).await;
        let key = "room.wam";
        let (generation, mut base, bytes) = editor.read_versioned(key).await;
        assert_eq!(bytes.unwrap(), "1");
        for expected in [2, 3, 4] {
            let claim = editor.claim(key, generation, base).unwrap();
            let snapshot = claim.publish(b"edit".to_vec(), 0, Default::default()).unwrap();
            if expected == 4 {
                *version.lock() = 4;
            }
            base = snapshot.revision;
            editor.save(key, generation, base, snapshot.bytes).await;
            assert_eq!(*version.lock(), expected);
        }
        assert_ne!(editor.generation(key), generation);
        assert_eq!(editor.read_versioned(key).await.2.unwrap(), "4");
    }
}
