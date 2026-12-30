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
                permit.send(message);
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
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct StuckSink;

    impl futures_util::Sink<Message> for StuckSink {
        type Error = std::io::Error;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }

        fn start_send(self: Pin<&mut Self>, _: Message) -> Result<(), Self::Error> {
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
    }

    /// A transport that reports no progress.
    fn untracked(sink: impl futures_util::Sink<Message, Error = std::io::Error> + Send + Unpin + 'static) -> WsSink {
        WsSink::new(sink, WriteProgress::default())
    }

    #[tokio::test]
    async fn a_stuck_frame_send_ends_a_session_without_retention() {
        let (mut session, commands, mut ended) = test_session(BatchTiming::DEFAULT);
        let config = Arc::get_mut(&mut session).unwrap();
        config.info.connection_id = Some("unretained".into());
        config.resume_limits.retention = Duration::ZERO;
        tokio::spawn(writer(session.clone(), untracked(StuckSink), commands, short_timing()));
        session.push(Frame::Direct(Bytes::from_static(b"frame")));
        timeout(Duration::from_secs(2), ended.changed()).await.unwrap().unwrap();
        assert!(session.outbox.is_closed());
    }

    struct RecordingSink {
        messages: mpsc::UnboundedSender<Message>,
    }

    impl futures_util::Sink<Message> for RecordingSink {
        type Error = std::io::Error;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
            self.messages.send(item).map_err(std::io::Error::other)
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
    }

    struct BlockingCloseSink {
        started: Option<oneshot::Sender<()>>,
    }

    impl futures_util::Sink<Message> for BlockingCloseSink {
        type Error = std::io::Error;

        fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
            if matches!(item, Message::Close(_))
                && let Some(started) = self.get_mut().started.take()
            {
                let _ = started.send(());
            }
            Ok(())
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }

        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
    }

    fn test_session(batch_timing: BatchTiming) -> (Arc<Session>, mpsc::Receiver<WriterCmd>, watch::Receiver<bool>) {
        let outboxes = Arc::new(Budget::new(usize::MAX));
        let resume_budget = Arc::new(Budget::new(usize::MAX));
        let (writer_tx, writer_rx) = mpsc::channel(4);
        let (inbox, _) = mpsc::channel(1);
        let (ended, ended_rx) = watch::channel(false);
        let session = Arc::new(Session {
            info: SessionInfo::default(),
            outbox: Outbox::new(Limits::default(), outboxes, batch_timing),
            user_id: OnceLock::new(),
            bbb_participant_id: OnceLock::new(),
            joined_at: OnceLock::new(),
            joined: Default::default(),
            last_client_nonce: AtomicU32::new(0),
            generation: watch::Sender::new(0),
            writer: writer_tx,
            inbox,
            ended,
            idle_timer: Duration::from_secs(120),
            resume_limits: ResumeLimits { retention: Duration::from_secs(30), max_frames: None, max_bytes: None },
            resume_budget,
        });
        (session, writer_rx, ended_rx)
    }

    #[test]
    fn a_rejected_room_snapshot_never_claims_a_user_id() {
        use futures_util::FutureExt;

        let (session, _commands, _ended) = test_session(BatchTiming::DEFAULT);
        session.end();
        assert!(!session.complete_join(42, Frame::RoomSnapshot(Bytes::new())));
        assert!(session.user_id().is_none());
        assert!(session.joined_at().is_none());
        assert!(session.joined.notified().now_or_never().is_none());
    }

    fn join_tab(session: &Arc<Session>) -> crate::room_actor::RoomCmd {
        use crate::room_actor::RoomCmd;
        use wa_core::{geometry::Viewport, room::JoinRequest};
        RoomCmd::Join {
            session: session.clone(),
            request: JoinRequest {
                profile: wa_core::user::Profile { tab_id: Some("tab".into()), ..Default::default() },
                position: Default::default(),
                availability: Default::default(),
                viewport: Viewport { left: 0, top: 0, right: 640, bottom: 480 },
                chat_id: None,
                variables: Default::default(),
            },
            player_variables: None,
        }
    }

    /// Long enough for a full queue that nobody drains to refuse its next frame.
    async fn overdue() {
        tokio::time::sleep(Duration::from_millis(1200)).await;
    }

    #[tokio::test]
    async fn a_rejected_reconnection_keeps_the_active_tab() {
        use crate::config::{Config, Env};
        use crate::room_actor::{RoomApiCmd, RoomCmd, get_or_spawn};

        let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
        let state = crate::AppState::new(config);
        let room = get_or_spawn(&state, "http://play.test/_/global/maps.test/tab.json");
        let (active, _commands, _ended) = test_session(BatchTiming::DEFAULT);
        let (failed, _commands2, _ended2) = test_session(BatchTiming::DEFAULT);
        for _ in 0..Limits::default().max_frames {
            failed.outbox.push(Frame::Direct(Bytes::new())).unwrap();
        }
        overdue().await;
        room.send(join_tab(&active)).await.unwrap();
        room.send(join_tab(&failed)).await.unwrap();
        let fence = async || {
            let (reply, read) = oneshot::channel();
            room.send(RoomCmd::Api(RoomApiCmd::Read { name: "score".into(), reply })).await.unwrap();
            read.await.unwrap().unwrap();
        };
        fence().await;
        assert!(active.joined_at().is_some());
        assert!(!active.is_disconnecting());
        assert!(failed.user_id().is_none());

        let (retry, _commands3, _ended3) = test_session(BatchTiming::DEFAULT);
        room.send(join_tab(&retry)).await.unwrap();
        room.send(RoomCmd::Leave { session: failed }).await.unwrap();
        fence().await;
        assert!(active.is_disconnecting());
        assert!(retry.joined_at().is_some());
        assert!(!retry.is_disconnecting());
        room.send(RoomCmd::Leave { session: retry }).await.unwrap();
    }

    #[tokio::test]
    async fn only_a_completed_join_takes_over_a_room_api_save() {
        use crate::config::{Config, Env};
        use crate::room_actor::{RoomApiCmd, RoomCmd, get_or_spawn};

        let url = "http://play.test/_/global/maps.test/room-api.json";
        enum Join {
            Cancelled,
            SnapshotRejected,
            Completed,
        }
        for outcome in [Join::Cancelled, Join::SnapshotRejected, Join::Completed] {
            let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
            let state = crate::AppState::new(config);
            let room = get_or_spawn(&state, url);
            let (reply, saved) = oneshot::channel();
            room.send(RoomCmd::Api(RoomApiCmd::Save {
                room: room.clone(),
                name: "score".into(),
                value: "7".into(),
                reply,
            }))
            .await
            .unwrap();
            saved.await.unwrap().unwrap();

            let (session, _commands, _ended) = test_session(BatchTiming::DEFAULT);
            match outcome {
                Join::Cancelled => session.end(),
                Join::SnapshotRejected => {
                    for _ in 0..Limits::default().max_frames {
                        session.outbox.push(Frame::Direct(Bytes::new())).unwrap();
                    }
                    overdue().await;
                    assert!(!session.is_disconnecting());
                }
                Join::Completed => {}
            }
            room.send(join_tab(&session)).await.unwrap();
            room.send(RoomCmd::Leave { session: session.clone() }).await.unwrap();
            // Wait for the actor to process both commands before releasing the test handle.
            let (reply, read) = oneshot::channel();
            room.send(RoomCmd::Api(RoomApiCmd::Read { name: "score".into(), reply })).await.unwrap();
            assert_eq!(read.await.unwrap().unwrap().as_deref(), Some("7"));
            assert_eq!(session.user_id().is_some(), matches!(outcome, Join::Completed));
            let completed = matches!(outcome, Join::Completed);
            assert_eq!(session.joined_at().is_some(), completed);
            drop(room);
            assert_eq!(state.rooms.get(url).is_some(), !completed);
        }
    }

    fn recording_sink() -> (WsSink, mpsc::UnboundedReceiver<Message>) {
        let (messages, received) = mpsc::unbounded_channel();
        (untracked(RecordingSink { messages }), received)
    }

    fn short_timing() -> WriterTiming {
        WriterTiming {
            send_timeout: Duration::from_millis(5),
            ws_ping_every: Duration::from_secs(3600),
            app_ping_every: Duration::from_secs(3600),
        }
    }

    #[tokio::test]
    async fn a_pending_resume_takes_over_before_the_next_direct_frame() {
        let (session, commands, _) = test_session(BatchTiming::DEFAULT);
        let (new, mut messages) = recording_sink();
        let (reply, attached) = oneshot::channel();
        session.writer.send(WriterCmd::Attach { sink: new, last_received: 0, reply }).await.unwrap();
        session.push(Frame::Direct(Bytes::from_static(b"pending")));
        let task = tokio::spawn(writer(session.clone(), untracked(StuckSink), commands, short_timing()));
        assert_eq!(timeout(Duration::from_secs(1), attached).await.unwrap().unwrap(), Some(1));
        assert!(matches!(timeout(Duration::from_secs(1), messages.recv()).await.unwrap(), Some(Message::Binary(_))));
        session.end();
        task.await.unwrap();
    }

    #[tokio::test]
    async fn a_successful_resume_releases_the_previous_retention_timer() {
        let (mut session, commands, _ended) = test_session(BatchTiming::DEFAULT);
        Arc::get_mut(&mut session).unwrap().info.connection_id = Some("retained".into());
        let weak = Arc::downgrade(&session);
        let (old, _old_messages) = recording_sink();
        let (new, mut messages) = recording_sink();
        let task = tokio::spawn(writer(session.clone(), old, commands, short_timing()));
        session.writer.send(WriterCmd::Detach { generation: 0, reason: Disconnect::Closed(None) }).await.unwrap();
        let (reply, attached) = oneshot::channel();
        session.writer.send(WriterCmd::Attach { sink: new, last_received: 0, reply }).await.unwrap();
        assert_eq!(timeout(Duration::from_secs(2), attached).await.unwrap().unwrap(), Some(1));

        session.writer.send(WriterCmd::Detach { generation: 0, reason: Disconnect::Closed(Some(1000)) }).await.unwrap();
        session.push(Frame::Direct(Bytes::from_static(b"after resume")));
        assert!(matches!(timeout(Duration::from_secs(2), messages.recv()).await.unwrap(), Some(Message::Binary(_))));
        session.writer.send(WriterCmd::Detach { generation: 1, reason: Disconnect::Closed(Some(1000)) }).await.unwrap();
        timeout(Duration::from_secs(2), task).await.unwrap().unwrap();
        drop(session);
        assert!(weak.upgrade().is_none(), "a previous transport kept the ended session alive");
    }

    #[tokio::test]
    async fn a_refused_replay_does_not_cancel_an_existing_retention_deadline() {
        let (mut session, commands, mut ended) = test_session(BatchTiming::DEFAULT);
        let config = Arc::get_mut(&mut session).unwrap();
        config.info.connection_id = Some("retained".into());
        config.resume_limits.retention = Duration::from_millis(100);
        let (old, _old_messages) = recording_sink();
        let (new, _new_messages) = recording_sink();
        let (reply, attached) = oneshot::channel();
        session.writer.send(WriterCmd::Detach { generation: 0, reason: Disconnect::Closed(None) }).await.unwrap();
        session.writer.send(WriterCmd::Attach { sink: new, last_received: 1, reply }).await.unwrap();
        let started = Instant::now();
        tokio::spawn(writer(session.clone(), old, commands, short_timing()));
        assert_eq!(timeout(Duration::from_secs(2), attached).await.unwrap().unwrap(), None);
        timeout(Duration::from_secs(2), ended.changed()).await.unwrap().unwrap();
        assert!(started.elapsed() >= session.resume_limits.retention);
        assert!(session.is_ended());
    }

    #[tokio::test]
    async fn a_stuck_replacement_close_is_bounded_and_stale_detach_keeps_the_new_sink() {
        let (session, commands, mut ended) = test_session(BatchTiming::DEFAULT);
        let (close_started, started) = oneshot::channel();
        let old_sink = untracked(BlockingCloseSink { started: Some(close_started) });
        let (new_sink, mut writes) = recording_sink();
        tokio::spawn(writer(session.clone(), old_sink, commands, short_timing()));

        let (reply, attached) = oneshot::channel();
        session.writer.send(WriterCmd::Attach { sink: new_sink, last_received: 0, reply }).await.unwrap();
        tokio::time::timeout(Duration::from_millis(100), started).await.unwrap().unwrap();
        session.writer.send(WriterCmd::Detach { generation: 0, reason: Disconnect::InvalidPayload }).await.unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_millis(100), attached).await.unwrap().unwrap(), Some(1));
        assert_eq!(*session.generation.borrow(), 1);

        session.push(Frame::Direct(Bytes::from_static(b"after-attach")));
        assert!(matches!(
            tokio::time::timeout(Duration::from_millis(100), writes.recv()).await.unwrap().unwrap(),
            Message::Binary(_)
        ));
        session.end();
        tokio::time::timeout(Duration::from_millis(100), ended.changed()).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_stuck_resume_refusal_close_does_not_end_the_existing_session() {
        let (session, commands, mut ended) = test_session(BatchTiming::DEFAULT);
        let (initial_sink, mut writes) = recording_sink();
        tokio::spawn(writer(session.clone(), initial_sink, commands, short_timing()));

        let (reply, refused) = oneshot::channel();
        session.writer.send(WriterCmd::Attach { sink: untracked(StuckSink), last_received: 1, reply }).await.unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_millis(100), refused).await.unwrap().unwrap(), None);
        assert!(!session.is_ended());

        session.push(Frame::Direct(Bytes::from_static(b"existing-socket")));
        assert!(matches!(
            tokio::time::timeout(Duration::from_millis(100), writes.recv()).await.unwrap().unwrap(),
            Message::Binary(_)
        ));
        session.end();
        tokio::time::timeout(Duration::from_millis(100), ended.changed()).await.unwrap().unwrap();
    }

    /// A resumable session whose transport stopped accepting writes.
    fn stalled_session(timing: WriterTiming) -> (Arc<Session>, watch::Receiver<bool>) {
        let (mut session, commands, ended) = test_session(BatchTiming::DEFAULT);
        let config = Arc::get_mut(&mut session).unwrap();
        config.info.connection_id = Some("retained".into());
        config.resume_limits.retention = Duration::from_millis(500);
        tokio::spawn(writer(session.clone(), untracked(StuckSink), commands, timing));
        (session, ended)
    }

    #[tokio::test]
    async fn a_stalled_transport_keeps_the_session_resumable_until_retention_expires() {
        let ping = WriterTiming { ws_ping_every: Duration::from_millis(5), ..short_timing() };
        for (blocked, timing) in [("frame", short_timing()), ("ping", ping)] {
            let (session, mut ended) = stalled_session(timing);
            session.push(Frame::Direct(Bytes::from_static(b"missed")));
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(!session.is_disconnecting(), "a blocked {blocked} ended the session");

            let (sink, mut writes) = recording_sink();
            let (reply, attached) = oneshot::channel();
            session.writer.send(WriterCmd::Attach { sink, last_received: 0, reply }).await.unwrap();
            assert!(timeout(Duration::from_secs(2), attached).await.unwrap().unwrap().is_some(), "{blocked}");
            let replayed = async {
                loop {
                    if let Some(Message::Binary(frame)) = writes.recv().await {
                        break frame;
                    }
                }
            };
            assert_eq!(timeout(Duration::from_secs(2), replayed).await.unwrap(), wire::envelope(1, b"missed"));
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert!(!session.is_disconnecting(), "the resumed session kept the old deadline");
            session.end();
            timeout(Duration::from_secs(2), ended.changed()).await.unwrap().unwrap();
        }

        let (session, mut ended) = stalled_session(short_timing());
        session.push(Frame::Direct(Bytes::from_static(b"missed")));
        timeout(Duration::from_secs(2), ended.changed()).await.expect("retention must expire").unwrap();
    }

    #[tokio::test]
    async fn a_stalled_transport_is_released_while_its_session_is_retained() {
        let (socket, mut client) = pair().await;
        let (sink, stream) = socket.split();
        drop(sink);
        let (session, _ended) = stalled_session(short_timing());
        tokio::spawn(reader(session.clone(), stream, WriteProgress::default(), 0));
        session.push(Frame::Direct(Bytes::from_static(b"stalled")));

        let next = timeout(Duration::from_millis(300), client.next()).await.expect("the reader kept the idle socket");
        assert!(matches!(next, None | Some(Err(_))));
        assert!(!session.is_disconnecting());
    }

    #[tokio::test]
    async fn a_stuck_websocket_ping_ends_the_session() {
        let (session, commands, mut ended) = test_session(BatchTiming::DEFAULT);
        let timing = WriterTiming {
            send_timeout: Duration::from_millis(5),
            ws_ping_every: Duration::from_millis(5),
            app_ping_every: Duration::from_secs(3600),
        };
        tokio::spawn(writer(session.clone(), untracked(StuckSink), commands, timing));

        tokio::time::timeout(Duration::from_millis(200), ended.changed()).await.unwrap().unwrap();
        assert!(session.is_ended());
    }

    #[tokio::test]
    async fn a_stuck_writer_releases_the_idle_socket_without_waiting_for_client_input() {
        let (socket, mut client) = pair().await;
        let (sink, stream) = socket.split();
        drop(sink);
        let (session, commands, mut ended) = test_session(BatchTiming::DEFAULT);
        tokio::spawn(reader(session.clone(), stream, WriteProgress::default(), 0));
        tokio::spawn(writer(session.clone(), untracked(StuckSink), commands, short_timing()));
        session.push(Frame::Direct(Bytes::from_static(b"stalled")));

        timeout(Duration::from_secs(2), ended.changed()).await.unwrap().unwrap();
        let next = timeout(Duration::from_secs(2), client.next()).await.expect("reader kept the idle socket open");
        assert!(matches!(next, None | Some(Err(_))));
    }

    /// A resumable session blocked on one frame, whose transport advances until the returned task is aborted.
    fn slow_session() -> (Arc<Session>, watch::Receiver<bool>, WriteProgress, tokio::task::JoinHandle<()>) {
        let (mut session, commands, ended) = test_session(BatchTiming::DEFAULT);
        Arc::get_mut(&mut session).unwrap().info.connection_id = Some("slow".into());
        let progress = WriteProgress::default();
        let advancing = progress.clone();
        let link = tokio::spawn(async move {
            loop {
                advancing.add(1);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let timing = WriterTiming { send_timeout: Duration::from_millis(100), ..short_timing() };
        tokio::spawn(writer(session.clone(), WsSink::new(StuckSink, progress.clone()), commands, timing));
        session.push(Frame::Direct(Bytes::from_static(b"large")));
        (session, ended, progress, link)
    }

    #[tokio::test]
    async fn a_slow_transport_is_dropped_only_once_it_stops_advancing() {
        let (session, _ended, _, link) = slow_session();
        let mut generation = session.generation.subscribe();
        assert!(timeout(Duration::from_millis(500), generation.changed()).await.is_err(), "dropped while advancing");
        link.abort();
        timeout(Duration::from_secs(2), generation.changed()).await.expect("a stopped transport was kept").unwrap();
        assert!(!session.is_disconnecting(), "the session must stay resumable");
    }

    #[tokio::test]
    async fn an_advancing_transport_does_not_hold_up_a_resume_or_the_end_of_the_session() {
        let (session, mut ended, progress, _link) = slow_session();
        while progress.slow_windows() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let (sink, mut writes) = recording_sink();
        let (reply, attached) = oneshot::channel();
        session.writer.send(WriterCmd::Attach { sink, last_received: 0, reply }).await.unwrap();
        assert!(timeout(Duration::from_secs(2), attached).await.expect("the resume waited").unwrap().is_some());
        let replay = timeout(Duration::from_secs(2), writes.recv()).await.unwrap();
        assert_eq!(replay, Some(Message::Binary(wire::envelope(1, b"large"))));
        session.end();
        timeout(Duration::from_secs(2), ended.changed()).await.unwrap().unwrap();

        let (session, mut ended, _, _link) = slow_session();
        session.end();
        timeout(Duration::from_secs(2), ended.changed()).await.expect("the end waited").unwrap();
    }

    #[tokio::test]
    async fn a_silent_peer_is_not_idle_while_it_takes_a_large_frame() {
        let (mut session, mut commands, _ended) = test_session(BatchTiming::DEFAULT);
        Arc::get_mut(&mut session).unwrap().idle_timer = Duration::from_millis(200);
        let progress = WriteProgress::default();
        tokio::spawn(reader(session.clone(), futures_util::stream::pending(), progress.clone(), 0));
        for _ in 0..20 {
            progress.record_slow_window();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(commands.try_recv().is_err(), "the reader expired during the write");
        // Bytes a socket buffer absorbs say nothing about the peer.
        progress.add(1);
        let command = timeout(Duration::from_secs(2), commands.recv()).await.expect("the idle peer was kept");
        assert!(matches!(command, Some(WriterCmd::Detach { reason: Disconnect::Closed(None), .. })));
    }

    fn incoming(nonces: &[u32]) -> impl futures_util::Stream<Item = Result<Message, axum::Error>> + Unpin {
        futures_util::stream::iter(nonces.iter().map(|&nonce| {
            let frame = pb::FrontToPusherWebSocketMessage { nonce, message: Some(Default::default()) };
            Ok(Message::Binary(frame.encode_to_vec().into()))
        }))
    }

    #[test]
    fn transport_keepalive_adapts_without_changing_application_pings() {
        for (seconds, expected) in [(0, 25), (20, 10), (50, 25), (120, 25)] {
            let timing = WriterTiming::for_idle_timer(Duration::from_secs(seconds));
            assert_eq!(timing.ws_ping_every, Duration::from_secs(expected));
            assert_eq!(timing.app_ping_every, APP_PING_EVERY);
        }
    }

    #[tokio::test]
    async fn each_session_uses_its_own_idle_timer_and_zero_disables_it() {
        let (mut unlimited, live, _) = test_session(BatchTiming::DEFAULT);
        let (mut expiring, mut idle, _) = test_session(BatchTiming::DEFAULT);
        Arc::get_mut(&mut unlimited).unwrap().idle_timer = Duration::ZERO;
        Arc::get_mut(&mut expiring).unwrap().idle_timer = Duration::from_millis(10);
        let retained =
            tokio::spawn(reader(unlimited.clone(), futures_util::stream::pending(), WriteProgress::default(), 0));
        let expired = tokio::spawn(reader(expiring, futures_util::stream::pending(), WriteProgress::default(), 0));
        timeout(Duration::from_secs(1), expired).await.unwrap().unwrap();
        assert!(matches!(idle.try_recv(), Ok(WriterCmd::Detach { reason: Disconnect::Closed(None), .. })));
        assert!(live.is_empty() && !retained.is_finished());
        unlimited.ended.send_replace(true);
        retained.await.unwrap();
    }

    #[tokio::test]
    async fn session_end_interrupts_a_reader_waiting_for_inbox_capacity() {
        let (mut session, _commands, _ended) = test_session(BatchTiming::DEFAULT);
        let (inbox, _full) = mpsc::channel(1);
        inbox.try_send(pb::ClientToServerMessage::default()).unwrap();
        Arc::get_mut(&mut session).unwrap().inbox = inbox;
        let task = reader(session.clone(), incoming(&[1]), WriteProgress::default(), 0);
        tokio::pin!(task);
        assert!(futures_util::FutureExt::now_or_never(task.as_mut()).is_none());
        session.ended.send_replace(true);
        timeout(Duration::from_secs(2), task).await.expect("reader blocked on full inbox");
    }

    #[tokio::test]
    async fn replacement_releases_a_blocked_reader_without_losing_the_replayed_message() {
        let (mut session, commands, _ended) = test_session(BatchTiming::DEFAULT);
        let (inbox, mut messages) = mpsc::channel(1);
        Arc::get_mut(&mut session).unwrap().inbox = inbox;
        let old = reader(session.clone(), incoming(&[1, 2]), WriteProgress::default(), 0);
        tokio::pin!(old);
        assert!(futures_util::FutureExt::now_or_never(old.as_mut()).is_none());
        assert_eq!(messages.len(), 1);

        let (sink, _writes) = recording_sink();
        let task = tokio::spawn(writer(session.clone(), sink, commands, short_timing()));
        let (sink, _new_writes) = recording_sink();
        let (reply, attached) = oneshot::channel();
        session.writer.send(WriterCmd::Attach { sink, last_received: 0, reply }).await.unwrap();
        let generation = attached.await.unwrap().unwrap();
        assert!(futures_util::FutureExt::now_or_never(old.as_mut()).is_some(), "the previous reader is still blocked");
        assert_eq!(session.last_client_nonce.load(Ordering::SeqCst), 1);
        messages.try_recv().unwrap();
        reader(session.clone(), incoming(&[1, 2, 2]), WriteProgress::default(), generation).await;
        assert_eq!(messages.len(), 1);
        assert_eq!(session.last_client_nonce.load(Ordering::SeqCst), 2);
        session.end();
        task.await.unwrap();
    }

    #[tokio::test]
    async fn app_ping_does_not_flush_an_open_batch_before_its_deadline() {
        let batch_timing = BatchTiming::new(100, 0);
        let (session, commands, mut ended) = test_session(batch_timing);
        let (sink, mut writes) = recording_sink();
        session.push(Frame::Sub(wire::ping_entry()));
        let timing = WriterTiming {
            send_timeout: Duration::from_millis(50),
            ws_ping_every: Duration::from_secs(3600),
            app_ping_every: Duration::from_millis(5),
        };
        tokio::spawn(writer(session.clone(), sink, commands, timing));

        assert!(tokio::time::timeout(Duration::from_millis(30), writes.recv()).await.is_err());
        assert!(matches!(
            tokio::time::timeout(Duration::from_millis(200), writes.recv()).await.unwrap().unwrap(),
            Message::Binary(_)
        ));
        session.end();
        tokio::time::timeout(Duration::from_millis(100), ended.changed()).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn stuck_replacement_and_refusal_closes_do_not_block_writer_loop() {
        let long_timing = WriterTiming {
            send_timeout: Duration::from_secs(10),
            ws_ping_every: Duration::from_secs(3600),
            app_ping_every: Duration::from_secs(3600),
        };

        let (session, commands, mut ended) = test_session(BatchTiming::DEFAULT);
        let (close_started, started) = oneshot::channel();
        let old_sink = untracked(BlockingCloseSink { started: Some(close_started) });
        let (new_sink, mut writes) = recording_sink();
        tokio::spawn(writer(session.clone(), old_sink, commands, long_timing));

        let (reply, attached) = oneshot::channel();
        session.writer.send(WriterCmd::Attach { sink: new_sink, last_received: 0, reply }).await.unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_millis(50), attached).await.unwrap().unwrap(), Some(1));
        tokio::time::timeout(Duration::from_millis(50), started).await.unwrap().unwrap();

        session.push(Frame::Direct(Bytes::from_static(b"after-attach")));
        assert!(matches!(
            tokio::time::timeout(Duration::from_millis(50), writes.recv()).await.unwrap().unwrap(),
            Message::Binary(_)
        ));
        session.end();
        tokio::time::timeout(Duration::from_millis(100), ended.changed()).await.unwrap().unwrap();

        let (session, commands, mut ended) = test_session(BatchTiming::DEFAULT);
        let (initial_sink, mut writes) = recording_sink();
        tokio::spawn(writer(session.clone(), initial_sink, commands, long_timing));

        let (reply, refused) = oneshot::channel();
        session.writer.send(WriterCmd::Attach { sink: untracked(StuckSink), last_received: 1, reply }).await.unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_millis(50), refused).await.unwrap().unwrap(), None);

        session.push(Frame::Direct(Bytes::from_static(b"existing-socket")));
        assert!(matches!(
            tokio::time::timeout(Duration::from_millis(50), writes.recv()).await.unwrap().unwrap(),
            Message::Binary(_)
        ));
        session.end();
        tokio::time::timeout(Duration::from_millis(100), ended.changed()).await.unwrap().unwrap();
    }

    type Client = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    /// A server-side WebSocket and the client at its other end.
    async fn pair() -> (WebSocket, Client) {
        let (tx, mut rx) = mpsc::channel(1);
        let app = axum::Router::new().route(
            "/",
            axum::routing::get(move |ws: axum::extract::WebSocketUpgrade| {
                let tx = tx.clone();
                async move {
                    ws.on_upgrade(move |socket| async move {
                        let _ = tx.send(socket).await;
                    })
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(axum::serve(listener, app).into_future());
        let (client, _) = tokio_tungstenite::connect_async(format!("ws://{address}/")).await.unwrap();
        (rx.recv().await.unwrap(), client)
    }

    /// A resumable session on `socket`, as the pusher's /room upgrade starts it.
    fn start(socket: WebSocket) -> SessionParts {
        let budgets =
            Budgets { outboxes: Arc::new(Budget::new(usize::MAX)), resume: Arc::new(Budget::new(usize::MAX)) };
        let info = SessionInfo { connection_id: Some("c".into()), ..Default::default() };
        let limits = ResumeLimits { retention: Duration::from_secs(60), max_frames: None, max_bytes: None };
        Session::start(
            info,
            socket,
            WriteProgress::default(),
            Duration::from_secs(120),
            limits,
            BatchTiming::DEFAULT,
            &budgets,
        )
    }

    async fn close_code(client: &mut Client) -> Option<u16> {
        use tokio_tungstenite::tungstenite::Message as WsMsg;
        match timeout(Duration::from_secs(5), client.next()).await {
            Ok(Some(Ok(WsMsg::Close(Some(frame))))) => Some(frame.code.into()),
            _ => None,
        }
    }

    #[tokio::test]
    async fn a_replaced_session_explains_the_close_to_the_old_tab() {
        use tokio_tungstenite::tungstenite::Message as WsMsg;
        let (socket, mut client) = pair().await;
        let parts = start(socket);
        parts.session.end_replaced();
        let frame = timeout(Duration::from_secs(5), client.next()).await.unwrap();
        let Some(Ok(WsMsg::Close(Some(frame)))) = frame else { panic!("expected close frame") };
        assert_eq!(u16::from(frame.code), 4000);
        assert!(frame.reason.contains("same browser tab"));
    }

    #[tokio::test]
    async fn a_resume_racing_writer_shutdown_always_receives_a_policy_close() {
        let (session, commands, _ended) = test_session(BatchTiming::DEFAULT);
        let (queued, mut queued_client) = pair().await;
        let (late, mut late_client) = pair().await;
        let pending = session.resume(queued, WriteProgress::default(), 0);
        tokio::pin!(pending);
        use futures_util::FutureExt;
        assert!(pending.as_mut().now_or_never().is_none());
        assert_eq!(commands.len(), 1);

        session.end();
        let (original, _messages) = recording_sink();
        writer(session.clone(), original, commands, short_timing()).await;

        assert!(!pending.await);
        assert!(!session.resume(late, WriteProgress::default(), 0).await);
        assert_eq!(close_code(&mut queued_client).await, Some(1008));
        assert_eq!(close_code(&mut late_client).await, Some(1008));
    }

    #[tokio::test]
    async fn a_session_that_is_ending_refuses_a_resume() {
        let (socket, _client) = pair().await;
        let parts = start(socket);
        let (late, mut late_client) = pair().await;
        // Ended after the upgrade checked it, before the writer took the transport.
        parts.session.end();
        assert!(!parts.session.resume(late, WriteProgress::default(), 0).await);
        assert_eq!(close_code(&mut late_client).await, Some(1008));
    }

    #[tokio::test]
    async fn a_replaced_transport_cannot_end_the_session_with_a_broken_frame() {
        use tokio_tungstenite::tungstenite::Message as WsMsg;
        let (socket, mut old) = pair().await;
        let mut parts = start(socket);
        let (new, _new_client) = pair().await;
        assert!(parts.session.resume(new, WriteProgress::default(), 0).await);
        // The old client sends garbage before it reads its 1008: the pusher only closes that transport.
        old.send(WsMsg::Binary(vec![0xff; 3].into())).await.unwrap();
        let ended = timeout(Duration::from_millis(500), parts.ended.wait_for(|e| *e)).await;
        assert!(ended.is_err() && !parts.session.is_disconnecting());
    }
}
