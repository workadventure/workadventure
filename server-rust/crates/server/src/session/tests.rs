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
