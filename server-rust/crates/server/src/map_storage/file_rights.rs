//! An editor of a few areas may attach files to the entities placed there and upload new ones. What a file already
//! belongs to decides whether they may read it into an attachment or replace it.
use std::collections::HashMap;
use std::io;

use futures_util::{StreamExt, stream};
use reqwest::Url;
use serde_json::Value;
use wa_core::wam::{Editor, FileAccess, FileKind, Wam, uploaded_file, uploaded_file_path};

use super::{Storage, files, mutate};
use crate::config::Config;

/// How the links of a map lead to the files of its world.
#[derive(Clone)]
pub(crate) struct MapFiles {
    map: String,
    world: String,
    url: Option<Url>,
    mount: String,
}

impl MapFiles {
    pub(crate) fn new(config: &Config, wam_url: &str, map: &str) -> Self {
        let url = Url::parse(wam_url).ok();
        let mount = url.as_ref().and_then(|url| super::url_prefix(config, url)).unwrap_or_default();
        Self { map: map.trim_start_matches('/').to_owned(), world: super::world_folder(config, wam_url), url, mount }
    }

    /// The file that a link opens, under the world folder. The host is not checked: it may have several names.
    fn linked(&self, property: &Value) -> Option<String> {
        let link = match property["type"].as_str()? {
            "openFile" => &property["link"],
            "playAudio" => &property["audioLink"],
            _ => return None,
        };
        let link = link.as_str().filter(|link| !link.is_empty())?;
        let url = self.url.as_ref().map_or_else(|| Url::parse(link), |base| base.join(link)).ok()?;
        let path = files::decode(url.path())?;
        let path = path.strip_prefix(&self.mount).unwrap_or(&path);
        // Storage reads ignore empty and dot segments.
        let segments: Vec<_> = path.split('/').filter(|part| !matches!(*part, "" | ".")).collect();
        Some(segments.join("/"))
    }

    fn refers(&self, property: &Value, file: &str) -> bool {
        owned(property).as_deref() == Some(file) || self.linked(property).as_deref() == Some(file)
    }

    /// Whether downloads serve the file because of this property. Its name and ID alone, or a sound, open nothing.
    fn opens(&self, property: &Value, file: &str) -> bool {
        property["type"] == "openFile" && self.linked(property).as_deref() == Some(file)
    }

    /// Refuses a file that something on this map keeps from the editor. True if another map may still do so.
    fn may_belong_elsewhere(
        &self,
        wam: &Wam,
        editor: Editor<'_>,
        access: FileAccess,
        file: &str,
    ) -> Result<bool, String> {
        match wam.file_access(editor, access, |property| self.refers(property, file)) {
            Some(false) => Err(refusal(editor.uuid, access, file)),
            // The map already lets them read the file.
            Some(true) if access == FileAccess::Read => {
                Ok(!wam.area_and_entity_properties().any(|property| self.opens(property, file)))
            }
            _ => Ok(true),
        }
    }

    /// The documents that an edit newly attaches and whose other uses are not all on this map. Sounds are public.
    pub(crate) fn attached(
        &self,
        wam: &Wam,
        editor: Editor<'_>,
        old: &[Value],
        new: &[Value],
    ) -> Result<Vec<String>, String> {
        let mut unknown = Vec::new();
        for property in new.iter().filter(|property| property["type"] == "openFile") {
            let source = crate::custom_entities::copied_file(property);
            for file in self.linked(property).into_iter().chain(source) {
                if files::is_private_path(&file)
                    && !unknown.contains(&file)
                    && !old.iter().any(|property| self.opens(property, &file))
                    && self.may_belong_elsewhere(wam, editor, FileAccess::Read, &file)?
                {
                    unknown.push(file);
                }
            }
        }
        Ok(unknown)
    }

    pub(crate) fn replaced(&self, wam: &Wam, editor: Editor<'_>, file: String) -> Result<Vec<String>, String> {
        let unknown = self.may_belong_elsewhere(wam, editor, FileAccess::Replace, &file)?;
        Ok(if unknown { vec![file] } else { Vec::new() })
    }
}

fn owned(property: &Value) -> Option<String> {
    let (name, kind): (&str, FileKind) = uploaded_file(property)?;
    uploaded_file_path(name, property["id"].as_str()?, kind).ok()
}

fn refusal(uuid: &str, access: FileAccess, file: &str) -> String {
    let action = match access {
        FileAccess::Read => "attach",
        FileAccess::Replace => "replace",
    };
    format!("User {uuid} is not allowed to {action} the file {file}")
}

impl Storage {
    /// Refuses stored files that another map of the world uses: the editor's rights there are not known here.
    pub(crate) async fn check_other_maps(
        &self,
        scope: &MapFiles,
        uuid: &str,
        access: FileAccess,
        files: &[String],
    ) -> Result<(), String> {
        // Index only the requested paths, for one edit. Disk and bucket writers can change maps
        // without notifying this process, so the next edit must build its own view.
        let mut uses = HashMap::new();
        for file in files {
            let unavailable = |error: io::Error| {
                tracing::warn!(%error, %file, "could not check which maps use a file");
                "Could not check which maps use this file. Try again.".to_owned()
            };
            if !self.is_stored(&format!("{}{file}", scope.world)).await.map_err(unavailable)? {
                continue;
            }
            if uses.is_empty() {
                uses.extend(files.iter().map(|path| (path.as_str(), false)));
                self.index_other_maps(scope, file, &mut uses).await.map_err(unavailable)?;
            }
            if uses[file.as_str()] {
                return Err(refusal(uuid, access, file));
            }
        }
        Ok(())
    }

    async fn is_stored(&self, path: &str) -> io::Result<bool> {
        if let Some(objects) = &self.objects {
            return match objects.head(path).await {
                Ok(_) => Ok(true),
                Err(axum::http::StatusCode::NOT_FOUND) => Ok(false),
                Err(status) => Err(io::Error::other(format!("S3 HeadObject: {status}"))),
            };
        }
        tokio::fs::try_exists(self.path(path).ok_or(io::ErrorKind::InvalidInput)?).await
    }

    async fn index_other_maps(&self, scope: &MapFiles, first: &str, uses: &mut HashMap<&str, bool>) -> io::Result<()> {
        let (unsaved, aliases) = {
            let versions = self.versions.lock();
            let others =
                || versions.revisions.iter().filter(|(key, _)| key.starts_with(&scope.world) && **key != scope.map);
            let unsaved: Vec<_> =
                others().filter_map(|(_, state)| Some(state.pending.as_ref()?.snapshot.bytes.clone())).collect();
            let aliases: Vec<_> = others().filter(|(_, state)| state.wam_alias).map(|(key, _)| key.clone()).collect();
            (unsaved, aliases)
        };
        // Stop early only for the first stored candidate, preserving the refusal order.
        let mut record = |bytes: &[u8]| {
            let Some(wam) = Wam::parse(bytes) else { return false };
            for property in wam.area_and_entity_properties() {
                for path in owned(property).into_iter().chain(scope.linked(property)) {
                    if let Some(found) = uses.get_mut(path.as_str()) {
                        *found = true;
                        if path == first {
                            return true;
                        }
                    }
                }
            }
            false
        };
        if unsaved.iter().any(|bytes| record(bytes)) {
            return Ok(());
        }
        let mut maps = self.map_keys(&scope.world).await?;
        if !aliases.is_empty() {
            maps.extend(aliases);
            maps.sort_unstable();
            maps.dedup();
        }
        maps.retain(|key| *key != scope.map);
        let mut reads = stream::iter(maps).map(|key| async move { self.load(&key).await }).buffer_unordered(8);
        while let Some(read) = reads.next().await {
            match read {
                Ok(bytes) if record(&bytes) => return Ok(()),
                Ok(_) => {}
                // Deleted since the listing.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    async fn map_keys(&self, world: &str) -> io::Result<Vec<String>> {
        if let Some(objects) = &self.objects {
            let mut keys = objects.list(world).await?;
            keys.retain(|key| key.ends_with(".wam"));
            return Ok(keys);
        }
        let (root, world) = (self.root.clone(), world.to_owned());
        tokio::task::spawn_blocking(move || {
            // The configured mount may be a link.
            let root = root.canonicalize()?;
            let mut keys = Vec::new();
            mutate::walk(&root.join(world), |path, kind| {
                if kind.is_file()
                    && let Some(key) = path.strip_prefix(&root).ok().and_then(|key| key.to_str())
                    && key.ends_with(".wam")
                    // Archives being extracted are not maps yet.
                    && super::resolve(&root, key).is_some()
                {
                    keys.push(key.to_owned());
                }
                Ok(())
            })?;
            Ok(keys)
        })
        .await
        .map_err(io::Error::other)?
    }
}
