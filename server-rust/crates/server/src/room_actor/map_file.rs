//! The WAM file of a room: edits in order, I/O in tasks, versioned writes.

use super::*;
use crate::map_storage::{MapFiles, SaveOutcome, WamSnapshot};
use wa_core::wam::{Edit, FileAccess};
use wa_core::wam_properties::apply_property_defaults;

/// The WAM file of a map-storage room (back's WamManager + map-storage's MapsManager): edits apply here, in the
/// order they came, and a task of its own writes the newest version to disk. The file I/O an edit needs (custom
/// entities, private files, a reload) runs in a task: the room goes on with moves and the rest meanwhile, and
/// the edits after it wait their turn.
pub(super) struct MapFile {
    pub(super) rel: String,
    /// The map's world folder, where the editor's own files go (empty without USE_DOMAIN_NAME_IN_PATH).
    pub(super) dir: String,
    files: MapFiles,
    pub(super) storage: Arc<Storage>,
    pub(super) wam: Option<Wam>,
    /// The storage generation the file was read at.
    pub(super) generation: u64,
    /// Counts the changes to the WAM; each save carries it, so an older one never lands after a newer one.
    pub(super) revision: u64,
    pub(super) history: crate::map_storage::SharedHistory,
    pub(super) saves: tokio::sync::watch::Sender<Option<WamSnapshot>>,
    /// Waiting for the I/O in flight to finish, in order.
    pub(super) queue: VecDeque<Pending>,
    /// At most one task: the I/O in flight.
    pub(super) io: JoinSet<Done>,
    app: AppState,
    /// The map's lock, held for the room's life; the map goes back into it when the room ends.
    pub(super) slot: Option<tokio::sync::OwnedMutexGuard<Option<CachedMap>>>,
    /// The admin refresh epoch of the load currently running in `io`, if any.
    pub(super) in_flight_refresh: Option<MapEpoch>,
    /// Monotonic sequence assigned to each spawned `Load` so `MapChange::Deleted` invalidates older in-flight loads.
    pub(super) load_seq: u64,
    pub(super) min_load_seq: u64,
}

// A few at a time per map: not worth boxing the command.
#[allow(clippy::large_enum_variant)]
pub(super) enum Pending {
    Edit {
        session: Arc<Session>,
        command: pb::EditMapCommandMessage,
    },
    /// The files changed over HTTP (or admin refresh): read the WAM again.
    Load {
        refresh: Option<MapEpoch>,
    },
}

#[allow(clippy::large_enum_variant)]
pub(super) enum Done {
    /// The maps that share a file with the command were read: it may start, or not.
    Checked {
        session: Arc<Session>,
        command: pb::EditMapCommandMessage,
        /// The uploads it removes.
        result: Result<Vec<String>, String>,
    },
    Edit {
        session: Arc<Session>,
        command: pb::EditMapCommandMessage,
        result: Result<(), String>,
        claim: Option<crate::map_storage::RevisionClaim>,
    },
    Loaded {
        seq: u64,
        refresh: Option<MapEpoch>,
        generation: u64,
        revision: u64,
        wam: Option<Wam>,
    },
}

/// What the room tells its users.
#[allow(clippy::large_enum_variant)]
pub(super) enum Outcome {
    /// The command for everyone (as map-storage rewrites it), or the reason for its sender.
    Edited {
        session: Arc<Session>,
        id: String,
        result: Result<pb::EditMapCommandMessage, String>,
    },
    Reloaded,
}

impl Drop for MapFile {
    fn drop(&mut self) {
        if let Some(mut slot) = self.slot.take() {
            *slot = Some(CachedMap {
                wam: self.wam.take(),
                history: self.history.clone(),
                generation: self.generation,
                revision: self.revision,
            });
            drop(slot);
            self.storage.sweep_idle_map_slots();
        }
    }
}

fn server_data(properties: &[serde_json::Value]) -> Vec<(&serde_json::Value, &serde_json::Value)> {
    properties.iter().filter(|p| !p["serverData"].is_null()).map(|p| (&p["id"], &p["serverData"])).collect()
}

// The editor uses modifyServerData to apply its own echo. WAM updates can
// restore stored values even when no resource hook ran.
fn echo_stored_area(wam: &Wam, update: &mut pb::ModifyAreaMessage) {
    let Some(area) = wam.areas().iter().find(|a| a["id"] == update.id.as_str()) else { return };
    let properties = area["properties"].as_array().map(Vec::as_slice).unwrap_or_default();
    let sent: Vec<_> = update.properties.iter().map(wire::json_from).collect();
    update.modify_server_data = Some(
        update.modify_server_data == Some(true)
            || (update.modify_properties == Some(true) && sent.len() != properties.len())
            || server_data(&sent) != server_data(properties),
    );
    update.properties = properties.iter().map(wire::json_to).collect();
    update.name = area["name"].as_str().map(str::to_owned);
    // Truncation would move or resize the area on peers.
    update.x = area["x"].as_i64().and_then(|v| i32::try_from(v).ok());
    update.y = area["y"].as_i64().and_then(|v| i32::try_from(v).ok());
    update.width = area["width"].as_i64().and_then(|v| u32::try_from(v).ok());
    update.height = area["height"].as_i64().and_then(|v| u32::try_from(v).ok());
}

impl MapFile {
    pub(super) async fn open(app: &AppState, map_ref: crate::map_storage::MapRef, details: &serde_json::Value) -> Self {
        let wam_url = details["wamUrl"].as_str().unwrap_or_default();
        let dir = crate::map_storage::world_folder(&app.config, wam_url);
        let domain = reqwest::Url::parse(wam_url).ok().and_then(|url| {
            let host = url.host_str()?;
            Some(url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")))
        });
        let storage = app.storage.clone();
        let editor_app = app.clone();
        let slot: MapSlot = storage.map_slot(&map_ref);
        let rel = map_ref.path;
        let files = MapFiles::new(&app.config, wam_url, &rel);
        let (saves, mut pending) = tokio::sync::watch::channel(None::<WamSnapshot>);
        let (app, path) = (app.clone(), rel.clone());
        // Writes the newest version only; ends after the last one once the room is gone.
        tokio::spawn(async move {
            let notifications = crate::moderation_peers::editor_notifications(&app, &path);
            while pending.changed().await.is_ok() {
                let Some(snapshot) = pending.borrow_and_update().clone() else {
                    continue;
                };
                // Keep the save registered until any resulting webhook has its own guard.
                let write = app.storage.track_write();
                let SaveOutcome::Published { listing_changed } = app.storage.save_edit(&app, &path, snapshot).await
                else {
                    continue;
                };
                if listing_changed && let Some(domain) = &domain {
                    crate::map_storage::web_hook(&app, domain, Some(&path));
                }
                if let Some(tx) = &notifications {
                    let _ = tx.try_send(write);
                }
            }
        });
        // A room for this URL that is still ending gives it back first.
        let mut slot = slot.lock_owned().await;
        let cached = slot.take();
        let mut map = Self {
            history: storage.map_history(&rel),
            rel,
            dir,
            files,
            storage: storage.clone(),
            wam: None,
            generation: 0,
            revision: 0,
            saves,
            queue: VecDeque::new(),
            io: JoinSet::new(),
            app: editor_app,
            slot: Some(slot),
            in_flight_refresh: None,
            load_seq: 0,
            min_load_seq: 0,
        };
        match cached {
            // Reuse only a copy that still matches the current physical-file revision.
            Some(c)
                if !storage.coordinated
                    && c.wam.is_some()
                    && Arc::ptr_eq(&c.history, &map.history)
                    && c.generation == storage.generation(&map.rel)
                    && c.revision == storage.latest_revision(&map.rel) =>
            {
                map.wam = c.wam;
                map.generation = c.generation;
                map.revision = c.revision;
            }
            _ => {
                let (generation, revision, bytes) = storage.read_versioned(&map.rel).await;
                let wam = bytes.and_then(|bytes| room_map::parse_wam(&map.rel, &bytes));
                map.loaded(generation, revision, wam);
            }
        }
        map
    }

    pub(super) fn loaded(&mut self, generation: u64, revision: u64, wam: Option<Wam>) {
        if wam.is_some() && !self.rel.ends_with(".wam") {
            self.storage.register_wam_alias(&self.rel, generation);
        }
        self.generation = generation;
        self.wam = wam;
        self.revision = revision;
    }

    pub(super) fn submit(&mut self, pending: Pending) -> Option<Outcome> {
        self.queue.push_back(pending);
        self.pump()
    }

    pub(super) fn finish(&mut self, done: Done) -> Option<Outcome> {
        self.in_flight_refresh = None;
        match done {
            Done::Checked { session, command, result: Ok(removals) } if self.wam.is_some() => {
                self.run(self.storage.clone(), session, command, removals)
            }
            Done::Checked { session, command, result } => Some(self.complete(session, command, result.map(drop), None)),
            Done::Edit { session, command, result, claim } => Some(self.complete(session, command, result, claim)),
            Done::Loaded { seq, generation, revision, wam, .. } if seq >= self.min_load_seq => {
                self.loaded(generation, revision, wam);
                Some(Outcome::Reloaded)
            }
            Done::Loaded { .. } => None,
        }
    }

    pub(super) fn finish_failed(&mut self) -> Option<Outcome> {
        self.in_flight_refresh = None;
        self.pump()
    }

    pub(super) fn has_refresh_load(&self, epoch: MapEpoch) -> bool {
        self.in_flight_refresh == Some(epoch)
            || self.queue.iter().any(|p| matches!(p, Pending::Load { refresh: Some(e) } if *e == epoch))
    }

    /// Stop after one edit so the room observes its geometry before the next edit changes it.
    pub(super) fn pump(&mut self) -> Option<Outcome> {
        if !self.io.is_empty() {
            return None;
        }
        let pending = self.queue.pop_front()?;
        let storage = self.storage.clone();
        match pending {
            Pending::Load { refresh } => {
                let rel = self.rel.clone();
                let seq = self.load_seq;
                self.load_seq += 1;
                self.in_flight_refresh = refresh;
                self.io.spawn(async move {
                    let (generation, revision, bytes) = storage.read_versioned(&rel).await;
                    let wam = bytes.and_then(|bytes| room_map::parse_wam(&rel, &bytes));
                    Done::Loaded { seq, refresh, generation, revision, wam }
                });
                None
            }
            Pending::Edit { session, command } => self.start(storage, session, command),
        }
    }

    fn preflight(&self, command: &pb::EditMapCommandMessage, info: &SessionInfo) -> Result<Vec<String>, String> {
        let Some(edit) = command.edit_map_message.as_ref().and_then(|m| m.message.as_ref()).and_then(wire::edit_from)
        else {
            return Ok(Vec::new());
        };
        let editor = wa_core::wam::Editor { uuid: &info.user_uuid, tags: &info.tags, can_edit: info.can_edit };
        let Some(wam) = self.wam.as_ref() else {
            return Err("This map cannot be edited".into());
        };
        let preview = wam.preflight(&command.id, edit, editor)?;
        if !self.storage.coordinated {
            return Ok(Vec::new());
        }
        Ok(preview.dropped_files.into_iter().map(|path| format!("{}{path}", self.dir)).collect())
    }

    /// The files that the command would attach or replace and that other maps may use, for an editor without map
    /// rights. Those that this map keeps from them refuse the command.
    fn shared_files(
        &self,
        command: &pb::EditMapCommandMessage,
        info: &SessionInfo,
    ) -> Result<(FileAccess, Vec<String>), String> {
        use pb::edit_map_message::Message as M;
        let editor = Editor { uuid: &info.user_uuid, tags: &info.tags, can_edit: info.can_edit };
        let message = command.edit_map_message.as_ref().and_then(|m| m.message.as_ref());
        let (Some(wam), Some(message), false) = (self.wam.as_ref(), message, info.can_edit) else {
            return Ok((FileAccess::Read, Vec::new()));
        };
        if matches!(message, M::UploadEntityMessage(_) | M::UploadFileMessage(_)) && !wam.has_editor_access(editor) {
            return Err(format!("User {} has no editor access and is not allowed to upload", info.user_uuid));
        }
        if let M::UploadFileMessage(upload) = message {
            let files = self.files.replaced(wam, editor, custom_entities::upload_path(upload)?)?;
            return Ok((FileAccess::Replace, files));
        }
        let files = match wire::edit_from(message) {
            Some(Edit::CreateEntity { id, entity }) => {
                let properties = entity.get("properties").and_then(|p| p.as_array()).map_or(&[][..], Vec::as_slice);
                self.files.attached(wam, editor, wam.entity_properties(&id).unwrap_or_default(), properties)?
            }
            Some(Edit::ModifyEntity { id, properties: Some(properties), .. }) => {
                self.files.attached(wam, editor, wam.entity_properties(&id).unwrap_or_default(), &properties)?
            }
            _ => Vec::new(),
        };
        Ok((FileAccess::Read, files))
    }

    /// Checks an editor command, then runs it.
    pub(super) fn start(
        &mut self,
        storage: Arc<Storage>,
        session: Arc<Session>,
        command: pb::EditMapCommandMessage,
    ) -> Option<Outcome> {
        let checked = self
            .preflight(&command, &session.info)
            .and_then(|removals| Ok((removals, self.shared_files(&command, &session.info)?)));
        let (removals, (access, files)) = match checked {
            Ok(checked) => checked,
            Err(reason) => return Some(self.complete(session, command, Err(reason), None)),
        };
        if files.is_empty() {
            return self.run(storage, session, command, removals);
        }
        let scope = self.files.clone();
        self.io.spawn(async move {
            let checked = storage.check_other_maps(&scope, &session.info.user_uuid, access, &files).await;
            Done::Checked { session, command, result: checked.map(|()| removals) }
        });
        None
    }

    /// Starts the I/O of an editor command (MapStorageServer.handleEditMapCommandWithKeyMessage), or applies it
    /// at once when it has none.
    fn run(
        &mut self,
        storage: Arc<Storage>,
        session: Arc<Session>,
        mut command: pb::EditMapCommandMessage,
        removals: Vec<String>,
    ) -> Option<Outcome> {
        use pb::edit_map_message::Message as M;
        let changes_wam =
            command.edit_map_message.as_ref().and_then(|message| message.message.as_ref()).is_some_and(|message| {
                !matches!(
                    message,
                    M::UploadEntityMessage(_) | M::ModifyCustomEntityMessage(_) | M::UploadFileMessage(_)
                )
            });
        let mut claim = if changes_wam {
            match self.storage.claim(&self.rel, self.generation, self.revision) {
                Some(mut claim) => {
                    claim.editor = Arc::downgrade(&session);
                    Some(claim)
                }
                None => {
                    self.queue.push_front(Pending::Load { refresh: None });
                    return Some(self.complete(
                        session,
                        command,
                        Err("The map changed while you were editing it. Try again.".into()),
                        None,
                    ));
                }
            }
        } else {
            None
        };
        let io = !removals.is_empty()
            || matches!(
                command.edit_map_message.as_ref().and_then(|m| m.message.as_ref()),
                Some(
                    M::UploadEntityMessage(_)
                        | M::ModifyCustomEntityMessage(_)
                        | M::DeleteCustomEntityMessage(_)
                        | M::UploadFileMessage(_)
                )
            );
        if let Some(M::ModifyAreaMessage(update)) = command.edit_map_message.as_mut().and_then(|m| m.message.as_mut()) {
            update.modify_server_data = None;
            if update.modify_properties == Some(true)
                && let Some(area) =
                    self.wam.as_ref().and_then(|wam| wam.areas().iter().find(|a| a["id"] == update.id.as_str()))
            {
                let stored = area["properties"].as_array().map_or(&[][..], Vec::as_slice);
                let mut properties: Vec<_> = update.properties.iter().map(wire::json_from).collect();
                if wa_core::wam::keep_assigned_chat_rooms(stored, &mut properties) {
                    update.properties = properties.iter().map(wire::json_to).collect();
                    update.modify_server_data = Some(true);
                }
            }
        }
        // CreateAreaMapStorageCommand and CreateEntityMapStorageCommand: the "property added" hooks of the new
        // area or entity first. A copy gets its own chat room and its own copy of an uploaded file.
        let created = match command.edit_map_message.as_ref().and_then(|m| m.message.as_ref()) {
            Some(M::CreateAreaMessage(m)) => Some((true, &m.properties)),
            // Wam ignores an existing entity ID. Its attachments must stay untouched too.
            Some(M::CreateEntityMessage(m))
                if self.wam.as_ref().is_some_and(|wam| wam.entity_properties(&m.id).is_none()) =>
            {
                Some((false, &m.properties))
            }
            _ => None,
        };
        if let Some((area, properties)) = created
            && !properties.is_empty()
        {
            let sent: Vec<serde_json::Value> = properties.iter().map(wire::json_from).collect();
            let app = self.app.clone();
            let hooks = resource_url::ResourceUrl::new(app.clone());
            self.io.spawn(async move {
                let mut stored = sent.clone();
                if area {
                    wa_core::wam::keep_assigned_chat_rooms(&[], &mut stored);
                }
                for p in &mut stored {
                    apply_property_defaults(p);
                    if area && p["resourceUrl"].as_str().is_some_and(|u| !u.is_empty()) {
                        *p = hooks.added(p.clone(), claim.as_mut()).await;
                    }
                    if let Some(revision) = claim.as_mut()
                        && let Err(reason) = custom_entities::copy_shared_file(&app, revision, p).await
                    {
                        return Done::Edit { session, command, result: Err(reason), claim };
                    }
                }
                if stored != sent {
                    // The creator needs to merge defaults and hook results into its local copy.
                    let properties = stored.iter().map(wire::json_to).collect();
                    match command.edit_map_message.as_mut().and_then(|m| m.message.as_mut()) {
                        Some(M::CreateAreaMessage(m)) => {
                            (m.properties, m.modify_server_data) = (properties, Some(true))
                        }
                        Some(M::CreateEntityMessage(m)) => {
                            (m.properties, m.modify_server_data) = (properties, Some(true));
                        }
                        _ => {}
                    }
                }
                Done::Edit { session, command, result: Ok(()), claim }
            });
            return None;
        }
        // Only newly added file properties need independent copies. Moving an object
        // or updating a label must not overwrite an existing file.
        let update = match command.edit_map_message.as_ref().and_then(|m| m.message.as_ref()) {
            Some(M::ModifyAreaMessage(m)) if m.modify_properties == Some(true) => {
                Some((true, &m.id, m.properties.as_slice()))
            }
            Some(M::DeleteAreaMessage(m)) => Some((true, &m.id, &[][..])),
            Some(M::ModifyEntityMessage(m)) if m.modify_properties == Some(true) => {
                Some((false, &m.id, m.properties.as_slice()))
            }
            _ => None,
        };
        if let (Some((area, id, properties)), Some(wam)) = (update, self.wam.as_ref()) {
            let old = if area {
                wam.areas()
                    .iter()
                    .find(|a| a["id"] == id.as_str())
                    .map(|a| a["properties"].as_array().map_or(&[][..], Vec::as_slice))
            } else {
                wam.entity_properties(id)
            };
            let Some(old) = old else {
                return Some(self.complete(session, command, Ok(()), claim));
            };
            let mut new: Vec<_> = properties.iter().map(wire::json_from).collect();
            let (added, changed, removed) = if area {
                wa_core::wam::normalize_area_update(old, &mut new);
                resource_url::diff(old, &new)
            } else {
                new.iter_mut().for_each(apply_property_defaults);
                Default::default()
            };
            let copies: Vec<_> = new
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    wa_core::wam::uploaded_file(p)?;
                    (!old.iter().any(|o| o["id"] == p["id"])).then_some(i)
                })
                .collect();
            if added.is_empty() && changed.is_empty() && removed.is_empty() && copies.is_empty() && removals.is_empty()
            {
                if let Some(M::ModifyEntityMessage(m)) =
                    command.edit_map_message.as_mut().and_then(|m| m.message.as_mut())
                {
                    m.properties = new.iter().map(wire::json_to).collect();
                }
                return Some(self.complete(session, command, Ok(()), claim));
            }
            let app = self.app.clone();
            let hooks = resource_url::ResourceUrl::new(app.clone());
            self.io.spawn(async move {
                if let Some(claim) = &mut claim {
                    claim.observe_removals(&removals).await;
                }
                for i in added {
                    let property = new[i].take();
                    new[i] = if let Some(old) = removed.iter().find(|old| old["id"] == property["id"]) {
                        match hooks.replace(old, property, claim.as_mut()).await {
                            Ok(replacement) => replacement,
                            Err(reason) => return Done::Edit { session, command, result: Err(reason), claim },
                        }
                    } else {
                        hooks.added(property, claim.as_mut()).await
                    };
                }
                for i in changed {
                    new[i] = hooks.changed(new[i].clone()).await;
                }
                if let Some(claim) = &mut claim {
                    claim.removed_resources = removed;
                }
                for i in copies {
                    if let Some(revision) = claim.as_mut()
                        && let Err(reason) = custom_entities::copy_shared_file(&app, revision, &mut new[i]).await
                    {
                        return Done::Edit { session, command, result: Err(reason), claim };
                    }
                }
                match command.edit_map_message.as_mut().and_then(|m| m.message.as_mut()) {
                    Some(M::ModifyAreaMessage(m)) => {
                        let properties = new.iter().map(wire::json_to).collect::<Vec<_>>();
                        m.modify_server_data = Some(m.modify_server_data == Some(true) || m.properties != properties);
                        m.properties = properties;
                    }
                    Some(M::ModifyEntityMessage(m)) => m.properties = new.iter().map(wire::json_to).collect(),
                    _ => {}
                }
                Done::Edit { session, command, result: Ok(()), claim }
            });
            return None;
        }
        if !io || self.wam.is_none() {
            return Some(self.complete(session, command, Ok(()), claim));
        }
        let dir = self.dir.clone();
        self.io.spawn(async move {
            if let Some(claim) = &mut claim {
                claim.observe_removals(&removals).await;
            }
            let info = &session.info;
            let editor = Editor { uuid: &info.user_uuid, tags: &info.tags, can_edit: info.can_edit };
            let result = match command.edit_map_message.as_mut().and_then(|m| m.message.as_mut()) {
                Some(M::UploadEntityMessage(m)) => {
                    m.owner_id = Some(info.user_uuid.clone());
                    custom_entities::upload(&storage, &dir, m).await
                }
                Some(M::ModifyCustomEntityMessage(m)) => custom_entities::modify(&storage, &dir, m, editor).await,
                Some(M::DeleteCustomEntityMessage(m)) => custom_entities::delete(&storage, &dir, &m.id, editor).await,
                Some(M::UploadFileMessage(m)) => {
                    let uploaded = custom_entities::upload_file(&storage, &dir, m).await;
                    m.file.clear();
                    uploaded
                }
                _ => Ok(()),
            };
            Done::Edit { session, command, result, claim }
        });
        None
    }

    /// The WAM side of a command whose I/O, if any, went through: the command as the room gets it back.
    pub(super) fn complete(
        &mut self,
        session: Arc<Session>,
        command: pb::EditMapCommandMessage,
        io: Result<(), String>,
        claim: Option<crate::map_storage::RevisionClaim>,
    ) -> Outcome {
        let id = command.id.clone();
        let result = io.and_then(|()| self.apply(command, &session.info, claim));
        Outcome::Edited { session, id, result }
    }

    pub(super) fn apply(
        &mut self,
        mut command: pb::EditMapCommandMessage,
        info: &SessionInfo,
        claim: Option<crate::map_storage::RevisionClaim>,
    ) -> Result<pb::EditMapCommandMessage, String> {
        use pb::edit_map_message::Message as M;
        let editor = Editor { uuid: &info.user_uuid, tags: &info.tags, can_edit: info.can_edit };
        let wam = self.wam.as_mut().ok_or("This map cannot be edited")?;
        if claim.is_some() && self.storage.generation(&self.rel) != self.generation {
            drop(claim);
            self.queue.push_front(Pending::Load { refresh: None });
            return Err("The map changed while you were editing it. Try again.".into());
        }
        let applied = match command.edit_map_message.as_ref().and_then(|m| m.message.as_ref()) {
            // Done by the I/O: the custom entity collection and the private files are not in the WAM.
            Some(M::UploadEntityMessage(_) | M::ModifyCustomEntityMessage(_) | M::UploadFileMessage(_)) => None,
            Some(other) => {
                let edit = wire::edit_from(other).ok_or("This map edit is not supported by this server yet")?;
                Some(wam.apply(&command.id, edit, editor)?)
            }
            None => return Err("Empty map edit".into()),
        };
        let now = SystemClock.monotonic_ms();
        if let Some(applied) = applied.filter(|edit| !edit.replay_only) {
            let mut claim = claim.ok_or("WAM edit completed without a revision claim")?;
            let in_world = |file: String| format!("{}{file}", self.dir);
            claim.removed_files = applied.dropped_files.into_iter().map(in_world).collect();
            claim.added_files = applied.added_files.into_iter().map(in_world).collect();
            if let Some(M::ModifyAreaMessage(update)) =
                command.edit_map_message.as_mut().and_then(|m| m.message.as_mut())
            {
                echo_stored_area(wam, update);
            }
            self.revision = claim.revision();
            if applied.search_counts_changed
                || matches!(
                    command.edit_map_message.as_ref().and_then(|m| m.message.as_ref()),
                    Some(M::ModifiyWamMetadataMessage(_) | M::ModifyEntityMessage(_))
                )
            {
                claim.mark_listing_change();
            }
            let Some(snapshot) = claim.publish(wam.to_json(), now, command.clone()) else {
                self.queue.push_front(Pending::Load { refresh: None });
                return Err("The map changed while you were editing it. Try again.".into());
            };
            self.saves.send_replace(Some(snapshot));
        } else {
            self.history.lock().record(self.generation, now, command.clone());
        }
        Ok(command)
    }

    /// The I/O in flight, or never.
    pub(super) async fn next_done(map: &mut Option<MapFile>) -> Result<Done, tokio::task::JoinError> {
        loop {
            match map.as_mut().filter(|m| !m.io.is_empty()) {
                Some(m) => {
                    if let Some(result) = m.io.join_next().await {
                        return result;
                    }
                }
                None => std::future::pending().await,
            }
        }
    }

    /// The room is ending: whatever is queued still applies and saves (nobody is left to tell).
    pub(super) async fn drain(&mut self) {
        loop {
            while self.pump().is_some() {}
            let Some(done) = self.io.join_next().await else { break };
            match done {
                Ok(done) => {
                    let _ = self.finish(done);
                }
                Err(error) => {
                    tracing::error!(%error, "map file task failed during drain");
                    self.in_flight_refresh = None;
                }
            }
        }
    }
}
