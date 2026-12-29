//! Between the players of a room: follow, bubble lock, emotes, items, meeting invitations, kicks.

use super::*;

impl RoomActor {
    pub(super) fn close_invitation(&self, recipient: UserId, invitation_id: String) {
        use pb::server_to_client_message::Message as Top;
        if let Some(session) = self.sessions.get(&recipient) {
            session.push(wire::direct(Top::MeetingInvitationRequestClosedMessage(
                pb::MeetingInvitationRequestClosedMessage { invitation_id: Some(invitation_id) },
            )));
        }
    }

    pub(super) async fn social(&mut self, session: Arc<Session>, act: Social) {
        use pb::server_to_client_message::Message as Top;
        let Some(me) = session.user_id().filter(|id| self.sessions.contains_key(id)) else { return };
        let direct = |to: UserId, sessions: &Sessions, m: Top| {
            if let Some(s) = sessions.get(&to) {
                s.push(wire::direct(m));
            }
        };
        let others_in_group =
            |room: &Room| -> Vec<UserId> { room.group_members(me).into_iter().filter(|u| *u != me).collect() };
        match act {
            Social::FollowRequest(mut m) => {
                m.leader = me;
                let user_ids = others_in_group(&self.room);
                for &to in &user_ids {
                    direct(to, &self.sessions, Top::FollowRequestMessage(m));
                }
                if !m.force_follow {
                    direct(
                        me,
                        &self.sessions,
                        Top::FollowRequestSentMessage(pb::FollowRequestSentMessage { user_ids }),
                    );
                }
            }
            Social::FollowConfirmation(m) => {
                if self.room.user(m.leader).is_some() {
                    let messages = self.room.confirm_follow(me, m.leader, &mut Fanout::new(&mut self.sessions));
                    send_follow(messages, &self.sessions);
                }
            }
            Social::FollowAbort(m) => {
                let pending = if me == m.leader { self.room.pending_follow_recipients(me) } else { Vec::new() };
                let messages = self.room.abort_follow(me, m.leader, &mut Fanout::new(&mut self.sessions));
                send_follow(messages, &self.sessions);
                for to in pending {
                    direct(to, &self.sessions, Top::FollowAbortMessage(m));
                }
            }
            Social::LockGroup(lock) => self.room.lock_group(me, lock, &mut Fanout::new(&mut self.sessions)),
            Social::Emote(emote) => {
                if wa_core::social::is_valid_emote(&emote) {
                    self.room.emote(me, &emote, &mut Fanout::new(&mut self.sessions));
                }
            }
            Social::Entity(message) => {
                // The source also plays the echo. Each client applies the audible radius locally.
                if message.entity_event.as_ref().is_some_and(|event| event.event.is_some()) {
                    Fanout::new(&mut self.sessions)
                        .each_all(&wire::sub(pb::sub_message::Message::EntityMessage(message)));
                }
            }
            Social::Item { event, snapshot } => {
                self.items.insert(event.item_id, snapshot);
                Fanout::new(&mut self.sessions).each_all(&wire::sub(pb::sub_message::Message::ItemEventMessage(event)));
            }
            Social::InvitationRequest(m) => {
                let mut recipients = self.room.ids_of(&m.receiver_user_uuid);
                recipients.retain(|&id| id != me);
                if recipients.is_empty() {
                    return;
                }
                let admin = session.info.tags.iter().any(|t| t == "admin");
                if !admin
                    && !self.invitations.try_send(SystemClock.now_ms(), &session.info.user_uuid, &m.receiver_user_uuid)
                {
                    session.push(wire::direct(Top::MeetingInvitationRequestTooHighMessage(
                        pb::MeetingInvitationRequestTooHighMessage {},
                    )));
                    return;
                }
                let sender_name = self.room.user(me).map(|u| u.profile.name.clone()).unwrap_or_default();
                let invitation_id = uuid::Uuid::new_v4().to_string();
                for to in recipients {
                    let received = pb::MeetingInvitationRequestReceivedMessage {
                        sender_user_uuid: session.info.user_uuid.clone(),
                        sender_play_uri: self.url.clone(),
                        sender_name: sender_name.clone(),
                        sender_user_id: Some(me),
                        invitation_id: Some(invitation_id.clone()),
                    };
                    self.invitations.show(to, me, &invitation_id);
                    direct(to, &self.sessions, Top::MeetingInvitationRequestReceivedMessage(received));
                }
            }
            Social::InvitationResponse(m) => {
                let requesters = self.room.ids_of(&m.request_sender_user_uuid);
                let Some(invitation) = self.invitations.dismiss_from(me, &requesters, m.invitation_id.as_deref())
                else {
                    return;
                };
                let responder_name = self.room.user(me).map(|u| u.profile.name.clone()).unwrap_or_default();
                for &to in &requesters {
                    if to == me {
                        continue;
                    }
                    let received = pb::MeetingInvitationResponseReceivedMessage {
                        accepted: m.accept,
                        responder_name: responder_name.clone(),
                    };
                    direct(to, &self.sessions, Top::MeetingInvitationResponseReceivedMessage(received));
                }
                if m.accept {
                    self.invitations.clear(&m.request_sender_user_uuid);
                    // Legacy clients request movement separately. Tagged replies move only the winning tab.
                    if m.invitation_id.is_some()
                        && let Some(sender) = self.room.user(invitation.sender)
                    {
                        self.send_position(me, sender, pb::ask_position_message::AskType::Move);
                    }
                }
                for to in self.room.ids_of(&session.info.user_uuid).into_iter().filter(|u| *u != me) {
                    if self.invitations.dismiss_from(to, &requesters, Some(&invitation.id)).is_none() {
                        continue;
                    }
                    self.close_invitation(to, invitation.id.clone());
                }
            }
        }
    }
}
