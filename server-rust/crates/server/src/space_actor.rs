//! The owner of one space (one task, bounded mailbox), like room_actor for rooms. It answers the join and
//! leave queries itself, so the answer and the messages it causes leave in the right order.

use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use wa_core::space::{ClientField, ClientPatch, DetailsUpdate, FilterType, JoinError, MediaConfig, Space, SpaceUser};
#[cfg(test)]
use wa_core::space::{SpaceEvent, SpaceSink};
use wa_proto::messages as pb;

use crate::AppState;
use crate::auto_recorder::AutoRecorder;
use crate::livekit::{self, Livekit};
use crate::livekit_room::Lease;
use crate::metrics::METRICS;
use crate::outbox::Frame;
use crate::session::Session;
use crate::wire;

mod media;
mod recording;
pub(crate) mod relay;

use media::{AwaitingCredentials, Media, Out, SystemClock, rand_u64, refuse_queries, sleep_until_ms};
#[cfg(test)]
use media::metadata_json;

use recording::RecordingQueries;
pub(crate) use recording::{EgressChange, PendingRecording, detach_recording, recording_webhook};
#[cfg(test)]
pub(crate) use recording::{recording_event, retain_pending_recording};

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

pub type SpaceHandle = tokio::sync::mpsc::Sender<SpaceCmd>;

pub fn get_or_spawn(app: &AppState, key: &str, local_name: &str) -> SpaceHandle {
    app.spaces.get_or_spawn_task(key, |ready| {
        let (tx, rx) = tokio::sync::mpsc::channel(MAILBOX);
        let lease = app.livekit_rooms.claim(livekit::room_name(key));
        ready.mark_ready();
        let actor = run(key.to_owned(), local_name.to_owned(), rx, tx.downgrade(), lease, app.clone());
        (tx, actor)
    })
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
        stops: RecordingQueries::default(),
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
                            backlog = queued;
                        } else {
                            refuse_queries(queued, "Failed to start recording");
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
                            deferred_stops.transfer(&session_id, &mut media.stops, &stop);
                            media.stop_egress(&stop);
                        }
                        starts.finish(&session_id, None);
                    }
                    EgressChange::Ended { failed } => {
                        if let Some(recording) = space.webhook_ended(&session_id, failed, out)
                            && let Some(id) = recording.egress_id
                        {
                            media.stops.finish(&id, None);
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
            SpaceCmd::StateQuery { session, id, query_id, query, mut cancelled, recording_guard } => {
                use pb::space_state_query::Query as Q;
                // The query can be cancelled while waiting for the join's credentials.
                // Once it starts, recording and other state changes must finish.
                if cancelled.try_recv().is_ok() {
                    session.push(wire::answer_error(query_id, "Client abort message received"));
                    continue;
                }
                // As in RecordingManager, a recording asks the Admin again when the space has no LiveKit yet.
                if let Some(admin) = admin_livekit.as_ref().filter(|_| media.livekit.is_none()) {
                    let waits = match &query {
                        Some(Q::StartRecording(_)) => space.comm() == wa_core::space::Comm::WebRtc,
                        Some(Q::StopRecording(_)) => {
                            lifetime.credentials.as_ref().is_some_and(AwaitingCredentials::holds_recording)
                        }
                        _ => false,
                    };
                    if waits && let Some(user) = space.member(&id) {
                        // Relayed: the answer can come after this participation ended.
                        let command = SpaceCmd::StateQuery {
                            session: session.clone(),
                            id: id.clone(),
                            query_id,
                            query,
                            cancelled,
                            recording_guard,
                        };
                        lifetime
                            .credentials
                            .get_or_insert_with(|| {
                                AwaitingCredentials::spawn(admin.clone(), user.play_uri.clone(), None)
                            })
                            .queued
                            .push_back(SpaceCmd::Relayed { session, id, command: Box::new(command) });
                        continue;
                    }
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
                        // RecordingManager shares the owner's in-flight stop without restarting the egress.
                        if let Some(active) = space.recording_session()
                            && active.recorder == id
                            && space.member(&id).is_some()
                            && let Some(egress) = active.egress_id.as_deref()
                            && out.media.stops.join(egress, &session, query_id)
                        {
                            continue;
                        }
                        match space.start_recording(&id, uuid::Uuid::new_v4().to_string(), out) {
                            Err(e) => refuse(session.as_ref(), &e),
                            Ok(None) => {
                                if let Some(r) = space.recording_session()
                                    && starts.join(&r.session_id, &session, query_id)
                                {
                                    continue;
                                }
                                ok(session.as_ref());
                            }
                            Ok(Some(plan)) => {
                                starts.wait(&plan.session_id, &session, query_id);
                                out.start_egress(&app, &key, space, plan);
                            }
                        }
                        continue;
                    }
                    Some(Q::StopRecording(_)) => {
                        match space.stop_recording(&id, out) {
                            Err(e) => refuse(session.as_ref(), &e),
                            Ok(Some(egress)) => {
                                media.stops.wait(&egress, &session, query_id);
                                media.stop_egress(&egress);
                            }
                            Ok(None) => {
                                let active = space.recording_session();
                                if let Some(egress) = active.and_then(|r| r.egress_id.as_deref())
                                    && media.stops.join(egress, &session, query_id)
                                {
                                    continue;
                                }
                                if let Some(r) = active.filter(|r| starts.pending(&r.session_id)) {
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
                if failed && starts.pending(&session_id) {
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
                media.stops.finish(&egress_id, (!success).then_some("Failed to stop recording"));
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
                    Some(
                        P::KickOffUser(_)
                        | P::WebRtcSignal(_)
                        | P::WebRtcScreenSharingSignal(_)
                        | P::BlockUserMessage(_)
                        | P::UnblockUserMessage(_)
                        | P::ProximityFileTransferSignal(_)
                        | P::ProximityFileTransferDecline(_),
                    ) => {}
                    // Only the server emits these, through SpaceSink. A member cannot send them to another one.
                    Some(
                        P::WebRtcStartMessage(_)
                        | P::WebRtcDisconnectMessage(_)
                        | P::CommunicationStrategyMessage(_)
                        | P::SwitchMessage(_)
                        | P::FinalizeSwitchMessage(_)
                        | P::LivekitInvitationMessage(_)
                        | P::LivekitDisconnectMessage(_)
                        | P::AddSpaceUserMessage(_)
                        | P::UpdateSpaceUserMessage(_)
                        | P::RemoveSpaceUserMessage(_)
                        | P::MeetingConnectionRestartMessage(_)
                        | P::RecordingUnexpectedlyStoppedMessage(_),
                    )
                    | None => continue,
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
        refuse_queries(awaiting.queued, "Space closed");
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
        for pending in [&mut starts, &mut deferred_stops, &mut media.stops] {
            pending.close();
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

#[cfg(test)]
mod tests;
