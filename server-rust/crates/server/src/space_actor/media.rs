use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use wa_core::space::{MediaConfig, SpaceEvent, SpaceSink, SpaceUser};
use wa_proto::messages as pb;

use super::recording::RecordingQueries;
use super::{Recipient, SpaceCmd};
use crate::json_patch;
use crate::livekit::Livekit;
use crate::livekit_room::{Completion, Lease};
use crate::outbox::Frame;
use crate::wire;

pub(super) struct AwaitingCredentials {
    pub(super) task: tokio::task::JoinHandle<Result<crate::admin_types::LivekitCredentials, String>>,
    pub(super) queued: VecDeque<SpaceCmd>,
}

impl AwaitingCredentials {
    pub(super) fn spawn(admin: Arc<crate::admin_api::AdminApi>, play_uri: String, first_cmd: Option<SpaceCmd>) -> Self {
        let task = tokio::spawn(async move { admin.livekit_credentials(&play_uri).await });
        let queued = first_cmd.into_iter().collect();
        Self { task, queued }
    }

    pub(super) fn queue(&mut self, cmd: SpaceCmd) {
        match cmd {
            SpaceCmd::Leave { session, id, query_id } => {
                let mut remaining = VecDeque::with_capacity(self.queued.len());
                while let Some(queued) = self.queued.pop_front() {
                    match queued {
                        SpaceCmd::Join { session: join_session, user, query_id: join_query_id, .. }
                            if user.space_user_id == id && Arc::ptr_eq(&join_session, &session) =>
                        {
                            join_session.push(wire::answer_error(join_query_id, "Left space before join completed"));
                        }
                        SpaceCmd::StateQuery {
                            session: query_session,
                            id: query_user_id,
                            query_id: state_query_id,
                            ..
                        } if query_user_id == id && Arc::ptr_eq(&query_session, &session) => {
                            query_session.push(wire::answer_error(
                                state_query_id,
                                "Error received from the back: Error while handling query : Left space before query completed}",
                            ));
                        }
                        SpaceCmd::Relayed { session: peer, id: user, command }
                            if user == id && Arc::ptr_eq(&peer, &session) =>
                        {
                            if let SpaceCmd::StateQuery { query_id, .. } = *command {
                                peer.push(wire::answer_error(query_id, "Error received from the back: Error while handling query : Left space before query completed}"));
                            }
                        }
                        other => remaining.push_back(other),
                    }
                }
                self.queued = remaining;
                if let Some(query_id) = query_id {
                    session.push(wire::answer(
                        query_id,
                        pb::answer_message::Answer::LeaveSpaceAnswer(pb::LeaveSpaceAnswer {}),
                    ));
                }
            }
            other => self.queued.push_back(other),
        }
    }

    /// Whether a recording waits for the credentials. A later stop must not overtake it.
    pub(super) fn holds_recording(&self) -> bool {
        !self.queued.is_empty()
    }

    pub(super) fn finish(
        self,
        result: Result<Result<crate::admin_types::LivekitCredentials, String>, tokio::task::JoinError>,
        media_config: &mut MediaConfig,
        media: &mut Media,
    ) -> (VecDeque<SpaceCmd>, bool) {
        let mut world_records = false;
        match result {
            Ok(Ok(credentials)) => {
                world_records = credentials.auto_recording == Some(true);
                *media_config = media_config.with_world_threshold(credentials.max_users_for_webrtc);
                media.livekit = Some(Livekit {
                    host: credentials.livekit_host.trim_end_matches('/').to_owned(),
                    key: credentials.livekit_api_key,
                    secret: credentials.livekit_api_secret,
                });
            }
            Ok(Err(error)) => tracing::error!(%error, "the admin did not give LiveKit credentials"),
            Err(error) => tracing::error!(%error, "the LiveKit credential task failed"),
        }
        media_config.livekit = media.livekit.is_some();
        (self.queued, world_records)
    }
}

/// Answers the queries that waited for credentials that did not come.
pub(super) fn refuse_queries(queued: VecDeque<SpaceCmd>, reason: &str) {
    for cmd in queued {
        if let SpaceCmd::Relayed { session, command, .. } = cmd
            && let SpaceCmd::StateQuery { query_id, .. } = *command
        {
            session.push(wire::answer_error(
                query_id,
                format!("Error received from the back: Error while handling query : {reason}}}"),
            ));
        }
    }
}

fn state_patch(name: String, patch: String) -> Frame {
    wire::sub(pb::sub_message::Message::SpaceStatePatchMessage(pb::SpaceStatePatchMessage { space_name: name, patch }))
}

pub(super) fn metadata_json(entries: impl Iterator<Item = (String, String)>) -> String {
    let fields: Vec<String> = entries.map(|(k, raw)| format!("{}:{}", serde_json::Value::String(k), raw)).collect();
    format!("{{{}}}", fields.join(","))
}

pub(super) struct Out<'a> {
    pub(super) name: &'a str,
    pub(super) sessions: &'a HashMap<String, Arc<dyn Recipient>>,
    pub(super) media: &'a mut Media,
}

/// What the media events of a space need: LiveKit, the name of the space's room there, an HTTP client.
pub(super) struct Media {
    pub(super) stops: RecordingQueries,
    pub(super) recording_shutdown: tokio::sync::watch::Sender<bool>,
    // Each in-flight egress RPC holds a receiver until the provider answers.
    pub(super) egress_calls: tokio::sync::watch::Sender<()>,
    pub(super) lease: Lease,
    pub(super) opening: Option<Completion>,
    pub(super) ready: bool,
    pub(super) replies: tokio::sync::mpsc::WeakSender<SpaceCmd>,
    pub(super) livekit: Option<Livekit>,
    pub(super) room: String,
    pub(super) http: reqwest::Client,
}

pub(super) struct SystemClock;
impl wa_core::room::Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
    }
}

impl Out<'_> {
    fn send(&self, to: &[&str], frame: &Frame) {
        for id in to {
            if let Some(s) = self.sessions.get(*id) {
                s.push(frame.clone());
            }
        }
    }

    pub(super) fn private(&self, receiver: &str, sender: &SpaceUser, event: pb::private_space_event::Event) {
        let frame = wire::sub(pb::sub_message::Message::PrivateEvent(pb::PrivateEventPusherToFront {
            space_name: self.name.to_owned(),
            receiver_user_id: receiver.to_owned(),
            sender: Some(wire::space_user_to(sender)),
            space_event: Some(pb::PrivateSpaceEvent { event: Some(event) }),
        }));
        self.send(&[receiver], &frame);
    }

    fn private_all(&self, to: &[&str], sender: &SpaceUser, event: impl Fn() -> pb::private_space_event::Event) {
        for r in to {
            self.private(r, sender, event());
        }
    }

    pub(super) fn change_room(&mut self, open: bool) {
        let Some(lk) = self.media.livekit.clone() else { return };
        let done = self.media.lease.change(lk, open);
        let revision = self.media.lease.revision();
        self.media.ready = false;
        self.media.opening = open.then(|| done.clone());
        let replies = self.media.replies.clone();
        // Reserve the deletion revision now, but let the last publisher's recording
        // settle before deleting. A reopened room gets its own set of calls.
        let closing =
            (!open).then(|| std::mem::replace(&mut self.media.egress_calls, tokio::sync::watch::Sender::new(())));
        tokio::spawn(async move {
            if let Some(calls) = closing {
                calls.closed().await;
            }
            let success = done.await.is_ok();
            if open && let Some(tx) = replies.upgrade() {
                let _ = tx.send(SpaceCmd::RoomReady { revision, success }).await;
            }
        });
    }

    pub(super) fn invite(&mut self, user: &SpaceUser) {
        if !self.media.ready {
            if self.media.opening.is_none() {
                self.change_room(true);
            }
            return;
        }
        let Some(lk) = &self.media.livekit else { return };
        let token = lk.participant_token(&self.media.room, &user.space_user_id, &user.name, &user.uuid);
        let invitation = pb::LivekitInvitationMessage { token, server_url: lk.server_url() };
        self.private(&user.space_user_id, user, pb::private_space_event::Event::LivekitInvitationMessage(invitation));
    }
}

impl SpaceSink for Out<'_> {
    fn emit(&mut self, to: &[&str], event: SpaceEvent<'_>) {
        use pb::private_space_event::Event as P;
        use pb::sub_message::Message as Sub;
        let name = self.name.to_owned();
        let frame = match event {
            SpaceEvent::UserAdded(u) => wire::sub(Sub::AddSpaceUserMessage(pb::AddSpaceUserMessage {
                space_name: name,
                user: Some(wire::space_user_to(u)),
            })),
            SpaceEvent::UserUpdated(user, fields) => {
                wire::sub(Sub::UpdateSpaceUserMessage(wire::space_user_update(name, user, fields)))
            }
            SpaceEvent::UserRemoved(id) => {
                wire::sub(Sub::RemoveSpaceUserMessage(pb::RemoveSpaceUserPusherToFrontMessage {
                    space_name: name,
                    space_user_id: id.to_owned(),
                }))
            }
            SpaceEvent::InitUsers(users, metadata) => {
                wire::sub(Sub::InitSpaceUsersMessage(pb::InitSpaceUsersMessage {
                    space_name: name,
                    users: users.into_iter().map(wire::space_user_to).collect(),
                    metadata: metadata_json(metadata.iter().map(|(k, v)| (k.clone(), v.clone()))),
                    state: String::new(),
                }))
            }
            SpaceEvent::StateReplace(state) => {
                state_patch(name, serde_json::json!([{"op": "replace", "path": "", "value": state}]).to_string())
            }
            SpaceEvent::StatePatch { before, after } => {
                let (Ok(before), Ok(after)) = (serde_json::to_value(before), serde_json::to_value(after)) else {
                    return;
                };
                let patch = json_patch::diff(&before, &after);
                if patch.is_empty() {
                    return;
                }
                state_patch(name, serde_json::Value::Array(patch).to_string())
            }
            SpaceEvent::Metadata(delta) => wire::sub(Sub::UpdateSpaceMetadataMessage(pb::UpdateSpaceMetadataMessage {
                space_name: name,
                metadata: metadata_json(delta.iter().cloned()),
            })),
            SpaceEvent::Switch(user, comm) => {
                let strategy = comm.name().to_owned();
                return self.private(&user.space_user_id, user, P::SwitchMessage(pb::SwitchMessage { strategy }));
            }
            SpaceEvent::FinalizeSwitch(user, comm) => {
                let strategy = comm.name().to_owned();
                return self.private(
                    &user.space_user_id,
                    user,
                    P::FinalizeSwitchMessage(pb::FinalizeSwitchMessage { strategy }),
                );
            }
            SpaceEvent::LivekitInvite(user) => return self.invite(user),
            SpaceEvent::LivekitDisconnect(user) => {
                return self.private(
                    &user.space_user_id,
                    user,
                    P::LivekitDisconnectMessage(pb::LivekitDisconnectMessage {}),
                );
            }
            SpaceEvent::StopEgress(egress_id) => return self.media.stop_egress(egress_id),
            SpaceEvent::RecordingUnexpectedlyStopped(user) => {
                let stopped = P::RecordingUnexpectedlyStoppedMessage(pb::RecordingUnexpectedlyStoppedPrivateMessage {});
                return self.private(&user.space_user_id, user, stopped);
            }
            SpaceEvent::LivekitRoom(open) => return self.change_room(open),
            SpaceEvent::WebRtcStart { sender, initiator, connection_id } => {
                return self.private_all(to, sender, || {
                    P::WebRtcStartMessage(pb::WebRtcStartMessage {
                        user_id: sender.space_user_id.clone(),
                        initiator,
                        connection_id: connection_id.to_owned(),
                    })
                });
            }
            SpaceEvent::WebRtcDisconnect(sender) => {
                return self.private_all(to, sender, || {
                    P::WebRtcDisconnectMessage(pb::WebRtcDisconnectMessage { user_id: sender.space_user_id.clone() })
                });
            }
        };
        self.send(to, &frame);
    }
}

/// Never, without a deadline.
pub(super) async fn sleep_until_ms(deadline: Option<u64>) {
    let Some(at) = deadline else { return std::future::pending().await };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    tokio::time::sleep(std::time::Duration::from_millis(at.saturating_sub(now))).await;
}

/// Unique enough to tell two instances of the same space apart in connection ids.
pub(super) fn rand_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.finish()
}
