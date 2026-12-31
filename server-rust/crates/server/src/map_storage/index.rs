//! Serialize collection changes with publication of the assets they reference.
use super::Storage;
use axum::body::Bytes;
use serde_json::Value;
use std::io;

pub(crate) enum IndexEdit {
    Skip,
    Save,
    Create(String, Bytes),
    Verify(String, Bytes),
    Remove(String),
}

impl Storage {
    /// Read, change and write back a JSON file under the write lock (`default` when it does not exist yet). A file
    /// that exists but cannot be read or parsed refuses the change: writing over it would lose it.
    /// Returning None leaves storage untouched, including when the file was absent.
    pub async fn update_json<T: Send + 'static>(
        &self,
        rel: &str,
        default: serde_json::Value,
        f: impl FnOnce(&mut serde_json::Value) -> Result<Option<T>, String> + Send + 'static,
    ) -> Result<Option<T>, String> {
        let _guard = self.write.lock().await;
        let _disk = self.disk_guard().await.map_err(|error| error.to_string())?;
        let (mut doc, tag) = self.load_index(rel, &default).await?;
        let result = f(&mut doc)?;
        if result.is_some() {
            self.save_index(rel, doc, tag).await.map_err(|error| error.to_string())?;
        }
        Ok(result)
    }

    async fn load_index(&self, rel: &str, default: &Value) -> Result<(Value, Option<String>), String> {
        let read = match &self.objects {
            Some(objects) => objects.get_versioned(rel, None).await,
            None => self.load(rel).await.map(|bytes| (bytes, None)),
        };
        match read {
            Ok((bytes, tag)) => {
                if self.objects.is_some() && tag.as_deref().is_none_or(str::is_empty) {
                    return Err("Storage omitted the collection ETag".into());
                }
                let doc = serde_json::from_slice(&bytes).map_err(|e| {
                    tracing::error!(%rel, error = %e, "stored JSON is corrupt: left as it is");
                    "The stored file is corrupt".to_owned()
                })?;
                Ok((doc, tag))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((default.clone(), None)),
            Err(e) => {
                tracing::error!(%rel, error = %e, "could not read a stored JSON file");
                Err("The stored file cannot be read".into())
            }
        }
    }

    async fn save_index(&self, rel: &str, doc: Value, etag: Option<String>) -> io::Result<()> {
        let bytes = Bytes::from(doc.to_string());
        match (&self.objects, etag) {
            (Some(objects), Some(tag)) => objects.replace(rel, bytes, tag).await.map(drop),
            (Some(objects), None) => objects.create(rel, bytes).await,
            (None, _) => self.store(rel, bytes).await,
        }
    }

    pub(crate) async fn edit_index(
        &self,
        rel: &str,
        default: Value,
        edit: impl Fn(&mut Value) -> Result<IndexEdit, String>,
    ) -> Result<(), String> {
        let _guard = self.write.lock().await;
        let _disk = self.disk_guard().await.map_err(|error| error.to_string())?;
        let mut created = None;
        let mut retries = 3;
        loop {
            let (mut doc, tag) = self.load_index(rel, &default).await?;
            let change = edit(&mut doc)?;
            match &change {
                IndexEdit::Skip => return Ok(()),
                IndexEdit::Verify(path, bytes) => return self.verify_image(path, bytes).await,
                IndexEdit::Create(path, bytes) => {
                    if created.as_ref() == Some(path) {
                        self.verify_image(path, bytes).await?;
                    } else {
                        self.create_index_file(path, bytes.clone())
                            .await
                            .map_err(|_| "Could not create the custom entity image")?;
                        created = Some(path.clone());
                    }
                }
                IndexEdit::Save | IndexEdit::Remove(_) => {}
            }
            match self.save_index(rel, doc, tag).await {
                Ok(()) => {
                    if let IndexEdit::Remove(path) = change {
                        self.remove_asset_locked(&path).await;
                    }
                    return Ok(());
                }
                // Only retry confirmed conflicts on insertion. Recheck the ID and
                // image against the winning collection without uploading twice.
                Err(error)
                    if self.objects.is_some()
                        && created.is_some()
                        && retries > 0
                        && error.kind() == io::ErrorKind::ResourceBusy =>
                {
                    retries -= 1;
                }
                Err(error) => {
                    // A lost S3 response may follow a successful commit. Keep its image.
                    if self.objects.is_none()
                        && let Some(path) = created
                    {
                        self.remove_asset_locked(&path).await;
                    }
                    return Err(error.to_string());
                }
            }
        }
    }

    async fn verify_image(&self, path: &str, bytes: &Bytes) -> Result<(), String> {
        let existing = self.read_limited(path, bytes.len()).await.ok().flatten();
        if existing.as_deref() == Some(bytes.as_ref()) {
            Ok(())
        } else {
            Err("Custom entity image does not match the previous upload".into())
        }
    }

    async fn create_index_file(&self, rel: &str, bytes: Bytes) -> io::Result<()> {
        if let Some(objects) = &self.objects {
            return objects.create(rel, bytes).await;
        }
        let path = self.path(rel).ok_or(io::ErrorKind::InvalidInput)?;
        tokio::task::spawn_blocking(move || {
            use std::io::Write;
            let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
            std::fs::create_dir_all(parent)?;
            let mut staged = tempfile::Builder::new().prefix(super::upload::STAGING_PREFIX).tempfile_in(parent)?;
            staged.write_all(&bytes)?;
            staged.persist_noclobber(path).map_err(|error| error.error)?;
            Ok(())
        })
        .await
        .map_err(io::Error::other)?
    }
}
