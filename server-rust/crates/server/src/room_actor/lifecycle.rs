use super::*;

impl RoomActor {
    fn remove_session(&mut self, user: UserId) -> Option<Arc<Session>> {
        let session = self.sessions.remove(&user)?;
        self.owners.remove(&user);
        for (recipient, invitation_id) in self.invitations.left(user) {
            self.close_invitation(recipient, invitation_id);
        }
        tell_admins(
            &mut self.admins,
            &serde_json::json!({"type": "MemberLeave", "data": {"uuid": session.info.user_uuid}}).to_string(),
        );
        Some(session)
    }

    fn leave_session(&mut self, user: UserId) -> Option<Arc<Session>> {
        let changes = self.variables.moved(self.room.position_of(user), None);
        self.room.leave(user, &mut Fanout::new(&mut self.sessions));
        Fanout::new(&mut self.sessions).variables(changes);
        self.remove_session(user)
    }

    pub(super) fn kick_sessions(&mut self, uuid: &str, kind: &str, reason: &str) {
        use pb::server_to_client_message::Message as Top;
        for id in self.room.ids_of(uuid) {
            if let Some(session) = self.leave_session(id) {
                session.push(wire::direct(Top::BanUserMessage(pb::BanUserMessage {
                    r#type: kind.into(),
                    message: reason.to_owned(),
                })));
                session.end_after_queued();
            }
        }
    }

    /// Whether the room still could not be loaded. The caller is refused, and the next one gets a fresh lookup:
    /// another handle (e.g. an admin socket) can keep the failed room alive.
    pub(super) fn retry_unavailable(&mut self) -> bool {
        let unavailable = self.player_variable_scope == PlayerVariableScope::Unresolved;
        if unavailable && self.refresh_task.is_none() && self.pending_refresh_load.is_none() {
            self.request_refresh();
        }
        unavailable
    }

    /// Answers from the current WAM, or from storage when this room's copy is out of date.
    pub(super) fn ask_wam<T: Send + 'static>(
        &self,
        mut reply: tokio::sync::oneshot::Sender<T>,
        answer: impl FnOnce(Option<&Wam>) -> T + Send + 'static,
    ) {
        let Some(map) = room_map::map_ref(&self.app, &self.url, &self.details) else {
            let _ = reply.send(answer(None));
            return;
        };
        if let Some(wam) = self.current_meeting_wam(&map.path) {
            let _ = reply.send(answer(Some(wam)));
            return;
        }
        // Storage may be remote. Keep the room mailbox responsive during an alias reload.
        let storage = self.app.storage.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = reply.closed() => {}
                result = room_map::meeting_wam(&storage, &map.path) => {
                    let _ = reply.send(answer(result.ok().flatten().as_ref()));
                }
            }
        });
    }

    pub(super) fn handle_connect(&mut self, session: Arc<Session>) {
        if self.retry_unavailable() {
            refuse(&session, ROOM_UNAVAILABLE);
            return;
        }
        let commands = self.map.as_ref().map_or_else(Vec::new, |m| {
            m.history.lock().after(SystemClock.monotonic_ms(), session.info.last_command_id.as_deref())
        });
        session.push(wire::direct(pb::server_to_client_message::Message::RoomConnectedMessage(
            pb::RoomConnectedMessage {
                edit_map_commands_array_message: Some(pb::EditMapCommandsArrayMessage { edit_map_commands: commands }),
                tag: session.info.tags.clone(),
                // The front keeps a player out of the areas it may not enter unless it edits the map (93fe50b5d7).
                can_edit: session.info.can_edit,
            },
        )));
        self.loading.push(session);
    }

    fn room_listeners(&self) -> impl Iterator<Item = &Arc<Session>> {
        self.sessions.values().chain(&self.loading)
    }

    pub(super) fn broadcast_to_room(&self, frame: Frame) {
        for listener in self.room_listeners() {
            listener.push(frame.clone());
        }
    }

    pub(super) fn handle_edit(&mut self, session: Arc<Session>, command: pb::EditMapCommandMessage) {
        let outcome = match &mut self.map {
            Some(m) => m.submit(Pending::Edit { session, command }),
            None => {
                Some(Outcome::Edited { session, id: command.id, result: Err("This map cannot be edited".to_owned()) })
            }
        };
        self.deliver_map(outcome);
    }

    pub(super) fn handle_map_files(&mut self, change: MapChange) {
        let Some(m) = self.map.as_mut().filter(|m| change.concerns(&m.rel)) else { return };
        match change {
            // The users are asked to reload: the file they have is not the one the room now uses.
            MapChange::Replaced(_) | MapChange::PublishedFiles(_) => {
                let outcome = m.submit(Pending::Load { refresh: None });
                self.deliver_map(outcome);
            }
            // Like the back: deleteMapMessage, then the connection closes ("Map was deleted.").
            MapChange::Deleted(_) | MapChange::DeletedFiles(_) => {
                m.wam = None;
                // Drop the senders so each gRPC stream drains its queued updates and ends.
                self.var_listeners = Listeners::default();
                self.event_listeners = Listeners::default();
                m.queue.clear();
                m.min_load_seq = m.load_seq;
                self.retries.retain(|request| {
                    if let variables::PendingVariable::Join(session, ..) = request {
                        session.end_after_queued();
                        return false;
                    }
                    true
                });
                self.pending_refresh_load = None;
                self.finish_refresh();
                let frame =
                    wire::direct(pb::server_to_client_message::Message::DeleteMapMessage(pb::DeleteMapMessage {}));
                for s in self.room_listeners() {
                    s.push(frame.clone());
                    s.end_after_queued();
                }
            }
        }
    }

    pub(super) fn handle_join(
        &mut self,
        session: Arc<Session>,
        mut request: wa_core::room::JoinRequest,
        player_variables: Option<Box<PendingVariables>>,
    ) {
        if session.is_disconnecting() {
            return;
        }
        if self.player_variable_scope == PlayerVariableScope::Unresolved {
            refuse(&session, ROOM_UNAVAILABLE);
            return;
        }
        let player_variables = player_variables.map(|pending| Box::new(pending.finish(&self.app.redis)));
        let snapshot = if let Some(owner) = &player_variables {
            let (visible, snapshot) = owner.join();
            request.variables = visible;
            snapshot
        } else {
            if matches!(self.player_variable_scope, PlayerVariableScope::World(_)) {
                request.variables = wa_core::user::VisibleVariables::new(Default::default(), Some(Default::default()));
            }
            Vec::new()
        };
        let at = (f64::from(request.position.x), f64::from(request.position.y));
        let from =
            request.profile.tab_id.as_deref().and_then(|tab| self.room.position_of_tab(&request.profile.uuid, tab));
        // Stage occupancy too: crossing a boundary can unlock an area or change its capacity flag.
        let mut areas = self.variables.clone();
        let changes = areas.moved(from, Some(at));
        let current = areas
            .all()
            .map(|((area, property, key), value)| pb::AreaPropertyVariableMessage {
                area_id: area.clone(),
                property_id: property.clone(),
                key: key.clone(),
                value: value.clone(),
            })
            .collect();
        let readable = self
            .room_vars
            .readable(&session.info.tags)
            .into_iter()
            .map(|(name, value)| pb::VariableMessage { name, value })
            .collect();
        self.loading.retain(|s| !Arc::ptr_eq(s, &session));
        let mut fanout = Fanout { sessions: &mut self.sessions, joining: Some(session.clone()) };
        let Some(joined) = self.room.try_join(request, &mut fanout, |id, req| {
            session.complete_join(
                id,
                wire::direct(pb::server_to_client_message::Message::RoomJoinedMessage(pb::RoomJoinedMessage {
                    current_user_id: id,
                    character_textures: wire::textures_to(&req.profile.textures),
                    companion_texture: req
                        .profile
                        .companion
                        .as_ref()
                        .map(|c| pb::CompanionTextureMessage { url: c.url.clone(), id: c.id.clone() }),
                    can_edit: req.profile.can_edit,
                    activated_invite_user: session.info.activated_invite_user,
                    user_room_token: session.info.user_room_token.clone(),
                    area_property_variable: current,
                    variable: readable,
                    item: self
                        .items
                        .iter()
                        .map(|(id, state)| pb::ItemStateMessage { item_id: *id, state_json: state.clone() })
                        .collect(),
                    player_variable: snapshot,
                    applications: session.info.applications.clone(),
                })),
            )
        }) else {
            return;
        };
        self.variables = areas;
        self.api_hold = None;
        if let Some(owner) = player_variables {
            self.owners.insert(joined.user_id, owner);
        }
        if let Some(warning) = self.variable_warning() {
            session.push(wire::sub(pb::sub_message::Message::ErrorMessage(pb::ErrorMessage {
                message: warning.to_owned(),
            })));
        }
        Fanout::new(&mut self.sessions).variables(changes);
        if joined.duplicate {
            session.push(wire::direct(pb::server_to_client_message::Message::DuplicateUserConnectedMessage(
                pb::DuplicateUserConnectedMessage {},
            )));
        }
        if let Some(old) = joined.replaced.and_then(|id| self.remove_session(id)) {
            old.end_replaced();
        }
        if !self.admins.is_empty() {
            let name = self.room.user(joined.user_id).map(|u| u.profile.name.clone()).unwrap_or_default();
            tell_admins(&mut self.admins, &member_join(&session.info, &name, &self.url));
        }
    }

    pub(super) fn handle_leave(&mut self, session: Arc<Session>) {
        if let Some(user) = session.user_id() {
            self.leave_session(user);
        } else {
            use variables::PendingVariable::{Join, PlayerEvent};
            self.loading.retain(|s| !Arc::ptr_eq(s, &session));
            self.retries.retain(|request| {
                !matches!(request, Join(waiting, ..) | PlayerEvent(waiting, ..) if Arc::ptr_eq(waiting, &session))
            });
        }
    }

    pub(super) fn handle_details(&mut self, user: UserId, change: wa_core::user::DetailsChange) {
        let expired = change.variable.as_ref().is_some_and(|variable| self.player_variable(user, variable));
        self.room.update_details_with_expiry(user, change, expired, &mut Fanout::new(&mut self.sessions));
    }

    pub(super) fn send_position(
        &self,
        user: UserId,
        target: &wa_core::room::User,
        action: pb::ask_position_message::AskType,
    ) {
        use pb::ask_position_message::AskType;
        use pb::server_to_client_message::Message as Top;
        let Some(session) = self.sessions.get(&user) else { return };
        let position = Some(wire::position_to(&target.position));
        session.push(wire::direct(match action {
            AskType::Locate => Top::LocatePositionMessage(pb::LocatePositionMessage {
                position,
                user_id: target.id,
                user_uuid: target.profile.uuid.clone(),
            }),
            AskType::Move => Top::MoveToPositionMessage(pb::MoveToPositionMessage { position }),
        }));
    }
}
