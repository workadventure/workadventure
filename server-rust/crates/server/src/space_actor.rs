//! The owner of one space (one task, bounded mailbox), like room_actor for rooms. It answers the join and
//! leave queries itself, so the answer and the messages it causes leave in the right order.

use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use wa_core::space::{
    ClientField, ClientPatch, DetailsUpdate, FilterType, JoinError, MediaConfig, Space, SpaceEvent, SpaceSink,
    SpaceUser,
};
use wa_proto::messages as pb;

use crate::AppState;
use crate::auto_recorder::AutoRecorder;
use crate::json_patch;
use crate::livekit::{self, Livekit};
use crate::livekit_room::{Completion, Lease};
use crate::metrics::METRICS;
use crate::outbox::Frame;
use crate::session::Session;
use crate::wire;
pub(crate) mod relay;

/// The space delivers ordered frames without owning a browser transport.
pub trait Recipient: Send + Sync {
    fn push(&self, frame: Frame);
}

impl Recipient for Session {
    fn push(&self, frame: Frame) {
        Session::push(self, frame);
    }
}

pub const MAILBOX: usize = 1024;

/// Pending and accepted joins share one lease. A rejected join must release it
/// immediately if this client has no other reason to keep the space alive.
#[derive(Clone, Default)]
pub struct JoinAttempts(Arc<Mutex<Membership>>);

#[derive(Default)]
struct Membership {
    queries: HashMap<i32, Option<Instant>>,
    handle: Option<SpaceHandle>,
}

impl JoinAttempts {
    pub(crate) fn start(&self, id: i32, spawn: impl FnOnce() -> SpaceHandle) -> Option<SpaceHandle> {
        let mut membership = self.0.lock();
        if membership.queries.contains_key(&id) {
            return None;
        }
        membership.queries.insert(id, None);
        Some(membership.handle.get_or_insert_with(spawn).clone())
    }

    pub(crate) fn contains(&self, id: i32) -> bool {
        self.0.lock().queries.contains_key(&id)
    }

    pub(crate) fn handle(&self) -> Option<SpaceHandle> {
        self.0.lock().handle.clone()
    }

    /// Queued commands may still reference the attempts after a leave.
    pub(crate) fn take_handle(self) -> Option<SpaceHandle> {
        self.0.lock().handle.take()
    }

    /// The front can cancel a pending join or one answered in the last five
    /// seconds. Only leave if it was the accepted join or the last pending one.
    pub(crate) fn should_leave_on_abort(&self, id: i32) -> bool {
        let mut membership = self.0.lock();
        match membership.queries.get(&id) {
            Some(Some(at)) => at.elapsed() < Duration::from_secs(5),
            Some(None) => {
                membership.queries.remove(&id);
                membership.queries.is_empty()
            }
            None => false,
        }
    }
}

pub enum SpaceCmd {
    CancelJoin(i32),
    Relayed {
        session: Arc<dyn Recipient>,
        id: String,
        command: Box<SpaceCmd>,
    },
    Members(tokio::sync::oneshot::Sender<(String, Vec<String>)>),
    CloseConnection(tokio::sync::oneshot::Sender<()>),
    RoomReady {
        revision: u64,
        success: bool,
    },
    Join {
        session: Arc<dyn Recipient>,
        user: SpaceUser,
        filter: FilterType,
        properties_to_sync: Vec<String>,
        attempts: JoinAttempts,
        query_id: i32,
    },
    Leave {
        session: Arc<dyn Recipient>,
        id: String,
        query_id: Option<i32>,
    },
    Watch {
        id: String,
    },
    Unwatch {
        id: String,
    },
    Update {
        id: String,
        patch: ClientPatch,
    },
    Details {
        id: String,
        update: DetailsUpdate,
    },
    Metadata {
        id: String,
        delta: Vec<(String, String)>,
    },
    StateQuery {
        session: Arc<dyn Recipient>,
        id: String,
        query_id: i32,
        cancelled: tokio::sync::oneshot::Receiver<()>,
        /// Keep the mailbox open until the recording task obtains its own reply sender.
        recording_guard: Option<SpaceHandle>,
        query: Option<pb::space_state_query::Query>,
    },
    /// `moderator`: the sender moderates this space (an admin, or a holder of its meeting room's tag), as the
    /// session found out before sending (ModerationRights.ts).
    Public {
        id: String,
        event: pb::SpaceEvent,
        moderator: bool,
    },
    Private {
        id: String,
        receiver: String,
        event: pb::PrivateSpaceEvent,
        moderator: bool,
    },
    MicrophonePublished {
        id: String,
        message: pb::MicrophoneTrackPublishedMessage,
    },
    Restart {
        id: String,
        peer: Option<String>,
        connection_id: Option<String>,
    },
    EgressStopAnswer {
        egress_id: String,
        success: bool,
    },
    EgressAnswer {
        session_id: String,
        result: Result<String, String>,
    },
    /// An egress webhook for one of this space's recordings, as received (checked here).
    Egress {
        session_id: String,
        auth: String,
        body: axum::body::Bytes,
        reply: tokio::sync::oneshot::Sender<axum::http::StatusCode>,
    },
}

struct AwaitingCredentials {
    task: tokio::task::JoinHandle<Result<crate::admin_types::LivekitCredentials, String>>,
    queued: VecDeque<SpaceCmd>,
}

impl AwaitingCredentials {
    fn spawn(admin: Arc<crate::admin_api::AdminApi>, play_uri: String, first_cmd: Option<SpaceCmd>) -> Self {
        let task = tokio::spawn(async move { admin.livekit_credentials(&play_uri).await });
        let queued = first_cmd.into_iter().collect();
        Self { task, queued }
    }

    fn queue(&mut self, cmd: SpaceCmd) {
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

    fn finish(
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

pub type SpaceHandle = tokio::sync::mpsc::Sender<SpaceCmd>;

#[derive(Clone)]
pub(crate) struct PendingRecording {
    pub recording: wa_core::space::Recording,
    pub livekit: Livekit,
    start_confirmed: bool,
    stop_on_start: bool,
}

impl PendingRecording {
    // A signed start can race the actor's final handoff. An RPC ID alone is not a start.
    fn stop_if_ready(&mut self, app: &AppState) {
        if self.start_confirmed && std::mem::take(&mut self.stop_on_start) {
            let id = self.recording.egress_id.clone().expect("confirmed start has an egress ID");
            let livekit = self.livekit.clone();
            app.spawn_recording_task(async move {
                stop_egress(Some(livekit), &id).await;
            });
        }
    }
}

pub(crate) fn retain_pending_recording(
    app: &AppState,
    key: &str,
    space: &wa_core::space::Space,
    livekit: Option<&Livekit>,
) {
    if let (Some(recording), Some(livekit)) = (space.recording_session().cloned(), livekit.cloned()) {
        app.recording_webhooks.insert(
            (key.to_owned(), recording.session_id.clone()),
            PendingRecording { recording, livekit, start_confirmed: false, stop_on_start: false },
        );
    }
}

/// A detached recording can still report its final files. Bound the lifetime
/// of its per-world credentials if the worker never reports completion.
pub(crate) fn detach_recording(
    app: &AppState,
    key: &str,
    recording: &wa_core::space::Recording,
    delay: std::time::Duration,
) -> tokio::task::JoinHandle<()> {
    let index = (key.to_owned(), recording.session_id.clone());
    if recording.needs_stop_on_start()
        && let Some(mut pending) = app.recording_webhooks.get_mut(&index)
    {
        pending.stop_on_start = true;
        pending.stop_if_ready(app);
    }
    let registry = Arc::downgrade(&app.recording_webhooks);
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        if let Some(pending) = registry.upgrade() {
            pending.remove(&index);
        }
    })
}

/// Only the matching recording may change a space. A delayed completion can still
/// notify Admin after the space has gone away.
pub(crate) enum EgressChange {
    Started(String),
    Ended { failed: bool },
    Ignored,
}

pub(crate) fn recording_webhook(
    app: &AppState,
    key: &str,
    session_id: &str,
    auth: &str,
    body: &[u8],
) -> Result<EgressChange, axum::http::StatusCode> {
    use axum::http::StatusCode;
    use dashmap::mapref::entry::Entry;

    let index = (key.to_owned(), session_id.to_owned());
    let Some(lk) = app.recording_webhooks.get(&index).map(|entry| entry.livekit.clone()) else {
        return Ok(EgressChange::Ignored);
    };
    let event = livekit::verify_webhook(&lk, auth, body).map_err(|error| {
        tracing::warn!(error, "egress webhook refused");
        if error == "invalid body" { StatusCode::BAD_REQUEST } else { StatusCode::UNAUTHORIZED }
    })?;
    let ended = match event["event"].as_str() {
        Some("egress_started") => false,
        Some("egress_ended") => true,
        _ => return Ok(EgressChange::Ignored),
    };
    let info = livekit::field(&event, "egressInfo", "egress_info");
    let id = livekit::field(info, "egressId", "egress_id")
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let room = livekit::field(info, "roomName", "room_name")
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(StatusCode::BAD_REQUEST)?;
    if room != livekit::room_name(key) {
        return Ok(EgressChange::Ignored);
    }

    // The webhook and the start RPC can arrive in either order. Bind the first ID
    // and consume the entry exactly once, even if the actor is shutting down.
    let Entry::Occupied(mut pending) = app.recording_webhooks.entry(index) else {
        return Ok(EgressChange::Ignored);
    };
    let expected = &mut pending.get_mut().recording.egress_id;
    if expected.as_deref().is_some_and(|known| known != id) {
        return Ok(EgressChange::Ignored);
    }
    if !ended {
        *expected = Some(id.to_owned());
        pending.get_mut().start_confirmed = true;
        pending.get_mut().stop_if_ready(app);
        return Ok(EgressChange::Started(id.to_owned()));
    }
    let recording = pending.remove().recording;
    if let Some(admin) = app.admin.clone().filter(|a| a.has("api/recordings/events")) {
        let event = recording_event(&recording, id, info);
        let observability = app.observability.clone();
        app.spawn_recording_task(async move {
            if let Err(message) = admin.recording_ended(event).await {
                tracing::error!(%message, "recording notification failed");
                observability.capture_back_error(crate::error::ErrorReport::new(
                    "RecordingDeliveryError",
                    message,
                    "back.recording.ended",
                ));
            }
        });
    }
    Ok(EgressChange::Ended { failed: capture_failed(info) })
}

pub fn get_or_spawn(app: &AppState, key: &str, local_name: &str) -> SpaceHandle {
    app.spaces.get_or_spawn_task(key, |ready| {
        let (tx, rx) = tokio::sync::mpsc::channel(MAILBOX);
        let lease = app.livekit_rooms.claim(livekit::room_name(key));
        ready.mark_ready();
        let actor = run(key.to_owned(), local_name.to_owned(), rx, tx.downgrade(), lease, app.clone());
        (tx, actor)
    })
}

fn state_patch(name: String, patch: String) -> Frame {
    wire::sub(pb::sub_message::Message::SpaceStatePatchMessage(pb::SpaceStatePatchMessage { space_name: name, patch }))
}

fn metadata_json(entries: impl Iterator<Item = (String, String)>) -> String {
    let fields: Vec<String> = entries.map(|(k, raw)| format!("{}:{}", serde_json::Value::String(k), raw)).collect();
    format!("{{{}}}", fields.join(","))
}

struct Out<'a> {
    name: &'a str,
    sessions: &'a HashMap<String, Arc<dyn Recipient>>,
    media: &'a mut Media,
}

/// What the media events of a space need: LiveKit, the name of the space's room there, an HTTP client.
struct Media {
    recording_shutdown: tokio::sync::watch::Sender<bool>,
    // Each in-flight egress RPC holds a receiver until the provider answers.
    egress_calls: tokio::sync::watch::Sender<()>,
    lease: Lease,
    opening: Option<Completion>,
    ready: bool,
    replies: tokio::sync::mpsc::WeakSender<SpaceCmd>,
    livekit: Option<Livekit>,
    room: String,
    http: reqwest::Client,
}

async fn request_egress_stop(livekit: &Livekit, egress_id: &str) -> Result<(), String> {
    let Err(error) = livekit.stop_egress(egress_id).await else { return Ok(()) };
    let message = error.to_ascii_uppercase();
    if ["EGRESS_COMPLETE", "EGRESS_FAILED", "EGRESS_ABORTED", "EGRESS_LIMIT_REACHED"]
        .iter()
        .any(|status| message.contains(status))
    {
        Ok(())
    } else {
        Err(error)
    }
}

impl Media {
    /// stopEgress, off the actor; a recording that already ended is not an error.
    fn stop_egress(&self, egress_id: &str) {
        let call = self.egress_calls.subscribe();
        let replies = self.replies.upgrade();
        let livekit = self.livekit.clone();
        let egress_id = egress_id.to_owned();
        crate::spawn_recording_task(self.recording_shutdown.subscribe(), async move {
            let success = stop_egress(livekit, &egress_id).await;
            drop(call);
            if let Some(tx) = replies {
                let _ = tx.send(SpaceCmd::EgressStopAnswer { egress_id, success }).await;
            }
        });
    }
}

async fn stop_egress(lk: Option<Livekit>, egress_id: &str) -> bool {
    let success = match lk {
        Some(lk) => matches!(
            tokio::time::timeout(std::time::Duration::from_secs(60), request_egress_stop(&lk, egress_id)).await,
            Ok(Ok(()))
        ),
        None => false,
    };
    if !success {
        tracing::warn!(%egress_id, "could not stop a recording");
    }
    success
}

type RecordingWaiter = (std::sync::Weak<dyn Recipient>, i32);

/// Each RPC resolves all queries that joined it, without keeping disconnected sessions alive.
#[derive(Default)]
struct RecordingQueries(HashMap<String, Vec<RecordingWaiter>>);

impl RecordingQueries {
    fn wait(&mut self, key: &str, session: &Arc<dyn Recipient>, query_id: i32) {
        let pending = self.0.entry(key.to_owned()).or_default();
        if pending.len() >= MAILBOX {
            session.push(wire::answer_error(query_id, "Too many pending recording queries"));
        } else {
            pending.push((Arc::downgrade(session), query_id));
        }
    }

    fn finish(&mut self, key: &str, error: Option<&str>) {
        for (session, id) in self.0.remove(key).unwrap_or_default() {
            if let Some(session) = session.upgrade() {
                session.push(match error {
                    Some(e) => wire::answer_error(
                        id,
                        format!("Error received from the back: Error while handling query : {e}}}"),
                    ),
                    None => wire::answer(id, pb::answer_message::Answer::SpaceStateAnswer(pb::SpaceStateAnswer {})),
                });
            }
        }
    }
}

struct SystemClock;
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

    fn private(&self, receiver: &str, sender: &SpaceUser, event: pb::private_space_event::Event) {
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

    fn change_room(&mut self, open: bool) {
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

    fn invite(&mut self, user: &SpaceUser) {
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

// Keep the webhook handoff tied to the space even if the actor is cancelled
// before its normal shutdown sequence can run.
struct SpaceLifetime<'a> {
    app: &'a AppState,
    key: &'a str,
    space: Option<Space>,
    credentials: Option<AwaitingCredentials>,
}

impl Drop for SpaceLifetime<'_> {
    fn drop(&mut self) {
        if let Some(pending) = &self.credentials {
            pending.task.abort();
        }
        if let Some(recording) = self.space.as_ref().and_then(Space::recording_session) {
            if tokio::runtime::Handle::try_current().is_ok() {
                detach_recording(self.app, self.key, recording, std::time::Duration::from_secs(3600));
            } else {
                self.app.recording_webhooks.remove(&(self.key.to_owned(), recording.session_id.clone()));
            }
        }
    }
}

async fn run(
    key: String,
    local_name: String,
    mut mailbox: tokio::sync::mpsc::Receiver<SpaceCmd>,
    replies: tokio::sync::mpsc::WeakSender<SpaceCmd>,
    lease: Lease,
    app: AppState,
) {
    let admin_livekit = app.admin.clone().filter(|a| a.has("api/livekit/credentials"));
    let mut media = Media {
        recording_shutdown: app.recording_shutdown.clone(),
        egress_calls: tokio::sync::watch::Sender::new(()),
        lease,
        opening: None,
        ready: false,
        replies,
        livekit: if admin_livekit.is_none() { Livekit::from_config(&app.config) } else { None },
        room: livekit::room_name(&key),
        http: app.http.clone(),
    };
    let raw = |k: &str| app.config.raw.get(k).filter(|v| !v.is_empty()).cloned();
    let mut media_config = MediaConfig {
        auto_recording: false,
        max_webrtc: raw("MAX_USERS_FOR_WEBRTC").and_then(|v| v.parse().ok()).unwrap_or(4),
        livekit: media.livekit.is_some(),
        switch_on_cpu: !matches!(raw("LIVEKIT_SWITCH_ON_CPU_LIMITATION").as_deref(), Some("false" | "0")),
    };
    let mut lifetime = SpaceLifetime { app: &app, key: &key, space: None, credentials: None };
    let mut initial_lookup_done = false;
    let mut world_records = false;
    let mut recorder: Option<AutoRecorder> = None;
    let mut backlog: VecDeque<SpaceCmd> = VecDeque::new();
    let mut sessions: HashMap<String, Arc<dyn Recipient>> = HashMap::new();
    let instance = format!("{:x}", rand_u64());
    // The back's SessionAnalytics: the space is looked at after every change.
    let world = key.strip_suffix(&format!(".{local_name}")).unwrap_or_default().to_owned();
    let mut metrics = METRICS.track_space(&world);
    let mut meetings: Option<wa_core::meetings::Meetings> = None;
    let mut producer = None;
    let mut starts = RecordingQueries::default();
    let mut deferred_stops = RecordingQueries::default();
    let mut stops = RecordingQueries::default();
    let mut shutdown = app.shutdown.subscribe();
    let mut close_reply = None;

    loop {
        use pb::answer_message::Answer;
        if let Some(space) = &lifetime.space {
            metrics.update(space.media_counts());
        }
        if let (Some(s), Some(m)) = (&lifetime.space, &mut meetings) {
            m.observe(s, crate::redis_store::now_ms());
            if let Some(recorder) = &mut recorder {
                recorder.session_changed(m.opened_session(crate::analytics::meeting_event_id).as_ref());
            }
            let rows = m.take_rows();
            if let Some(a) = &app.analytics {
                a.meeting_rows(&world, rows);
            }
        }
        let pending_room = media.opening.is_some() && !media.ready;
        let deadline = lifetime.space.as_ref().filter(|_| !pending_room).and_then(Space::next_deadline);
        let queued = backlog.pop_front();
        let credentials_pending = lifetime.credentials.is_some();
        let can_receive = lifetime.credentials.as_ref().is_none_or(|pending| pending.queued.len() < MAILBOX);
        let cmd = if let Some(cmd) = queued {
            cmd
        } else {
            tokio::select! {
                biased;
                Ok(()) = shutdown.changed(), if meetings.is_some() => {
                    if let Some(mut active) = recorder.take() {
                        active.session_changed(None);
                    }
                    if let Some(mut m) = meetings.take() {
                        m.close("back_shutdown", crate::redis_store::now_ms());
                        if let Some(a) = &app.analytics {
                            a.meeting_rows(&world, m.take_rows());
                        }
                    }
                    producer.take();
                    continue;
                }
                result = async {
                    (&mut lifetime.credentials.as_mut().expect("credential fetch is pending").task).await
                }, if credentials_pending => {
                    initial_lookup_done = true;
                    let awaiting = lifetime.credentials.take().expect("credential fetch completed");
                    if !matches!(result, Ok(Ok(_))) {
                        app.observability.capture_back_error(crate::error::ErrorReport::new(
                            "LiveKitSettingsError",
                            "Could not load LiveKit settings from Admin",
                            "back.livekit.credentials",
                        ));
                    }
                    let (queued, records) = awaiting.finish(result, &mut media_config, &mut media);
                    if let Some(active) = lifetime.space.as_mut() {
                        // Recovery can switch transport but never start recording an ongoing conversation.
                        if media_config.livekit {
                            active.configure_media(media_config, Box::new(SystemClock));
                            active.evaluate(&mut Out { name: &local_name, sessions: &sessions, media: &mut media });
                        }
                    } else {
                        backlog = queued;
                        world_records = records;
                    }
                    continue;
                }
                cmd = mailbox.recv(), if can_receive => match cmd {
                    Some(cmd) => cmd,
                    None => break,
                },
                () = sleep_until_ms(deadline) => {
                    if let Some(s) = &mut lifetime.space {
                        s.tick(&mut Out { name: &local_name, sessions: &sessions, media: &mut media });
                    }
                    continue;
                }
            }
        };
        if let SpaceCmd::Members(reply) = cmd {
            let _ = reply.send((key.clone(), sessions.keys().cloned().collect()));
            continue;
        }
        if lifetime.space.is_none()
            && let Some(pending) = lifetime.credentials.as_mut()
        {
            pending.queue(cmd);
            continue;
        }
        if lifetime.space.is_none()
            && !initial_lookup_done
            && let (Some(admin), SpaceCmd::Join { user, properties_to_sync, .. }) = (admin_livekit.as_ref(), &cmd)
            && Space::has_media_properties(properties_to_sync)
        {
            lifetime.credentials = Some(AwaitingCredentials::spawn(admin.clone(), user.play_uri.clone(), Some(cmd)));
            continue;
        }
        // A previous stream may still be draining when a room restarts and reuses a user ID.
        let cmd = match cmd {
            SpaceCmd::Relayed { session, id, command } => {
                if !sessions.get(&id).is_some_and(|current| Arc::ptr_eq(current, &session)) {
                    if let SpaceCmd::StateQuery { query_id, .. } = *command {
                        session.push(wire::answer_error(query_id, "Space participation expired"));
                    }
                    continue;
                }
                *command
            }
            other => other,
        };
        if let SpaceCmd::Egress { session_id, auth, body, reply } = cmd {
            use axum::http::StatusCode;
            let change = recording_webhook(&app, &key, &session_id, &auth, &body);
            let status = change.as_ref().err().copied().unwrap_or(StatusCode::NO_CONTENT);
            let _ = reply.send(status);
            if let (Ok(change), Some(space)) = (change, lifetime.space.as_mut()) {
                let out = &mut Out { name: &local_name, sessions: &sessions, media: &mut media };
                match change {
                    EgressChange::Started(id) => {
                        if let Some(stop) = space.webhook_started(&session_id, &id, out) {
                            // The webhook beat the start RPC. Queued stops now depend on StopEgress.
                            let waiting = deferred_stops.0.remove(&session_id).unwrap_or_default();
                            stops.0.entry(stop.clone()).or_default().extend(waiting);
                            media.stop_egress(&stop);
                        }
                        starts.finish(&session_id, None);
                    }
                    EgressChange::Ended { failed } => {
                        if let Some(recording) = space.webhook_ended(&session_id, failed, out)
                            && let Some(id) = recording.egress_id
                        {
                            stops.finish(&id, None);
                        }
                    }
                    EgressChange::Ignored => {}
                }
            }
            continue;
        }
        let first_join = lifetime.space.is_none();
        let space = match (&mut lifetime.space, &cmd) {
            (Some(s), _) => s,
            (None, SpaceCmd::Join { filter, properties_to_sync, .. }) => {
                let mut initialized =
                    Space::new(local_name.clone(), *filter, properties_to_sync.clone(), instance.clone());
                if world_records
                    && initialized.comm() == wa_core::space::Comm::WebRtc
                    && !*shutdown.borrow()
                    && let Some(livekit) = media.livekit.clone()
                    && let Some(bucket) =
                        app.manifest_bucket.get_or_init(|| crate::s3::Bucket::for_manifest(&app.config)).await.clone()
                {
                    recorder = Some(AutoRecorder::new(&app, world.clone(), media.room.clone(), livekit, bucket));
                }
                let registration = app.analytics.as_ref().map(|a| a.meeting_producer());
                if (registration.is_some() || recorder.is_some()) && !*shutdown.borrow() {
                    producer = registration;
                    meetings = Some(wa_core::meetings::Meetings::new(key.clone(), local_name.clone()));
                }
                initialized
                    .configure_media(media_config.with_auto_recording(recorder.is_some()), Box::new(SystemClock));
                lifetime.space.insert(initialized)
            }
            (None, SpaceCmd::Leave { session, query_id, .. }) => {
                if let Some(query_id) = query_id {
                    session.push(wire::answer(*query_id, Answer::LeaveSpaceAnswer(pb::LeaveSpaceAnswer {})));
                }
                continue;
            }
            (None, SpaceCmd::StateQuery { session, query_id, .. }) => {
                session.push(wire::answer_error(
                    *query_id,
                    "Error received from the back: Error while handling query : You are not part of this space}",
                ));
                continue;
            }
            (None, _) => continue,
        };
        let mut retry_for = None;
        match cmd {
            SpaceCmd::Join { session, query_id, .. } | SpaceCmd::StateQuery { session, query_id, .. }
                if close_reply.is_some() =>
            {
                session.push(wire::answer_error(query_id, "Space closed"));
            }
            SpaceCmd::Join { session, user, filter, query_id, attempts, .. } => {
                let id = user.space_user_id.clone();
                let joined = {
                    let mut membership = attempts.0.lock();
                    if !membership.queries.contains_key(&query_id) {
                        // A cancelled first join must not choose the next member's filter or media settings.
                        if first_join {
                            lifetime.space = None;
                            recorder = None;
                            meetings = None;
                            producer = None;
                        }
                        session.push(wire::answer_error(query_id, "Join space aborted"));
                        continue;
                    }
                    let result = space.join(
                        filter,
                        user,
                        &mut Out { name: &local_name, sessions: &sessions, media: &mut media },
                    );
                    if result.is_ok() {
                        membership.queries.insert(query_id, Some(Instant::now()));
                    } else {
                        membership.queries.remove(&query_id);
                        if membership.queries.is_empty() {
                            membership.handle = None;
                        }
                    }
                    result
                };
                match joined {
                    Ok(()) => {
                        sessions.insert(id.clone(), session.clone());
                        session.push(wire::answer(
                            query_id,
                            Answer::JoinSpaceAnswer(pb::JoinSpaceAnswer { space_user_id: id.clone() }),
                        ));
                        space.after_join(&id, &mut Out { name: &local_name, sessions: &sessions, media: &mut media });
                        retry_for = Some(id);
                    }
                    Err(e) => {
                        let message = match e {
                            JoinError::AlreadyMember => "User already added in space",
                            JoinError::FilterMismatch => "Error: Space filter type mismatch",
                        };
                        session.push(wire::answer_error(query_id, message));
                    }
                }
            }
            SpaceCmd::Leave { session, id, query_id } => {
                if sessions.get(&id).is_some_and(|current| !Arc::ptr_eq(current, &session)) {
                    if let Some(q) = query_id {
                        session.push(wire::answer_error(q, "Space participation expired"));
                    }
                    continue;
                }
                if let Some(recorder) = &mut recorder {
                    recorder.user_left(&id);
                }
                space.leave(&id, &mut Out { name: &local_name, sessions: &sessions, media: &mut media });
                sessions.remove(&id);
                if let Some(q) = query_id {
                    session.push(wire::answer(q, Answer::LeaveSpaceAnswer(pb::LeaveSpaceAnswer {})));
                }
            }
            SpaceCmd::CloseConnection(reply) => {
                // Reject new sends and drain already accepted queries before notifying clients.
                if close_reply.is_none() && !reply.is_closed() {
                    mailbox.close();
                    close_reply = Some(reply);
                }
            }
            SpaceCmd::Watch { id } => {
                let was_present = space.is_media_participant(&id);
                space.watch(&id, &mut Out { name: &local_name, sessions: &sessions, media: &mut media });
                if !was_present {
                    retry_for = Some(id);
                }
            }
            SpaceCmd::Unwatch { id } => {
                space.unwatch(&id, &mut Out { name: &local_name, sessions: &sessions, media: &mut media })
            }
            SpaceCmd::Update { id, patch } => {
                let can_retry = media.livekit.is_none() && admin_livekit.is_some();
                let joining_media = can_retry && !space.is_media_participant(&id);
                let newly_limited = can_retry
                    && patch.iter().any(|entry| entry == (ClientField::CpuLimited, true))
                    && space.member(&id).is_some_and(|user| !user.cpu_limited);
                space.update_from_client(
                    &id,
                    &patch,
                    &mut Out { name: &local_name, sessions: &sessions, media: &mut media },
                );
                if newly_limited || joining_media {
                    retry_for = Some(id);
                }
            }
            SpaceCmd::Details { id, update } => space.update_from_details(
                &id,
                &update,
                &mut Out { name: &local_name, sessions: &sessions, media: &mut media },
            ),
            SpaceCmd::Metadata { id, delta } => space.update_metadata(
                &id,
                delta,
                &mut Out { name: &local_name, sessions: &sessions, media: &mut media },
            ),
            SpaceCmd::StateQuery { session, id, query_id, query, mut cancelled, recording_guard: _guard } => {
                use pb::space_state_query::Query as Q;
                // The query can be cancelled while waiting for the join's credentials.
                // Once it starts, recording and other state changes must finish.
                if cancelled.try_recv().is_ok() {
                    session.push(wire::answer_error(query_id, "Client abort message received"));
                    continue;
                }
                let out = &mut Out { name: &local_name, sessions: &sessions, media: &mut media };
                let ok = |session: &dyn Recipient| {
                    session.push(wire::answer(query_id, Answer::SpaceStateAnswer(pb::SpaceStateAnswer {})))
                };
                let refuse = |session: &dyn Recipient, e: &str| {
                    session.push(wire::answer_error(
                        query_id,
                        format!("Error received from the back: Error while handling query : {e}}}"),
                    ))
                };
                match &query {
                    // The caller checked canRecord. The answer waits for LiveKit to take the egress.
                    Some(Q::StartRecording(_)) => {
                        match space.start_recording(&id, uuid::Uuid::new_v4().to_string(), out) {
                            Err(e) => refuse(session.as_ref(), &e),
                            Ok(None) => {
                                if let Some(r) =
                                    space.recording_session().filter(|r| starts.0.contains_key(&r.session_id))
                                {
                                    starts.wait(&r.session_id, &session, query_id);
                                } else {
                                    ok(session.as_ref());
                                }
                            }
                            Ok(Some(plan)) => {
                                starts.wait(&plan.session_id, &session, query_id);
                                retain_pending_recording(&app, &key, space, out.media.livekit.as_ref());
                                if !out.media.ready && out.media.opening.is_none() {
                                    out.change_room(true);
                                }
                                let opening = out.media.opening.clone();
                                let call = out.media.egress_calls.subscribe();
                                let (lk, me) = (media.livekit.clone(), media.replies.upgrade());
                                let (http, room, key) = (media.http.clone(), media.room.clone(), key.clone());
                                let webhooks = app.recording_webhooks.clone();
                                let s3 = livekit::s3_upload(&app.config);
                                let webhook = app.config.recording_webhook_url.clone();
                                app.spawn_recording_task(async move {
                                    let result = match (lk, webhook, opening) {
                                        (Some(lk), Some(mut hook), Some(opening)) => {
                                            hook.query_pairs_mut()
                                                .append_pair("space", &key)
                                                .append_pair("recordingSessionId", &plan.session_id);
                                            let stamp = crate::clock::iso_now()[..19].to_owned();
                                            let body = livekit::composite_egress(
                                                &room,
                                                &plan.recorder_uuid,
                                                &stamp,
                                                &plan.session_id,
                                                hook.as_str(),
                                                &lk.key,
                                                s3,
                                            );
                                            // As startRecording awaits createRoomPromise: the egress needs the room.
                                            match opening.await {
                                                Ok(()) => lk.start_composite_egress(&http, body).await,
                                                Err(e) => Err(e),
                                            }
                                        }
                                        _ => Err("PLAY_URL and LiveKit are needed to record".to_owned()),
                                    };
                                    drop(call);
                                    let index = (key, plan.session_id.clone());
                                    if let Ok(id) = &result {
                                        if let Some(mut pending) = webhooks.get_mut(&index) {
                                            pending.recording.egress_id.get_or_insert_with(|| id.clone());
                                        }
                                    } else {
                                        webhooks.remove_if(&index, |_, pending| pending.recording.egress_id.is_none());
                                    }
                                    if let Some(me) = me {
                                        let _ = me
                                            .send(SpaceCmd::EgressAnswer { session_id: plan.session_id, result })
                                            .await;
                                    }
                                });
                            }
                        }
                        continue;
                    }
                    Some(Q::StopRecording(_)) => {
                        match space.stop_recording(&id, out) {
                            Err(e) => refuse(session.as_ref(), &e),
                            Ok(Some(egress)) => {
                                stops.wait(&egress, &session, query_id);
                                media.stop_egress(&egress);
                            }
                            Ok(None) => {
                                let active = space.recording_session();
                                if let Some(id) =
                                    active.and_then(|r| r.egress_id.as_deref()).filter(|id| stops.0.contains_key(*id))
                                {
                                    stops.wait(id, &session, query_id);
                                } else if let Some(r) = active.filter(|r| starts.0.contains_key(&r.session_id)) {
                                    deferred_stops.wait(&r.session_id, &session, query_id);
                                } else {
                                    ok(session.as_ref());
                                }
                            }
                        }
                        continue;
                    }
                    _ => {}
                }
                let result = wire::state_query(query).map_err(str::to_owned).and_then(|q| {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis() as i64);
                    space.state_query(
                        &id,
                        q,
                        now,
                        &mut || uuid::Uuid::new_v4().to_string(),
                        &mut Out { name: &local_name, sessions: &sessions, media: &mut media },
                    )
                });
                // The patch was queued first, on the same queue: the sender's copy is up to date with the answer.
                session.push(match result {
                    Ok(()) => wire::answer(query_id, Answer::SpaceStateAnswer(pb::SpaceStateAnswer {})),
                    // What the front gets from the pusher when the back refuses.
                    Err(e) => wire::answer_error(
                        query_id,
                        format!("Error received from the back: Error while handling query : {e}}}"),
                    ),
                });
            }
            SpaceCmd::RoomReady { revision, success } => {
                if media.lease.current(revision) {
                    media.ready = success;
                    let mut out = Out { name: &local_name, sessions: &sessions, media: &mut media };
                    space.livekit_room_result(success, &mut out);
                    if success {
                        for user in space.livekit_invitees() {
                            out.invite(user);
                        }
                    } else {
                        media.opening = None;
                    }
                }
            }
            SpaceCmd::EgressAnswer { session_id, result } => {
                let out = &mut Out { name: &local_name, sessions: &sessions, media: &mut media };
                let failed = result.is_err();
                if failed && starts.0.contains_key(&session_id) {
                    tracing::error!("could not start a recording");
                }
                space.egress_started(&session_id, result.map_err(drop), out);
                let error = failed.then_some("Failed to start recording");
                starts.finish(&session_id, error);
                deferred_stops.finish(&session_id, error);
            }
            SpaceCmd::EgressStopAnswer { egress_id, success } => {
                if !success {
                    space.egress_stop_failed(
                        &egress_id,
                        &mut Out { name: &local_name, sessions: &sessions, media: &mut media },
                    );
                }
                stops.finish(&egress_id, (!success).then_some("Failed to stop recording"));
            }
            SpaceCmd::CancelJoin(_) | SpaceCmd::Relayed { .. } | SpaceCmd::Egress { .. } | SpaceCmd::Members(_) => {
                unreachable!("handled before space initialization")
            }
            SpaceCmd::Public { id, mut event, moderator } => {
                use pb::space_event::Event as E;
                let Some(sender) = space.member(&id) else { continue };
                match &mut event.event {
                    Some(E::SpaceMessage(m)) => {
                        m.name = Some(sender.name.clone());
                        m.character_textures = wire::textures_to(&sender.textures);
                    }
                    Some(E::SpaceIsTyping(m)) => {
                        m.name = Some(sender.name.clone());
                        m.character_textures = wire::textures_to(&sender.textures);
                    }
                    Some(E::MuteAudioForEverybody(_) | E::MuteVideoForEverybody(_)) => {
                        if !moderator {
                            continue;
                        }
                    }
                    // As in SpaceToFrontDispatcher, viewers filter transient drafts and effects by sender.
                    // Finished annotations go through state_query with server-side permissions.
                    Some(E::SpaceMessageReaction(_) | E::ScreenAnnotation(_) | E::PresenterEffect(_)) => {}
                    None => continue,
                }
                let frame = wire::sub(pb::sub_message::Message::PublicEvent(pb::PublicEvent {
                    space_name: local_name.clone(),
                    space_event: Some(event),
                    sender_user_id: id.clone(),
                }));
                for m in space.member_ids().filter(|m| *m != id) {
                    if let Some(s) = sessions.get(m) {
                        s.push(frame.clone());
                    }
                }
            }
            SpaceCmd::Private { id, receiver, mut event, moderator } => {
                use pb::private_space_event::Event as P;
                let Some(sender) = space.member(&id) else { continue };
                // force is always overwritten: a client cannot force a mute by sending force: true itself.
                match &mut event.event {
                    Some(P::ProximityFileTransferOffer(offer)) => {
                        offer.name = Some(sender.name.clone());
                        offer.character_textures = wire::textures_to(&sender.textures);
                    }
                    Some(P::MuteAudio(m)) => m.force = moderator,
                    Some(P::MuteVideo(m)) => m.force = moderator,
                    Some(P::KickOffUser(_)) if !moderator => continue,
                    None => continue,
                    _ => {}
                }
                if !space.is_member(&receiver) {
                    continue;
                }
                let Some(event) = event.event else { continue };
                Out { name: &local_name, sessions: &sessions, media: &mut media }.private(&receiver, sender, event);
            }
            SpaceCmd::MicrophonePublished { id, message } => {
                if let (Some(recorder), Some(user)) = (&mut recorder, space.member(&id)) {
                    recorder.microphone_published(user, message);
                }
            }
            SpaceCmd::Restart { id, peer, connection_id } => space.restart_connection(
                &id,
                peer.as_deref(),
                connection_id.as_deref(),
                &mut Out { name: &local_name, sessions: &sessions, media: &mut media },
            ),
        }
        // Joining the media session or a new CPU limitation can require LiveKit after an Admin outage.
        // WebRTC stays active while one lookup serves the whole space.
        if let Some(id) = retry_for
            && media.livekit.is_none()
            && lifetime.credentials.is_none()
            && let Some(admin) = &admin_livekit
            && space.needs_livekit()
            && space.is_media_participant(&id)
            && let Some(user) = space.member(&id)
        {
            lifetime.credentials = Some(AwaitingCredentials::spawn(admin.clone(), user.play_uri.clone(), None));
        }
    }
    if let Some(awaiting) = lifetime.credentials.take() {
        awaiting.task.abort();
        let _ = awaiting.task.await;
    }
    if close_reply.is_some() {
        let frame = wire::sub(pb::sub_message::Message::SpaceDestroyedMessage(pb::SpaceDestroyedMessage {
            space_name: local_name.clone(),
        }));
        let members = std::mem::take(&mut sessions);
        if let Some(space) = &mut lifetime.space {
            let mut out = Out { name: &local_name, sessions: &sessions, media: &mut media };
            for id in members.keys() {
                space.leave(id, &mut out);
            }
        }
        for pending in [&mut starts, &mut deferred_stops, &mut stops] {
            for key in pending.0.keys().cloned().collect::<Vec<_>>() {
                pending.finish(&key, Some("Space closed"));
            }
        }
        for session in members.values() {
            session.push(frame.clone());
        }
    }
    if let Some(mut active) = recorder {
        active.session_changed(None);
    }
    if let (Some(s), Some(mut m), Some(a)) = (&lifetime.space, meetings, &app.analytics) {
        m.observe(s, crate::redis_store::now_ms());
        m.close("closed", crate::redis_store::now_ms());
        a.meeting_rows(&world, m.take_rows());
    }
    drop(lifetime);
    if let Some(reply) = close_reply {
        let _ = reply.send(());
    }
}

fn egress_status(info: &serde_json::Value) -> Option<&str> {
    let status = &info["status"];
    status.as_str().or_else(|| {
        let code = i32::try_from(status.as_i64()?).ok()?;
        Some(livekit_protocol::EgressStatus::try_from(code).ok()?.as_str_name())
    })
}

fn capture_failed(info: &serde_json::Value) -> bool {
    matches!(egress_status(info), Some("EGRESS_FAILED" | "EGRESS_ABORTED"))
}

/// RecordingEventPayload: the end of an egress, its files and times as LiveKit reports them (nanoseconds).
pub(crate) fn recording_event(
    r: &wa_core::space::Recording,
    egress_id: &str,
    info: &serde_json::Value,
) -> serde_json::Value {
    let ns = |v: &serde_json::Value| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
    let iso = |v: &serde_json::Value| -> serde_json::Value {
        let ms = ns(v) / 1_000_000;
        if ms <= 0 { serde_json::Value::Null } else { crate::clock::iso_at(ms as u64).into() }
    };
    // Older LiveKit workers use the single file result instead of fileResults.
    let results = match livekit::field(info, "fileResults", "file_results").as_array() {
        Some(files) if !files.is_empty() => files.as_slice(),
        _ if info["file"].is_object() => std::slice::from_ref(&info["file"]),
        _ => &[],
    };
    let files: Vec<serde_json::Value> = results
        .iter()
        .map(|file| {
            serde_json::json!({
                "filename": file["filename"].as_str().unwrap_or_default(),
                "sizeBytes": ns(&file["size"]),
                "durationSeconds": (ns(&file["duration"]) as f64 / 1e9).round() as i64,
            })
        })
        .collect();
    let error = info["error"].as_str().filter(|e| !e.is_empty());
    serde_json::json!({
        "phase": "ended",
        "status": egress_status(info).unwrap_or_default(),
        "egressId": egress_id,
        "recordingSessionId": r.session_id,
        "playUri": r.play_uri,
        "recorder": {"uuid": r.recorder_uuid, "spaceUserId": r.recorder},
        "startedAt": iso(livekit::field(info, "startedAt", "started_at")),
        "endedAt": iso(livekit::field(info, "endedAt", "ended_at")),
        "error": error,
        "files": files,
    })
}

/// Never, without a deadline.
async fn sleep_until_ms(deadline: Option<u64>) {
    let Some(at) = deadline else { return std::future::pending().await };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    tokio::time::sleep(std::time::Duration::from_millis(at.saturating_sub(now))).await;
}

/// Unique enough to tell two instances of the same space apart in connection ids.
fn rand_u64() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_captures_accept_both_livekit_status_encodings() {
        use livekit_protocol::EgressStatus;
        for status in [EgressStatus::EgressFailed, EgressStatus::EgressAborted] {
            assert!(capture_failed(&serde_json::json!({"status":status.as_str_name()})));
            assert!(capture_failed(&serde_json::json!({"status":status as i32})));
        }
        assert!(!capture_failed(&serde_json::json!({"status":"EGRESS_COMPLETE"})));
        assert!(!capture_failed(&serde_json::json!({})));
    }

    #[tokio::test]
    async fn a_queued_recording_start_receives_the_rpc_result_after_the_last_member_leaves() {
        check_recording_on_leave(RecordingQueue::Start).await;
    }

    #[tokio::test]
    async fn a_stop_queued_during_start_receives_the_same_result_after_the_last_member_leaves() {
        check_recording_on_leave(RecordingQueue::StartThenStop).await;
    }

    #[tokio::test]
    async fn closing_a_space_rejects_a_queued_start_before_calling_livekit() {
        check_recording_on_leave(RecordingQueue::CloseThenStart).await;
    }

    enum RecordingQueue {
        Start,
        StartThenStop,
        CloseThenStart,
    }

    async fn check_recording_on_leave(queue: RecordingQueue) {
        use crate::config::{Config, Env};
        use crate::jwt::{Claims, create};
        use pb::{answer_message::Answer, query_message::Query, space_state_query::Query as State};
        use wa_bot::{Bot, Inbox, Incoming, Options, Top};

        let vars = [
            ("SECRET_KEY", "test"),
            ("PLAY_URL", "http://play.test"),
            ("LIVEKIT_HOST", "http://127.0.0.1:0"),
            ("LIVEKIT_API_KEY", "test"),
            ("LIVEKIT_API_SECRET", "fixture"),
            ("LIVEKIT_RECORDING_S3_ENDPOINT", "http://store.test"),
            ("LIVEKIT_RECORDING_S3_REGION", "us-east-1"),
            ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "key"),
            ("LIVEKIT_RECORDING_S3_SECRET_KEY", "fixture"),
            ("LIVEKIT_RECORDING_S3_BUCKET", "recordings"),
        ];
        let env = Env::new(vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect());
        let app = AppState::new(Config::load(env).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let router = crate::router(app.clone());
        let web = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let token = create(
            "test",
            Claims { identifier: "alice".into(), access_token: Some("fixture".into()), ..Default::default() },
        );
        let (mut bot, stream) = Bot::connect(Options {
            server,
            room_url: "http://play.test/record".into(),
            name: "Alice".into(),
            x: 100,
            y: 100,
            viewport: (0, 0, 1000, 1000),
            availability: 1,
            token: Some(token),
            tab_id: None,
            connection_id: None,
        })
        .await
        .unwrap();
        let mut inbox = Inbox::spawn(stream);
        let answer = |id| {
            move |m: &Incoming| match m {
                Incoming::Top(Top::AnswerMessage(a)) if a.id == id => a.answer.clone(),
                _ => None,
            }
        };
        let wait = Duration::from_secs(5);

        // Hold the actor until the socket has queued every command and released its membership.
        let key = "http://play.test.hall";
        let (tx, rx) = tokio::sync::mpsc::channel(MAILBOX);
        let handle = app.spaces.get_or_spawn(key, || tx);
        let join = bot.join_space("hall", &["cameraState", "microphoneState"]).await.unwrap();
        let state = |q| {
            Query::SpaceStateQuery(pb::SpaceStateQueryFrontToPusher {
                space_name: "hall".into(),
                query: Some(pb::SpaceStateQuery { query: Some(q) }),
            })
        };
        let closing = matches!(queue, RecordingQueue::CloseThenStart);
        let (close, closed) = tokio::sync::oneshot::channel();
        if closing {
            // A reply on an unrelated space fences the join on the same socket.
            let fence =
                bot.query(Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "other".into() })).await.unwrap();
            inbox.expect(wait, answer(fence)).await.unwrap();
            handle.send(SpaceCmd::CloseConnection(close)).await.unwrap();
        }
        let start = bot.query(state(State::StartRecording(Default::default()))).await.unwrap();
        let mut pending = vec![start];
        if matches!(queue, RecordingQueue::StartThenStop) {
            pending.push(bot.query(state(State::StopRecording(Default::default()))).await.unwrap());
        }
        let leave = |name: &str| Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: name.into() });
        let left = bot.query(leave("hall")).await.unwrap();
        let barrier = bot.query(leave("other")).await.unwrap();
        assert!(matches!(inbox.expect(wait, answer(barrier)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
        assert_eq!(rx.len(), pending.len() + 2 + usize::from(closing));
        let replies = handle.downgrade();
        drop(handle);
        let lease = app.livekit_rooms.claim(livekit::room_name(key));
        tokio::time::timeout(wait, run(key.into(), "hall".into(), rx, replies, lease, app)).await.unwrap();
        assert!(matches!(inbox.expect(wait, answer(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
        assert!(matches!(inbox.expect(wait, answer(left)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
        let expected = if closing {
            closed.await.unwrap();
            "Space closed"
        } else {
            "Failed to start recording"
        };
        for id in pending {
            let result = inbox.expect(wait, answer(id)).await.unwrap();
            assert!(matches!(result, Answer::Error(ref e) if e.message.contains(expected)), "{result:?}");
        }
        bot.close().await;
        web.abort();
        let _ = web.await;
    }

    #[test]
    fn the_initial_state_matches_empty_space_state() {
        let v = serde_json::to_value(wa_core::space_state::empty()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "annotations": {},
                "raisedHands": [],
                "floorHolders": [],
                "recording": {"recording": false, "recorder": null, "status": "idle"},
                "polls": {},
                "questions": {},
            })
        );
        assert_eq!(metadata_json([("a".to_owned(), "1".to_owned())].into_iter()), r#"{"a":1}"#);
        assert_eq!(metadata_json(std::iter::empty()), "{}");
    }

    #[tokio::test]
    async fn world_recording_requires_an_explicit_admin_opt_in() {
        for (setting, expected) in [(None, false), (Some(false), false), (Some(true), true)] {
            let credentials = crate::admin_types::LivekitCredentials {
                auto_recording: setting,
                livekit_host: "https://media.example.test".into(),
                livekit_api_key: "key".into(),
                livekit_api_secret: "secret".into(),
                max_users_for_webrtc: std::num::NonZeroU64::new(9),
            };
            let mut media = Media {
                recording_shutdown: tokio::sync::watch::Sender::new(false),
                egress_calls: tokio::sync::watch::Sender::new(()),
                replies: tokio::sync::mpsc::channel(1).0.downgrade(),
                livekit: None,
                room: "hall".into(),
                lease: crate::livekit_room::Rooms::default().claim("hall".into()),
                opening: None,
                ready: false,
                http: reqwest::Client::new(),
            };
            let mut config = MediaConfig::default();
            let mut pending =
                AwaitingCredentials { task: tokio::spawn(async move { Ok(credentials) }), queued: VecDeque::new() };
            let result = (&mut pending.task).await;
            let (_, world_records) = pending.finish(result, &mut config, &mut media);
            assert_eq!(world_records, expected);
            assert_eq!(config.max_webrtc, 9);
            assert!(config.livekit);
            // An existing LiveKit fallback must never opt the world into recording when the admin fails.
            let mut failed =
                AwaitingCredentials { task: tokio::spawn(async { Err("offline".into()) }), queued: VecDeque::new() };
            let result = (&mut failed.task).await;
            let (_, world_records) = failed.finish(result, &mut config, &mut media);
            assert!(!world_records);
        }
    }

    struct SilentSink;
    impl SpaceSink for SilentSink {
        fn emit(&mut self, _: &[&str], _: SpaceEvent<'_>) {}
    }

    fn starting_recording() -> Space {
        struct FixedClock;
        impl wa_core::room::Clock for FixedClock {
            fn now_ms(&self) -> u64 {
                1_760_000_000_000
            }
        }

        let mut space = Space::new("space".into(), FilterType::AllUsers, vec!["cameraState".into()], "instance".into());
        space.configure_media(MediaConfig { livekit: true, ..Default::default() }, Box::new(FixedClock));
        let mut sink = SilentSink;
        space
            .join(
                FilterType::AllUsers,
                SpaceUser {
                    space_user_id: "space-user".into(),
                    uuid: "recorder-uuid".into(),
                    camera_state: true,
                    ..SpaceUser::default()
                },
                &mut sink,
            )
            .unwrap();
        space.after_join("space-user", &mut sink);
        space.start_recording("space-user", "session-1".into(), &mut sink).unwrap();
        space
    }

    #[tokio::test]
    async fn dropping_a_space_hands_off_a_pending_stop() {
        use crate::config::{Config, Env};

        let env = Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect());
        let app = AppState::new(Config::load(env).unwrap());
        let livekit = Livekit { host: "http://127.0.0.1:0".into(), key: "key".into(), secret: "fixture".into() };
        let mut space = starting_recording();
        retain_pending_recording(&app, "space", &space, Some(&livekit));
        assert!(space.stop_recording("space-user", &mut SilentSink).unwrap().is_none());
        drop(SpaceLifetime { app: &app, key: "space", space: Some(space), credentials: None });
        assert!(app.recording_webhooks.get(&("space".into(), "session-1".into())).unwrap().stop_on_start);
    }

    #[tokio::test]
    async fn failed_egress_stop_returns_to_the_actor_for_retry() {
        use wa_core::space_state::RecordingStatus;

        let mut space = starting_recording();
        let mut sink = SilentSink;
        space.egress_started("session-1", Ok("EG_1".into()), &mut sink);
        space.webhook_started("session-1", "EG_1", &mut sink);
        let egress_id = space.stop_recording("space-user", &mut sink).unwrap().unwrap();

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let livekit_url = format!("http://{}", listener.local_addr().unwrap());
        let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let app = axum::Router::new().fallback(move || {
            let message = if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                "stop failed"
            } else {
                "cannot stop egress in status egress_complete"
            };
            async move {
                (
                    axum::http::StatusCode::BAD_REQUEST,
                    axum::Json(serde_json::json!({"code":"invalid_argument","msg":message})),
                )
            }
        });
        let (shutdown, stopped) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
                .unwrap();
        });

        let livekit = Livekit { host: livekit_url, key: "devkey".into(), secret: "test-secret".into() };
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let media = Media {
            recording_shutdown: tokio::sync::watch::Sender::new(false),
            egress_calls: tokio::sync::watch::Sender::new(()),
            livekit: Some(livekit),
            room: "hall".into(),
            lease: crate::livekit_room::Rooms::default().claim("hall".into()),
            opening: None,
            ready: false,
            http: reqwest::Client::new(),
            replies: tx.downgrade(),
        };
        media.stop_egress(&egress_id);
        let Some(SpaceCmd::EgressStopAnswer { egress_id, success: false }) =
            tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv()).await.unwrap()
        else {
            panic!("expected a failed stop")
        };
        space.egress_stop_failed(&egress_id, &mut sink);
        assert_eq!(space.state().recording.status, RecordingStatus::Recording);
        let retry = space.stop_recording("space-user", &mut sink).unwrap().unwrap();
        assert_eq!(retry, "EG_1");
        media.stop_egress(&retry);
        assert_eq!(media.recording_shutdown.receiver_count(), 1);
        let reply = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv()).await.unwrap();
        assert!(matches!(reply, Some(SpaceCmd::EgressStopAnswer { egress_id, success: true }) if egress_id == retry));
        tokio::time::timeout(std::time::Duration::from_secs(3), media.recording_shutdown.closed()).await.unwrap();
        assert_eq!(space.state().recording.status, RecordingStatus::Stopping);
        space.webhook_ended("session-1", false, &mut sink);
        assert_eq!(space.state().recording.status, RecordingStatus::Idle);

        let _ = shutdown.send(());
        server.await.unwrap();
    }

    #[tokio::test]
    async fn egress_before_join_replies_instead_of_dropping_oneshot() {
        let config =
            crate::config::Config::load(crate::config::Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into()))
                .unwrap();
        let state = AppState::new(config);
        let space = get_or_spawn(&state, "empty-space", "empty-space");
        let (reply, answer) = tokio::sync::oneshot::channel();
        space
            .send(SpaceCmd::Egress {
                session_id: "missing-session".into(),
                auth: String::new(),
                body: axum::body::Bytes::from_static(b"{}"),
                reply,
            })
            .await
            .unwrap();
        let status = tokio::time::timeout(std::time::Duration::from_millis(200), answer)
            .await
            .expect("egress reply should not time out")
            .expect("egress reply oneshot should not be dropped");
        assert!(status.is_client_error() || status.is_server_error() || status == axum::http::StatusCode::NO_CONTENT);
    }
}
