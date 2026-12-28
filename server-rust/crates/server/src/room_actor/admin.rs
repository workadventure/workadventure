//! What the admin and the Room API ask of a room: listening, bans, refresh, messages, lists.

use super::*;

pub(super) enum RefreshStep {
    Details(serde_json::Value),
    MapOpened {
        epoch: MapEpoch,
        details: serde_json::Value,
        map: Box<MapFile>,
    },
    Metadata {
        epoch: MapEpoch,
        details: serde_json::Value,
        defs: Result<Vec<wa_core::variables::VariableDef>, &'static str>,
    },
}

impl RoomActor {
    pub(super) async fn admin(&mut self, cmd: RoomCmd) {
        use pb::server_to_client_message::Message as Top;
        match cmd {
            RoomCmd::Api(cmd) => match cmd {
                RoomApiCmd::Read { name, reply } => {
                    let _ = reply.send(self.room_vars.get(&name).map(str::to_owned));
                }
                RoomApiCmd::Save { name, value, reply } => {
                    let saved = set_variable(
                        &mut self.room_vars,
                        &self.app,
                        &self.url,
                        &self.sessions,
                        &mut self.var_listeners,
                        Writer::RoomApi,
                        &name,
                        &value,
                    );
                    let _ = reply.send(saved.map_err(|e| e.to_string()));
                }
                RoomApiCmd::ListenVariable { name, tx } => self.var_listeners.add(name, tx),
                RoomApiCmd::ListenEvent { name, tx } => self.event_listeners.add(name, tx),
                RoomApiCmd::PruneListeners { name } => {
                    self.var_listeners.prune(&name);
                    self.event_listeners.prune(&name);
                }
            },
            RoomCmd::AdminListen { tx, overflow } => {
                let snapshot = self.sessions.values().map(|s| {
                    let name = s
                        .user_id()
                        .and_then(|id| self.room.user(id))
                        .map(|u| u.profile.name.clone())
                        .unwrap_or_default();
                    member_join(&s.info, &name, &self.url)
                });
                if send_admin_events(&tx, &overflow, snapshot) {
                    self.admins.push(AdminListener { tx, overflow });
                }
            }
            RoomCmd::AdminBan { uuid, reason } => {
                self.kick_sessions(&uuid, "banned", &reason);
            }
            RoomCmd::Refresh => self.request_refresh(),
            RoomCmd::AdminMessage(message) => {
                let frame = wire::direct(Top::SendUserMessage(message));
                Fanout::new(&mut self.sessions).each_all(&frame);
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
            Ok(RefreshStep::Metadata { epoch, details, defs }) => {
                if epoch == self.map_epoch {
                    // Pin the first successful group for this actor's lifetime.
                    if self.player_variable_scope == PlayerVariableScope::Unresolved {
                        self.player_variable_scope = PlayerVariableScope::from_details(&self.app, &details);
                    }
                    self.details = details;
                    self.version += 1;
                    self.map_warning = defs.as_ref().err().copied();
                    self.room_vars.reload(defs.ok());
                    self.vars_loaded = std::time::Instant::now();
                    self.flush_retries();
                    self.fanout_refresh();
                }
            }
            Err(error) => tracing::error!(%error, room = %self.url, "the Admin map refresh task failed"),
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
                let dir = details["wamUrl"]
                    .as_str()
                    .map(|url| crate::map_storage::world_folder(&self.app.config, url))
                    .unwrap_or_default();
                let app = self.app.clone();
                self.refresh_task = Some(tokio::spawn(async move {
                    if let Some(mut old) = old_map {
                        old.drain().await;
                    }
                    let map =
                        MapFile::open(app.storage.clone(), map_ref, dir, resource_url::ResourceUrl::new(app)).await;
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
        let wam = self.map.as_ref().and_then(|map| Some((map.rel.clone(), map.wam.clone()?)));
        self.refresh_task = Some(tokio::spawn(async move {
            let defs = room_map::variable_defs_from_details(
                &app,
                &details,
                wam.as_ref().map(|(rel, wam)| (rel.as_str(), wam)),
            )
            .await;
            RefreshStep::Metadata { epoch, details, defs }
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
