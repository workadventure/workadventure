//! From the core's events to the sessions: each frame encoded once.

use super::*;

pub(super) fn variable_frame((area, property, key): VarKey, value: String) -> Frame {
    wire::sub(pb::sub_message::Message::AreaPropertyVariableMessage(pb::AreaPropertyVariableMessage {
        area_id: area,
        property_id: property,
        key,
        value,
    }))
}

fn details_frame(user_id: UserId, change: &DetailsChange) -> Frame {
    wire::sub(pb::sub_message::Message::PlayerDetailsUpdatedMessage(pb::PlayerDetailsUpdatedMessage {
        user_id,
        details: Some(wire::details_to(change)),
    }))
}

/// Encodes each event once, then hands the bytes to every recipient.
pub(super) struct Fanout<'a> {
    pub(super) sessions: &'a mut Sessions,
    pub(super) joining: Option<Arc<Session>>,
}

impl<'a> Fanout<'a> {
    pub(super) fn new(sessions: &'a mut Sessions) -> Self {
        Self { sessions, joining: None }
    }

    pub(super) fn variables(&self, changes: Vec<(VarKey, String)>) {
        for (key, value) in changes {
            self.each_all(&variable_frame(key, value));
        }
    }

    pub(super) fn each_all(&self, frame: &Frame) {
        for s in self.sessions.values() {
            s.push(frame.clone());
        }
    }

    pub(super) fn each(&self, to: &[UserId], frame: &Frame) {
        for id in to {
            if let Some(s) = self.sessions.get(id) {
                s.push(frame.clone());
            }
        }
    }
}

impl Sink for Fanout<'_> {
    fn emit(&mut self, to: &[UserId], event: Event<'_>) {
        use pb::server_to_client_message::Message as Top;
        use pb::sub_message::Message as Sub;
        let frame = match event {
            Event::RoomJoined(user) => {
                if let Some(session) = self.joining.take() {
                    self.sessions.insert(user.id, session);
                }
                return;
            }
            Event::UserMoved(user) => {
                // Moves coalesce in the outbox: encode once, push as a move.
                let sub = wire::sub_entry(wire::user_moved(user));
                for id in to {
                    if let Some(s) = self.sessions.get(id) {
                        s.push_move(user.id, sub.clone());
                    }
                }
                return;
            }
            Event::UserJoined(user) => {
                self.each(to, &wire::sub(wire::user_joined(user)));
                // UserJoinedMessage has no voice field and the client resets it on every snapshot.
                if user.appearance.show_voice_indicator {
                    let speaking = DetailsChange { show_voice_indicator: Some(true), ..Default::default() };
                    self.each(to, &details_frame(user.id, &speaking));
                }
                return;
            }
            Event::UserLeft(id) => wire::sub(Sub::UserLeftMessage(pb::UserLeftMessage { user_id: id })),
            Event::GroupUpdated(g) => wire::sub(wire::group_update(g)),
            Event::GroupDeleted(id) => wire::sub(Sub::GroupDeleteMessage(pb::GroupDeleteMessage { group_id: id })),
            Event::GroupUsersUpdated(g) => wire::sub(Sub::GroupUsersUpdateMessage(pb::GroupUsersUpdateMessage {
                group_id: g.id,
                user_ids: g.users.clone(),
            })),
            Event::DetailsUpdated(id, change) => details_frame(id, change),
            Event::JoinGroupSpace(g) => wire::direct(Top::JoinSpaceRequestMessage(pb::JoinSpaceRequestMessage {
                space_name: g.space_name.clone(),
                properties_to_sync: ["cameraState", "microphoneState", "screenSharingState"].map(String::from).to_vec(),
            })),
            Event::FollowAbort { leader, follower } => {
                wire::direct(Top::FollowAbortMessage(pb::FollowAbortMessage { leader, follower }))
            }
            Event::Emote(actor, emote) => wire::sub(Sub::EmoteEventMessage(pb::EmoteEventMessage {
                actor_user_id: actor,
                emote: emote.to_owned(),
            })),
            Event::LeaveGroupSpace(name) => wire::direct(Top::LeaveSpaceRequestMessage(pb::LeaveSpaceRequestMessage {
                space_name: name.to_owned(),
            })),
        };
        self.each(to, &frame);
    }
}

impl RoomActor {
    pub(super) fn deliver_map(&mut self, mut first: Option<Outcome>) {
        use pb::sub_message::Message as Sub;
        while let Some(outcome) = first.take().or_else(|| self.map.as_mut()?.pump()) {
            let ok = match &outcome {
                Outcome::Edited { result, .. } => result.is_ok(),
                Outcome::Reloaded => true,
            };
            if ok && let Some(wam) = self.map.as_ref().and_then(|m| m.wam.as_ref()) {
                let changes = self.variables.track(wam.areas(), self.room.positions());
                Fanout::new(&mut self.sessions).variables(changes);
            }
            match outcome {
                // Everyone gets it, the sender included: its pending command is acknowledged by the id.
                Outcome::Edited { result: Ok(echo), .. } => {
                    self.broadcast_to_room(wire::sub(Sub::EditMapCommandMessage(echo)));
                }
                Outcome::Edited { session, id, result: Err(reason) } => {
                    session.push(wire::sub(Sub::EditMapCommandMessage(pb::EditMapCommandMessage {
                        id,
                        edit_map_message: Some(pb::EditMapMessage {
                            message: Some(pb::edit_map_message::Message::ErrorCommandMessage(
                                pb::ErrorCommandMessage { reason },
                            )),
                        }),
                    })));
                }
                // The users are asked to reload: the file they have is not the one the room now uses.
                Outcome::Reloaded => {
                    let frame = wire::direct(pb::server_to_client_message::Message::RefreshRoomMessage(
                        pb::RefreshRoomMessage {
                            room_id: self.url.clone(),
                            version_number: 0,
                            time_to_refresh: Some(30),
                        },
                    ));
                    self.broadcast_to_room(frame);
                }
            }
        }
    }
}
