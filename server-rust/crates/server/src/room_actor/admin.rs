//! What the admin and the Room API ask of a room: listening, bans, refresh, messages, lists.

use super::*;

pub(super) enum RefreshStep {
    Details(serde_json::Value),
    MapOpened { epoch: MapEpoch, details: serde_json::Value, map: Box<MapFile> },
    Metadata { details: serde_json::Value, reload: VariableReload },
}

impl RoomActor {
    fn meeting_map(&self, jitsi_room: Option<&str>) -> Option<MeetingMap> {
        let map = self.map.as_ref()?;
        let wam = map.wam.as_ref()?;
        // During refresh the actor may have opened a new map before publishing its settings.
        if room_map::map_ref(&self.app, &self.url, &self.details)?.path != map.rel
            || self.app.storage.generation(&map.rel) != map.generation
            || self.app.storage.latest_revision(&map.rel) != map.revision
        {
            return None;
        }
        Some(MeetingMap {
            source: room_map::source(&self.app.config, &self.details, Some((&map.rel, wam))),
            jitsi_tag: jitsi_room.and_then(|room| wam.jitsi_room_admin_tag(&self.url, room)),
        })
    }

    pub(super) async fn admin(&mut self, cmd: RoomCmd) {
        use pb::server_to_client_message::Message as Top;
        match cmd {
            RoomCmd::Api(cmd) => match cmd {
                RoomApiCmd::Read { name, reply } => self.read_variable(name, reply),
                RoomApiCmd::Save { name, value, reply } => {
                    self.write_variable(variables::VariableSource::Api(reply), name, value);
                }
                RoomApiCmd::ListenVariable { name, tx } => self.var_listeners.add(name, tx),
                RoomApiCmd::ListenEvent { name, tx } => self.event_listeners.add(name, tx),
                RoomApiCmd::PruneListeners { name } => {
                    self.var_listeners.prune(&name);
                    self.event_listeners.prune(&name);
                }
            },
            RoomCmd::AdminListen(listener) => {
                // Re-listening refreshes the snapshot and replaces this socket's previous subscription.
                self.admins.retain(|existing| existing.is_other_active_socket(&listener));
                let mut snapshot = self.sessions.values().map(|s| {
                    let name = s
                        .user_id()
                        .and_then(|id| self.room.user(id))
                        .map(|u| u.profile.name.clone())
                        .unwrap_or_default();
                    member_join(&s.info, &name, &self.url)
                });
                if snapshot.all(|event| listener.send(event)) {
                    self.admins.push(listener);
                }
            }
            RoomCmd::Kick { uuid, reason, banned } => {
                self.kick_sessions(&uuid, if banned { "banned" } else { "kicked" }, &reason);
            }
            RoomCmd::Refresh => self.request_refresh(),
            RoomCmd::AdminMessage(message) => {
                let frame = wire::direct(Top::SendUserMessage(message));
                Fanout::new(&mut self.sessions).each_all(&frame);
            }
            RoomCmd::MeetingDetails { jitsi_room, reply } => {
                let current = self.meeting_map(jitsi_room.as_deref());
                let _ = reply.send(MeetingDetails {
                    tags: self.meeting_tags.clone(),
                    version: self.version,
                    settings: self.details.clone(),
                    current,
                });
            }
            RoomCmd::MeetingMapUnavailable { version, provider } => {
                // Concurrent joins report the same outage. Ignore late results from an earlier map.
                if version == self.version && self.meeting_warnings.insert(provider) {
                    let property = match provider {
                        MeetingProvider::Jitsi => "jitsiRoomAdminTag",
                        MeetingProvider::BigBlueButton => "bbbMeetingAdminTag",
                    };
                    let message = format!(
                        "WorkAdventure could not load the map to check '{property}'. Map-based moderator rights are unavailable for this meeting."
                    );
                    let frame = wire::direct(Top::ErrorMessage(pb::ErrorMessage { message }));
                    Fanout::new(&mut self.sessions).each_all(&frame);
                }
            }
            RoomCmd::PlayerVariableGroup(reply) => {
                let _ = reply.send(self.player_variable_scope.clone());
            }
            RoomCmd::Group(reply) => {
                let _ = reply.send(self.details["group"].as_str().filter(|g| !g.is_empty()).map(str::to_owned));
            }
            RoomCmd::Users(reply) => {
                let users = self
                    .sessions
                    .iter()
                    .map(|(id, s)| WorldUser {
                        uuid: s.info.user_uuid.clone(),
                        name: self.room.user(*id).map(|u| u.profile.name.clone()).unwrap_or_default(),
                        ip: s.info.ip_address.clone(),
                    })
                    .collect();
                let _ = reply.send((self.url.clone(), users));
            }
            RoomCmd::WorldFull => {
                Fanout::new(&mut self.sessions)
                    .each_all(&wire::direct(Top::WorldFullWarningMessage(pb::WorldFullWarningMessage {})));
            }
            RoomCmd::ExternalModule(m) => {
                let Some(uuid) = m.recipient_uuid.clone() else { return };
                let frame = wire::direct(Top::ExternalModuleMessage(m));
                for id in self.room.ids_of(&uuid) {
                    if let Some(s) = self.sessions.get(&id) {
                        s.push(frame.clone());
                    }
                }
            }
            RoomCmd::Describe { reply } => {
                let _ = reply.send((self.url.clone(), self.sessions.len()));
            }
            _ => {}
        }
    }

    pub(super) fn request_refresh(&mut self) {
        if self.refresh_task.is_some() || self.pending_refresh_load.is_some() {
            self.refresh_again = true;
            return;
        }
        let (app, url) = (self.app.clone(), self.url.clone());
        self.refresh_task =
            Some(tokio::spawn(async move { RefreshStep::Details(room_map::details(&app, &url).await) }));
    }

    pub(super) async fn refresh_fetched(&mut self, result: Result<RefreshStep, tokio::task::JoinError>) {
        self.refresh_task = None;
        match result {
            Ok(RefreshStep::Details(details))
                if crate::admin_types::fits::<crate::admin_types::ErrorApiData>(&details) =>
            {
                tracing::warn!(room = %self.url, "the Admin map refresh returned error data; keeping the current map");
            }
            Ok(RefreshStep::Details(details))
                if crate::admin_types::fits::<crate::admin_types::RoomRedirect>(&details) =>
            {
                tracing::warn!(room = %self.url, "the Admin map refresh redirected; keeping the current map");
            }
            Ok(RefreshStep::Details(details)) => {
                self.start_refresh(details);
                return;
            }
            Ok(RefreshStep::MapOpened { epoch, details, map }) => {
                if epoch == self.map_epoch {
                    self.map = Some(*map);
                    self.spawn_reload_metadata(epoch, details);
                    return;
                }
            }
            Ok(RefreshStep::Metadata { details, reload }) => {
                if apply_variable_reload(
                    self.map_epoch,
                    &mut self.meeting_tags,
                    &mut self.variable_source,
                    &mut self.room_vars,
                    &mut self.map_warning,
                    &mut self.redis_recovery,
                    reload,
                ) {
                    // Pin the first successful group for this actor's lifetime.
                    if self.player_variable_scope == PlayerVariableScope::Unresolved {
                        self.player_variable_scope = PlayerVariableScope::from_details(&self.app, &details);
                    }
                    self.details = details;
                    self.version += 1;
                    self.meeting_warnings.clear();
                    self.vars_loaded = std::time::Instant::now();
                    self.flush_retries();
                    self.fanout_refresh();
                }
            }
            Err(error) => tracing::error!(%error, room = %self.url, "the Admin map refresh task failed"),
        }
        self.finish_refresh();
    }

    pub(super) fn finish_refresh(&mut self) {
        // A cancelled map load may be the last task a stale variable reload was waiting for.
        if self.map_reload.is_empty() && self.refresh_task.is_none() && self.pending_refresh_load.is_none() {
            self.flush_retries();
        }
        if std::mem::take(&mut self.refresh_again) {
            self.request_refresh();
        }
    }

    fn start_refresh(&mut self, details: serde_json::Value) {
        self.map_epoch.0 = self.map_epoch.0.checked_add(1).expect("room map epoch overflow");
        let epoch = self.map_epoch;
        let previous = room_map::map_ref(&self.app, &self.url, &self.details);
        let next = room_map::map_ref(&self.app, &self.url, &details);
        let same_map = match (&previous, &next) {
            (Some(old), Some(new)) => old.path == new.path && old.lock == new.lock,
            (None, None) => true,
            _ => false,
        };
        if same_map {
            if let Some(map) = self.map.as_mut() {
                let outcomes = map.submit(Pending::Load { refresh: Some(epoch) });
                deliver(outcomes, &self.map, &mut self.variables, &self.room, &mut self.sessions, &self.url);
                self.pending_refresh_load = Some((epoch, details));
            } else {
                self.spawn_reload_metadata(epoch, details);
            }
        } else {
            let old_map = self.map.take();
            if let Some(map_ref) = next {
                let app = self.app.clone();
                self.refresh_task = Some(tokio::spawn(async move {
                    if let Some(mut old) = old_map {
                        old.drain().await;
                    }
                    let map = MapFile::open(&app, map_ref, &details).await;
                    RefreshStep::MapOpened { epoch, details, map: Box::new(map) }
                }));
            } else {
                if let Some(mut old) = old_map {
                    tokio::spawn(async move {
                        old.drain().await;
                    });
                }
                self.spawn_reload_metadata(epoch, details);
            }
        }
    }

    pub(super) fn spawn_reload_metadata(&mut self, epoch: MapEpoch, details: serde_json::Value) {
        let app = self.app.clone();
        let url = self.url.clone();
        let source = room_map::source(
            &app.config,
            &details,
            self.map.as_ref().and_then(|m| Some((m.rel.as_str(), m.wam.as_ref()?))),
        );
        self.refresh_task = Some(tokio::spawn(async move {
            RefreshStep::Metadata { details, reload: VariableReload::load(&app, &url, epoch, source).await }
        }));
        let areas = self.map.as_ref().and_then(|map| map.wam.as_ref()).map(Wam::areas).unwrap_or(&[]);
        let changes = self.variables.track(areas, self.room.positions());
        Fanout::new(&mut self.sessions).variables(changes);
    }

    fn fanout_refresh(&mut self) {
        use pb::server_to_client_message::Message as Top;
        let frame = wire::direct(Top::RefreshRoomMessage(pb::RefreshRoomMessage {
            room_id: self.url.clone(),
            version_number: self.version,
            time_to_refresh: None,
        }));
        Fanout::new(&mut self.sessions).each_all(&frame);
    }
}
