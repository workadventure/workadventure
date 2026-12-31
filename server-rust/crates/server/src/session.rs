//! A logical client connection (what PusherWebSocket was), which can outlive its WebSocket transport for
//! CLIENT_DISCONNECTION_RETENTION_MS and be resumed by a new transport (`connectionId` + `lastReceivedNonce`).
//!
//! Tasks of a session:
//! - one **writer** per session: drains the outbox, groups SubMessages into batches, numbers frames
//!   (nonces), keeps them in the bounded resume store and writes them to the current transport;
//! - one **logic** task per session (`logic.rs`): handles client messages one at a time, in order;
//! - one **reader** per transport: decodes envelopes, drops replayed nonces, feeds the logic task.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use bytes::Bytes;
use futures_util::stream::SplitStream;
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep_until, timeout};
use wa_core::room::UserId;
use wa_core::user::Texture;
use wa_proto::messages as pb;

use crate::budget::Budget;
use crate::metrics::METRICS;
use crate::outbox::{BatchTiming, CloseReason, Frame, Limits, Outbox, Sub};
use crate::progress::WriteProgress;
use crate::resume::{ResumeLimits, ResumeStore};
use crate::wire;

/// Close code after which the front opens a fresh connection (WS_CLOSE_CODE_SESSION_DESTROYED).
pub const CLOSE_SESSION_DESTROYED: u16 = 4000;
const WS_PING_EVERY: Duration = Duration::from_secs(25);
/// The front reloads the scene when it gets no batched ping for 100 s.
const APP_PING_EVERY: Duration = Duration::from_secs(80);
/// How long a write may stay blocked while the peer takes no bytes.
pub(crate) const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const INBOX_CAPACITY: usize = 256;
const NOT_RETAINED: &str = "Cannot replace socket: previous connection not retained";

#[derive(Clone, Copy)]
struct WriterTiming {
    send_timeout: Duration,
    ws_ping_every: Duration,
    app_ping_every: Duration,
}

impl WriterTiming {
    fn for_idle_timer(idle_timer: Duration) -> Self {
        // Allow the peer time to answer before the reader expires. Zero disables expiry only.
        let ws_ping_every = if idle_timer.is_zero() {
            WS_PING_EVERY
        } else {
            (idle_timer / 2).clamp(Duration::from_nanos(1), WS_PING_EVERY)
        };
        Self { send_timeout: SEND_TIMEOUT, ws_ping_every, app_ping_every: APP_PING_EVERY }
    }
}

/// The writing half of a transport, with the progress of its connection.
pub struct WsSink {
    frames: Box<dyn futures_util::Sink<Message, Error = std::io::Error> + Send + Unpin>,
    progress: WriteProgress,
}

impl WsSink {
    fn new(
        frames: impl futures_util::Sink<Message, Error = std::io::Error> + Send + Unpin + 'static,
        progress: WriteProgress,
    ) -> Self {
        Self { frames: Box::new(frames), progress }
    }
}

pub type WsStream = SplitStream<WebSocket>;

/// Who the client is, fixed at upgrade.
#[derive(Debug, Clone, Default)]
pub struct SessionInfo {
    pub room_id: String,
    pub world: String,
    /// The raw Sec-WebSocket-Protocol value (the JWT): a resume must present the same one.
    pub token: String,
    /// Admin catalog identity from the verified JWT. Tokenless clients use the room UUID.
    pub catalog_identifier: Option<String>,
    pub user_uuid: String,
    pub is_logged: bool,
    pub ip_address: String,
    pub tags: Vec<String>,
    pub initial_textures: Vec<Texture>,
    pub companion: Option<Texture>,
    pub visit_card_url: Option<String>,
    pub can_edit: bool,
    pub chat_id: Option<String>,
    pub room_name: Option<String>,
    pub tab_id: String,
    pub connection_id: Option<String>,
    /// The last map edit in the WAM file the client loaded (lastCommandId).
    pub last_command_id: Option<String>,
    /// Third-party applications offered to this user (roomJoinedMessage.applications).
    pub applications: Vec<wa_proto::messages::ApplicationMessage>,
    /// From the admin (A3): the user's token for the admin's own services, and its rights.
    pub user_room_token: String,
    pub activated_invite_user: bool,
    pub can_record: bool,
    /// analyticsEventsEnabled from the admin (A3); false without one.
    pub analytics_enabled: bool,
}

enum Disconnect {
    Closed(Option<u16>),
    InvalidPayload,
}

enum WriterCmd {
    Displaced,
    MissingClientFrame { generation: u64 },
    Attach { sink: WsSink, last_received: u32, reply: oneshot::Sender<Option<u64>> },
    Detach { generation: u64, reason: Disconnect },
}

impl WriterCmd {
    fn reject_after_shutdown(self, send_timeout: Duration) {
        if let Self::Attach { sink, reply, .. } = self {
            spawn_close(sink, 1008, NOT_RETAINED, send_timeout);
            let _ = reply.send(None);
        }
    }
}

pub struct Session {
    pub info: SessionInfo,
    pub outbox: Outbox,
    user_id: OnceLock<UserId>,
    bbb_participant_id: OnceLock<uuid::Uuid>,
    /// When the room said the user joined (ms), for the connection's analytics session.
    joined_at: OnceLock<u64>,
    pub(crate) joined: tokio::sync::Notify,
    last_client_nonce: AtomicU32,
    generation: watch::Sender<u64>,
    writer: mpsc::Sender<WriterCmd>,
    inbox: mpsc::Sender<pb::ClientToServerMessage>,
    ended: watch::Sender<bool>,
    idle_timer: Duration,
    resume_limits: ResumeLimits,
    resume_budget: Arc<Budget>,
}

/// The memory budgets shared by all sessions.
#[derive(Clone)]
pub struct Budgets {
    pub outboxes: Arc<Budget>,
    pub resume: Arc<Budget>,
}

pub struct SessionParts {
    pub session: Arc<Session>,
    pub inbox: mpsc::Receiver<pb::ClientToServerMessage>,
    pub ended: watch::Receiver<bool>,
}

impl Session {
    /// Creates a session on its first transport and starts its writer and reader. The caller starts the
    /// logic task with the returned parts.
    pub fn start(
        info: SessionInfo,
        socket: WebSocket,
        progress: WriteProgress,
        idle_timer: Duration,
        resume_limits: ResumeLimits,
        timing: BatchTiming,
        budgets: &Budgets,
    ) -> SessionParts {
        let (sink, stream) = socket.split();
        let sink = WsSink::new(sink.sink_map_err(std::io::Error::other), progress.clone());
        let (writer_tx, writer_rx) = mpsc::channel(4);
        let (inbox_tx, inbox_rx) = mpsc::channel(INBOX_CAPACITY);
        let (ended_tx, ended_rx) = watch::channel(false);
        let session = Arc::new(Session {
            info,
            outbox: Outbox::new(Limits::default(), budgets.outboxes.clone(), timing),
            user_id: OnceLock::new(),
            bbb_participant_id: OnceLock::new(),
            joined_at: OnceLock::new(),
            joined: Default::default(),
            last_client_nonce: AtomicU32::new(0),
            generation: watch::Sender::new(0),
            writer: writer_tx,
            inbox: inbox_tx,
            ended: ended_tx,
            idle_timer,
            resume_limits,
            resume_budget: budgets.resume.clone(),
        });
        tokio::spawn(writer(session.clone(), sink, writer_rx, WriterTiming::for_idle_timer(idle_timer)));
        tokio::spawn(reader(session.clone(), stream, progress, 0));
        SessionParts { session, inbox: inbox_rx, ended: ended_rx }
    }

    pub fn user_id(&self) -> Option<UserId> {
        self.user_id.get().copied()
    }

    /// One BBB meeting can span rooms with overlapping local user IDs.
    /// Keep the same opaque participant ID when the socket resumes.
    pub(crate) fn bbb_participant_id(&self) -> &uuid::Uuid {
        self.bbb_participant_id.get_or_init(uuid::Uuid::new_v4)
    }

    /// Publish the room snapshot before the logic task can answer the next client frame.
    pub(crate) fn complete_join(&self, id: UserId, snapshot: Frame) -> bool {
        if self.outbox.push(snapshot).is_err() {
            return false;
        }
        let _ = self.user_id.set(id);
        let _ = self.joined_at.set(crate::redis_store::now_ms());
        self.joined.notify_one();
        true
    }

    pub fn joined_at(&self) -> Option<u64> {
        self.joined_at.get().copied()
    }

    /// `${roomId}_${userId}`: the front computes the same string.
    pub fn space_user_id(&self) -> Option<String> {
        self.user_id().map(|id| format!("{}_{}", self.info.room_id, id))
    }

    /// Never blocks. A refused push means the session is closing: there is nobody left to tell.
    pub fn push(&self, frame: Frame) {
        let _ = self.outbox.push(frame);
    }

    pub fn push_move(&self, mover: i32, sub: Sub) {
        let _ = self.outbox.push_move(mover, sub);
    }

    /// Ends the session from the server side: the client is told to start over.
    pub fn end(&self) {
        self.outbox.close(CloseReason::Ended);
    }

    /// A fresh tab claimed this connection ID. Keep the live transport, but it cannot resume.
    pub(crate) async fn displace(&self) {
        let _ = self.writer.send(WriterCmd::Displaced).await;
    }

    pub(crate) fn end_replaced(&self) {
        self.outbox.close(CloseReason::Replaced);
    }

    /// Ends the session once the frames already queued are sent.
    pub fn end_after_queued(&self) {
        self.outbox.close_after_queued(CloseReason::Ended);
    }

    pub fn is_ended(&self) -> bool {
        *self.ended.borrow()
    }

    /// Ended, or ending (isDisconnecting): no new transport may take it over.
    pub fn is_disconnecting(&self) -> bool {
        self.outbox.is_closed() || self.is_ended()
    }

    /// A new transport for this session (`lastReceivedNonce`). False when it cannot be resumed: the
    /// transport is then closed with 1008 and the front opens a fresh connection.
    pub async fn resume(self: &Arc<Self>, socket: WebSocket, progress: WriteProgress, last_received: u32) -> bool {
        let (sink, stream) = socket.split();
        let sink = WsSink::new(sink.sink_map_err(std::io::Error::other), progress.clone());
        let (reply, answer) = oneshot::channel();
        if let Err(err) = self.writer.send(WriterCmd::Attach { sink, last_received, reply }).await {
            err.0.reject_after_shutdown(SEND_TIMEOUT);
            return false;
        }
        let Ok(Some(generation)) = answer.await else { return false };
        tokio::spawn(reader(self.clone(), stream, progress, generation));
        true
    }

    /// The writer has something to do that must not wait for a slow transport.
    fn needs_writer(&self) -> bool {
        self.outbox.is_closed() || self.writer.capacity() < self.writer.max_capacity()
    }

    fn retention_deadline(&self, reason: Disconnect) -> Option<Instant> {
        let final_close = matches!(reason, Disconnect::Closed(Some(1000 | 1001 | CLOSE_SESSION_DESTROYED)));
        if final_close || self.info.connection_id.is_none() || self.resume_limits.retention.is_zero() {
            return None;
        }
        Some(Instant::now() + self.resume_limits.retention)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SendOutcome {
    Sent,
    Failed,
    TimedOut,
}

/// Gives a blocked write `send_timeout`, and as much again each time the peer took bytes in the meantime and
/// `may_extend` still holds.
async fn bounded_send(
    sink: &mut Option<WsSink>,
    message: Message,
    send_timeout: Duration,
    may_extend: impl Fn() -> bool,
) -> SendOutcome {
    let Some(WsSink { frames, progress }) = sink else { return SendOutcome::Failed };
    let mut send = frames.send(message);
    loop {
        let written = progress.written();
        match timeout(send_timeout, &mut send).await {
            Ok(Ok(())) => return SendOutcome::Sent,
            Ok(Err(_)) => {
                *sink = None;
                return SendOutcome::Failed;
            }
            Err(_) if progress.written() != written && may_extend() => progress.record_slow_window(),
            Err(_) => {
                *sink = None;
                return SendOutcome::TimedOut;
            }
        }
    }
}

/// The transport the writer currently writes to.
struct Transport {
    session: Arc<Session>,
    sink: Option<WsSink>,
    /// The last write timed out: the network is gone, but the client may come back.
    stalled: bool,
    send_timeout: Duration,
}

impl Transport {
    async fn send(&mut self, message: Message) -> SendOutcome {
        let outcome = bounded_send(&mut self.sink, message, self.send_timeout, || !self.session.needs_writer()).await;
        self.stalled |= outcome == SendOutcome::TimedOut;
        outcome
    }

    async fn send_frame(&mut self, frame: Bytes) {
        if self.send(Message::Binary(frame)).await == SendOutcome::Sent {
            METRICS.ws_frames_sent.inc();
        }
    }
}

fn spawn_close(sink: WsSink, code: u16, reason: &'static str, send_timeout: Duration) {
    tokio::spawn(async move {
        let mut sink = Some(sink);
        let _ = bounded_send(&mut sink, close(code, reason), send_timeout, || false).await;
    });
}

async fn writer(session: Arc<Session>, first: WsSink, mut commands: mpsc::Receiver<WriterCmd>, timing: WriterTiming) {
    let mut transport =
        Transport { session: session.clone(), sink: Some(first), stalled: false, send_timeout: timing.send_timeout };
    let mut nonce: u32 = 0;
    let mut store = ResumeStore::new(session.resume_limits, session.resume_budget.clone());
    let mut ws_ping = tokio::time::interval_at(Instant::now() + timing.ws_ping_every, timing.ws_ping_every);
    let mut app_ping = tokio::time::interval_at(Instant::now() + timing.app_ping_every, timing.app_ping_every);
    let mut subs: Vec<Sub> = Vec::new();

    // The writer owns both expiry and replacement. A detached timer could end
    // the new transport between checking its generation and closing the outbox.
    let mut retention_deadline: Option<Instant> = None;
    let mut displaced = false;
    let closed = loop {
        if std::mem::take(&mut transport.stalled) {
            // The transport is as good as closed. A new generation releases its reader, whose late report is then
            // ignored, and the retention starts now.
            session.generation.send_modify(|generation| *generation += 1);
            retention_deadline = session.retention_deadline(Disconnect::Closed(None));
            if displaced || retention_deadline.is_none() {
                session.end();
            }
        }
        if retention_deadline.is_some_and(|deadline| deadline <= Instant::now()) {
            session.end();
        }
        // A queued replacement owns the next frame. Continuous direct traffic must
        // not starve attach/detach or send another frame to an obsolete sink.
        if !session.outbox.is_closed() && (!commands.is_empty() || !session.outbox.has_direct()) {
            let deadline = session.outbox.deadline().map(Instant::from_std).into_iter().chain(retention_deadline).min();
            let wait_deadline = async {
                match deadline {
                    Some(deadline) => sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::pin!(wait_deadline);
            tokio::select! {
                biased;
                Some(cmd) = commands.recv() => {
                    match cmd {
                        WriterCmd::MissingClientFrame { generation } => {
                            if *session.generation.borrow() == generation {
                                session.end();
                            }
                        }
                        WriterCmd::Displaced => {
                            displaced = true;
                            if retention_deadline.is_some() {
                                session.end();
                            }
                        }
                        WriterCmd::Attach { sink: new, last_received, reply } => {
                            // Ended after the upgrade looked at it (isDisconnecting), or not replayable.
                            let refusal = if displaced || session.outbox.is_closed()
                                || retention_deadline.is_some_and(|deadline| deadline <= Instant::now())
                            {
                                Some(NOT_RETAINED)
                            } else if !store.can_resume_after(last_received, std::time::Instant::now()) {
                                Some("Cannot replace socket: server is missing messages to replay")
                            } else {
                                None
                            };
                            if let Some(reason) = refusal {
                                spawn_close(new, 1008, reason, timing.send_timeout);
                                let _ = reply.send(None);
                                continue;
                            }
                            retention_deadline = None;
                            session.generation.send_modify(|generation| *generation += 1);
                            let generation = *session.generation.borrow();
                            if let Some(previous) = transport.sink.replace(new) {
                                spawn_close(
                                    previous,
                                    1008,
                                    "Replaced by a reconnected socket",
                                    timing.send_timeout,
                                );
                            }
                            let _ = reply.send(Some(generation));
                            let missed: Vec<Bytes> = store.after(last_received).cloned().collect();
                            for frame in missed {
                                transport.send_frame(frame).await;
                            }
                        }
                        WriterCmd::Detach { generation, reason } => {
                            if *session.generation.borrow() == generation {
                                if let Some(mut old) = transport.sink.take() {
                                    match reason {
                                        Disconnect::InvalidPayload => {
                                            spawn_close(old, 1003, "Invalid message format", timing.send_timeout);
                                        }
                                        Disconnect::Closed(Some(_)) => {
                                            // Tungstenite queues the peer's close acknowledgement while reading.
                                            // Flush that socket without delaying session cleanup or a new transport.
                                            tokio::spawn(async move {
                                                let _ = timeout(timing.send_timeout, old.frames.flush()).await;
                                            });
                                        }
                                        Disconnect::Closed(None) => {}
                                    }
                                }
                                retention_deadline = session.retention_deadline(reason);
                                if displaced || retention_deadline.is_none() {
                                    session.end();
                                }
                            }
                        }
                    }
                    continue;
                }
                _ = ws_ping.tick() => {
                    transport.send(Message::Ping(Bytes::new())).await;
                    continue;
                }
                _ = app_ping.tick() => {
                    let _ = session.outbox.push(Frame::Sub(wire::ping_entry()));
                    continue;
                }
                _ = session.outbox.wait() => {
                    if !session.outbox.has_direct() && !session.outbox.is_closed() {
                        continue;
                    }
                }
                _ = wait_deadline => {}
            }
        }

        let drained = session.outbox.drain();
        for frame in drained.frames {
            match frame {
                Frame::Sub(entry) => subs.push(entry),
                Frame::Direct(body) | Frame::RoomSnapshot(body) => {
                    if !subs.is_empty() {
                        let entries = std::mem::take(&mut subs);
                        METRICS.record_sub_messages(&entries);
                        nonce += 1;
                        let env = wire::batch_envelope(nonce, &entries);
                        store.add(nonce, env.clone(), std::time::Instant::now());
                        transport.send_frame(env).await;
                    }
                    nonce += 1;
                    let env = wire::envelope(nonce, &body);
                    store.add(nonce, env.clone(), std::time::Instant::now());
                    transport.send_frame(env).await;
                }
            }
        }
        if !subs.is_empty() {
            let entries = std::mem::take(&mut subs);
            METRICS.record_sub_messages(&entries);
            nonce += 1;
            let env = wire::batch_envelope(nonce, &entries);
            store.add(nonce, env.clone(), std::time::Instant::now());
            transport.send_frame(env).await;
        }
        if let Some(reason) = drained.closed {
            break reason;
        }
    };

    // Upgrades can outlive the registry lookup. Refuse queued sockets before closing the old transport.
    commands.close();
    while let Some(command) = commands.recv().await {
        command.reject_after_shutdown(timing.send_timeout);
    }
    if closed == CloseReason::SlowConsumer {
        METRICS.slow_consumers.inc();
        tracing::warn!(user = %session.info.user_uuid, "closing a slow consumer");
    }
    if transport.sink.is_some() {
        let reason = match closed {
            CloseReason::Replaced => "Back lost: A new connection from the same browser tab replaced this connection.",
            CloseReason::Ended | CloseReason::SlowConsumer => "Session ended",
        };
        transport.send(close(CLOSE_SESSION_DESTROYED, reason)).await;
    }
    session.ended.send_replace(true);
}

fn close(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame { code, reason: reason.into() }))
}

async fn reader(
    session: Arc<Session>,
    stream: impl futures_util::Stream<Item = Result<Message, axum::Error>> + Unpin,
    progress: WriteProgress,
    generation: u64,
) {
    // A timed-out writer has dropped its sink without sending a close frame. Release the
    // other half even if the peer is idle or the inbox is full. Only the writer ends a session.
    let mut ended = session.ended.subscribe();
    let mut current = session.generation.subscribe();
    tokio::select! {
        biased;
        _ = ended.wait_for(|done| *done) => {}
        _ = current.wait_for(|active| *active != generation) => {}
        _ = read_transport(&session, stream, progress, generation) => {}
    }
}

// Keep this wire limit aligned with PusherWebSocket. A single broadcast can span two
// normal queue budgets, while uploads keep the transport's larger frame allowance.
const MAX_BROADCAST_BYTES: usize = 4 * 1024 * 1024;

fn oversized_broadcast_error(message: &pb::ClientToServerMessage) -> Option<Frame> {
    use pb::client_to_server_message::Message as M;
    use pb::query_message::Query as Q;
    const REASON: &str = "Broadcast exceeds 4 MiB";
    match message.message.as_ref()? {
        M::QueryMessage(query) if matches!(query.query, Some(Q::SendEventQuery(_) | Q::SpaceStateQuery(_))) => {
            Some(wire::answer_error(query.id, REASON))
        }
        M::ItemEventMessage(_)
        | M::VariableMessage(_)
        | M::SetAreaPropertyVariableMessage(_)
        | M::EntityMessage(_)
        | M::EmotePromptMessage(_)
        | M::PlayGlobalMessage(_)
        | M::SetPlayerDetailsMessage(_)
        | M::PublicEvent(_)
        | M::UpdateSpaceMetadataMessage(_)
        | M::UpdateSpaceUserMessage(_) => {
            Some(wire::direct(pb::server_to_client_message::Message::ErrorMessage(pb::ErrorMessage {
                message: REASON.into(),
            })))
        }
        _ => None,
    }
}

async fn read_transport(
    session: &Session,
    mut stream: impl futures_util::Stream<Item = Result<Message, axum::Error>> + Unpin,
    progress: WriteProgress,
    generation: u64,
) {
    let reason = loop {
        let slow_windows = progress.slow_windows();
        let next = if session.idle_timer.is_zero() {
            stream.next().await
        } else {
            match timeout(session.idle_timer, stream.next()).await {
                Ok(next) => next,
                // No ping goes out behind a large frame, so a peer still taking it may have nothing to say.
                Err(_) if progress.slow_windows() != slow_windows => continue,
                Err(_) => None,
            }
        };
        let Some(Ok(next)) = next else { break Disconnect::Closed(None) };
        if *session.generation.borrow() != generation {
            return;
        }
        match next {
            Message::Binary(bytes) => {
                METRICS.ws_messages_received.inc();
                let size = bytes.len();
                let decoded = pb::FrontToPusherWebSocketMessage::decode(bytes).ok();
                let Some((nonce, message)) = decoded.and_then(|f| f.message.map(|m| (f.nonce, m))) else {
                    break Disconnect::InvalidPayload;
                };
                // A resumed transport re-sends its last frames: drop what was already handled.
                let last = session.last_client_nonce.load(Ordering::SeqCst);
                if nonce <= last {
                    continue;
                }
                // A replay that lost an earlier action cannot restore the logical session.
                if nonce != last + 1 {
                    let _ = session.writer.send(WriterCmd::MissingClientFrame { generation }).await;
                    return;
                }
                let Ok(permit) = session.inbox.reserve().await else { return };
                // Replacement cancels a waiting reservation. Commit the nonce and message
                // together under the generation read lock, with no await between them.
                let active = session.generation.borrow();
                if *active != generation {
                    return;
                }
                session.last_client_nonce.store(nonce, Ordering::SeqCst);
                // Consume the nonce even on refusal so replay cannot repeat the error or create a gap.
                if size > MAX_BROADCAST_BYTES
                    && let Some(error) = oversized_broadcast_error(&message)
                {
                    session.push(error);
                } else {
                    permit.send(message);
                }
            }
            Message::Close(frame) => break Disconnect::Closed(Some(frame.map_or(1005, |f| f.code))),
            Message::Text(_) | Message::Ping(_) | Message::Pong(_) => {}
        }
    };
    let _ = session.writer.send(WriterCmd::Detach { generation, reason }).await;
}

/// Upgrades that are refused still get a WebSocket: one message, then a normal close (the front reads the
/// reason from the message). Resumed connections carry `(lastReceivedNonce ?? 0) + 1` so the client does
/// not drop the error frame as a duplicate.
pub async fn reject(socket: WebSocket, message: pb::server_to_client_message::Message, nonce: u32) {
    let mut socket = socket;
    let body = pb::ServerToClientMessage { message: Some(message) }.encode_to_vec();
    let _ = socket.send(Message::Binary(wire::envelope(nonce, &body))).await;
    let _ = socket.send(close(1000, "Error message sent")).await;
}

/// Closes a socket right away (a resume that cannot be honoured).
pub async fn refuse(socket: WebSocket, code: u16, reason: &'static str) {
    let mut socket = socket;
    let _ = socket.send(close(code, reason)).await;
}

#[cfg(test)]
mod tests;
