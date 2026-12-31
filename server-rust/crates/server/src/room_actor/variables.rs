//! Room and area variables, and the events of the scripting API.

use super::*;

pub(super) enum PendingVariable {
    Join(Arc<Session>, Box<JoinRequest>, Option<Box<PendingVariables>>),
    PlayerEvent(Arc<Session>, i32, pb::SendEventQuery),
    AcceptedEvent(UserId, pb::SendEventQuery),
    Read(String, tokio::sync::oneshot::Sender<Result<Option<String>, String>>),
    Write(VariableSource, String, String),
}

impl RoomActor {
    /// Publish definition changes to clients that already joined. A revoked value is
    /// cleared only for clients that could read it before the refresh.
    pub(super) fn install_variables(&mut self, reload: VariableReload) -> bool {
        let before = self.room_vars.published();
        if !apply_variable_reload(
            self.map_epoch,
            &mut self.meeting_tags,
            &mut self.variable_source,
            &mut self.room_vars,
            &mut self.map_warning,
            &mut self.redis_recovery,
            reload,
        ) {
            return false;
        }
        let after = self.room_vars.published();
        for name in before.keys().chain(after.keys().filter(|name| !before.contains_key(*name))) {
            let old = before.get(name);
            let new = after.get(name);
            if old == new {
                continue;
            }
            let value = new.map_or("", |var| var.value.as_str());
            let changed = old.map(|var| &var.value) != new.map(|var| &var.value);
            if changed {
                self.var_listeners.send(name, value.to_owned());
            }
            let update = room_variable_frame(name, value);
            let clear = room_variable_frame(name, "");
            for session in self.sessions.values() {
                let tags = &session.info.tags;
                let was_visible = old.is_some_and(|var| var.visible_to(tags));
                let visible = new.is_some_and(|var| var.visible_to(tags));
                if visible && (changed || !was_visible) {
                    session.push(update.clone());
                } else if !visible && was_visible {
                    session.push(clear.clone());
                }
            }
        }
        true
    }

    pub(super) fn player_variable(&mut self, user: UserId, variable: &wa_core::user::PlayerVariable) -> bool {
        let Some(author) = self.sessions.get(&user).cloned() else { return false };
        let logged = author.info.is_logged;
        let siblings: Vec<_> = if variable.persist {
            self.room
                .ids_of(&author.info.user_uuid)
                .into_iter()
                .filter(|id| *id != user && self.sessions.get(id).is_some_and(|s| s.info.is_logged == logged))
                .collect()
        } else {
            Vec::new()
        };
        let now = crate::redis_store::now_ms();
        let expires = if logged && variable.persist {
            crate::player_variables::ttl(variable.ttl, self.app.config.player_variables_max_ttl)
                .map(|duration| crate::player_variables::deadline(now, duration))
        } else {
            None
        };
        let apply = |owner: &mut OwnerVariables, writer: Option<&crate::redis_store::RedisStore>| {
            let expired = owner.expire_other_scope(variable, now);
            (expired, owner.apply(variable, writer, expires))
        };
        // Commit in room mailbox order, before publishing to any owner or watcher.
        let (author_expired, resolved) =
            self.owners.get_mut(&user).map(|owner| apply(owner, Some(&self.app.redis))).unwrap_or_default();
        if let Some(resolved) = resolved
            && (resolved.value != variable.value || !siblings.is_empty())
        {
            send_owner_variable(&author, user, resolved);
        }
        for id in siblings {
            let (expired, resolved) = match self.owners.get_mut(&id) {
                Some(owner) => apply(owner, None),
                None => (false, Some(variable.clone())),
            };
            let change = wa_core::user::DetailsChange { variable: Some(variable.clone()), ..Default::default() };
            self.room.update_details_with_expiry(id, change, expired, &mut Fanout::new(&mut self.sessions));
            if let (Some(session), Some(value)) = (self.sessions.get(&id), resolved) {
                send_owner_variable(session, id, value);
            }
        }
        author_expired
    }

    pub(super) fn read_variable(
        &mut self,
        name: String,
        reply: tokio::sync::oneshot::Sender<Result<Option<String>, String>>,
    ) {
        if self.retry_unavailable() {
            let _ = reply.send(Err(ROOM_UNAVAILABLE.to_owned()));
        } else if !self.retries.is_empty() {
            self.retries.push(PendingVariable::Read(name, reply));
        } else {
            let _ = reply.send(Ok(self.room_vars.get(&name).map(str::to_owned)));
        }
    }

    pub(super) async fn variables(&mut self, cmd: RoomCmd) {
        match cmd {
            RoomCmd::SetAreaVariable { session, variable: v } => {
                let Some(wam) = self.map.as_ref().and_then(|m| m.wam.as_ref()) else { return };
                // A refusal is silent, as on the back.
                if areas::may_set(wam.areas(), &v.area_id, &v.property_id, &session.info.tags)
                    && self.variables.set(&v.area_id, &v.property_id, &v.key, &v.value)
                {
                    Fanout::new(&mut self.sessions)
                        .each_all(&variable_frame((v.area_id, v.property_id, v.key), v.value));
                }
            }
            RoomCmd::Event { sender, name, data, targets } => self.dispatch_event(sender, name, data, targets),
            RoomCmd::Variable { session, room, name, value } => {
                self.write_variable(VariableSource::Player { session, _room: room }, name, value);
            }
            _ => {}
        }
    }

    pub(super) fn player_event(&mut self, session: Arc<Session>, query_id: i32, event: pb::SendEventQuery) {
        let Some(sender) = session.user_id().filter(|id| self.sessions.contains_key(id)) else {
            session.push(wire::answer_error(query_id, "Not joined"));
            return;
        };
        // Acknowledge receipt now, but publish after this player's queued writes even if they leave.
        let pending_write = self.retries.iter().any(|request| {
            matches!(request, PendingVariable::Write(VariableSource::Player { session: writer, .. }, ..)
                if Arc::ptr_eq(writer, &session))
        });
        if pending_write {
            self.retries.push(PendingVariable::AcceptedEvent(sender, event));
        } else {
            self.dispatch_event(Some(sender), event.name, event.data, event.target_user_ids);
        }
        session.push(wire::answer(query_id, pb::answer_message::Answer::SendEventAnswer(pb::SendEventAnswer {})));
    }

    pub(super) fn dispatch_event(
        &mut self,
        sender: Option<UserId>,
        name: String,
        data: Option<prost_types::Value>,
        targets: Vec<UserId>,
    ) {
        if targets.is_empty() {
            self.event_listeners.send(&name, (data.clone(), sender));
        }
        let frame = wire::sub(pb::sub_message::Message::ReceivedEventMessage(pb::ReceivedEventMessage {
            name,
            data,
            sender_id: sender,
        }));
        if targets.is_empty() {
            self.broadcast_to_room(frame);
        } else {
            Fanout::new(&mut self.sessions).each(&targets, &frame);
        }
    }

    pub(super) fn write_variable(&mut self, source: VariableSource, name: String, value: String) {
        if self.retry_unavailable() {
            source.finish(Err(VariableError(ROOM_UNAVAILABLE.to_owned())));
            return;
        }
        if !self.retries.is_empty() {
            self.retries.push(PendingVariable::Write(source, name, value));
            return;
        }
        let result = self.try_write_variable(&source, &name, &value);
        if result.is_err() && self.vars_loaded.elapsed() >= std::time::Duration::from_secs(10) {
            tracing::warn!(%self.url, %name, "a variable was refused: reading the map again");
            self.retries.push(PendingVariable::Write(source, name, value));
            self.spawn_variable_reload();
        } else {
            source.finish(result);
        }
    }

    pub(super) fn flush_retries(&mut self) {
        // Preserve mailbox order, including reads between writes and after a stale reload.
        for request in std::mem::take(&mut self.retries) {
            match request {
                PendingVariable::Join(session, request, player_variables) => {
                    self.handle_join(session, *request, player_variables);
                }
                PendingVariable::PlayerEvent(session, query_id, event) => self.player_event(session, query_id, event),
                PendingVariable::AcceptedEvent(sender, event) => {
                    self.dispatch_event(Some(sender), event.name, event.data, event.target_user_ids);
                }
                PendingVariable::Read(name, reply) => self.read_variable(name, reply),
                PendingVariable::Write(source, name, value) => {
                    let result = self.try_write_variable(&source, &name, &value);
                    source.finish(result);
                }
            }
        }
    }

    // A WAM outside our storage may still supply a readable Tiled map. Without its
    // declarations neither a client nor the Room API can establish permission to write.
    fn external_wam_read_only(&self) -> Option<&'static str> {
        let external = self.map.is_none() || matches!(self.variable_source, Some(room_map::MapSource::Remote(_)));
        (external && self.details["wamUrl"].is_string() && self.map_warning.is_some()).then_some(
            "Room variables are read-only because the server could not load this external map's variable rules.",
        )
    }

    pub(super) fn variable_warning(&self) -> Option<&'static str> {
        self.external_wam_read_only().or(self.map_warning)
    }

    fn try_write_variable(&mut self, source: &VariableSource, name: &str, value: &str) -> Result<(), VariableError> {
        if let Some(reason) = self.external_wam_read_only() {
            return Err(VariableError(reason.to_owned()));
        }
        let writer = match source {
            VariableSource::Player { session, .. } => player(&self.room, session),
            VariableSource::Api { .. } => Writer::RoomApi,
        };
        let change = if self.redis_recovery.is_empty() {
            self.room_vars.set(name, value, writer)?
        } else {
            self.room_vars.set_during_recovery(name, value, writer)?
        };
        if let Some(change) = change {
            if change.persist {
                self.app.redis.save_room_variable(&self.url, name, value);
            }
            publish_variable(&self.sessions, &mut self.var_listeners, change.readable_by.as_ref(), name, value);
        }
        let retention = self.app.config.client_disconnection_retention;
        if let VariableSource::Api { room, .. } = source
            && !retention.is_zero()
            && self.sessions.is_empty()
        {
            self.api_hold = Some((room.clone(), tokio::time::Instant::now() + retention));
        }
        Ok(())
    }
}

fn send_owner_variable(session: &Session, id: UserId, variable: wa_core::user::PlayerVariable) {
    let details = wa_core::user::DetailsChange { variable: Some(variable), ..Default::default() };
    session.push(wire::sub(pb::sub_message::Message::PlayerDetailsUpdatedMessage(pb::PlayerDetailsUpdatedMessage {
        user_id: id,
        details: Some(wire::details_to(&details)),
    })));
}

pub(super) enum VariableSource {
    // The player may leave while this write waits in retries. Release the room
    // only once the write is refused or handed off to the shared Redis writer.
    Player { session: Arc<Session>, _room: RoomHandle },
    Api { room: RoomHandle, reply: tokio::sync::oneshot::Sender<Result<(), String>> },
}

impl VariableSource {
    fn finish(self, result: Result<(), VariableError>) {
        match self {
            Self::Player { session, .. } => {
                if let Err(error) = result {
                    refuse(&session, error);
                }
            }
            Self::Api { reply, .. } => {
                let _ = reply.send(result.map_err(|error| error.to_string()));
            }
        }
    }
}
