//! One ordered, bounded stream per participation. The room keeps the browser
//! session and its replay buffer. The space owner runs all media and state logic.
mod commands;
pub(crate) mod control;
use super::*;
use crate::budget::Budget;
use crate::moderation_peers::routing::grpc;
use crate::outbox::{LAGGING_BYTES, Limits, Sub};
pub(crate) use grpc::remote;
use pb::replica_command::Action;
use pb::replica_frame::Frame as Payload;
use pb::space_replica_server::{SpaceReplica, SpaceReplicaServer};
use prost::Message;
use tokio::sync::{mpsc, oneshot};
use tonic::codegen::tokio_stream::{StreamExt, wrappers::ReceiverStream};
use tonic::{Request, Response, Status, Streaming};

pub(crate) struct Owner(AppState);

pub(crate) fn service(state: AppState) -> SpaceReplicaServer<Owner> {
    let limit = state.config.grpc_max_message_size;
    SpaceReplicaServer::new(Owner(state)).max_decoding_message_size(limit).max_encoding_message_size(limit)
}

/// Commands waiting for the space owner.
const CAPACITY: usize = 64;

/// The size of a queued frame, held until the stream takes it.
struct Charge {
    backlog: Arc<Budget>,
    shared: Arc<Budget>,
    bytes: usize,
}

impl Charge {
    /// The policy of a browser's outbox: the first frame always fits, and only a participant that lags pays for
    /// a full shared budget.
    fn claim(backlog: &Arc<Budget>, shared: &Arc<Budget>, bytes: usize) -> Option<Self> {
        let queued = backlog.used();
        if queued == 0 {
            backlog.add(bytes);
        } else if !backlog.try_add(bytes) {
            return None;
        }
        if queued <= LAGGING_BYTES {
            shared.add(bytes);
        } else if !shared.try_add(bytes) {
            backlog.sub(bytes);
            return None;
        }
        Some(Self { backlog: backlog.clone(), shared: shared.clone(), bytes })
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.backlog.sub(self.bytes);
        self.shared.sub(self.bytes);
    }
}

struct Remote {
    /// What this participant has not received yet.
    backlog: Arc<Budget>,
    shared: Arc<Budget>,
    queue: mpsc::Sender<(pb::ReplicaFrame, Charge)>,
    overflow: tokio::sync::Notify,
}

impl Remote {
    /// One change of the space can send a participant one frame per member, before its stream can take any.
    fn new(shared: Arc<Budget>) -> (Self, mpsc::Receiver<(pb::ReplicaFrame, Charge)>) {
        let limits = Limits::default();
        let (queue, frames) = mpsc::channel(limits.max_frames);
        let backlog = Arc::new(Budget::new(limits.max_bytes));
        (Self { backlog, shared, queue, overflow: Default::default() }, frames)
    }
}

impl Recipient for Remote {
    fn push(&self, frame: Frame) {
        let payload = match frame {
            Frame::Direct(bytes) => Payload::Direct(bytes),
            Frame::Sub(sub) => Payload::BatchEntry(sub.bytes),
            Frame::RoomSnapshot(_) => unreachable!("room snapshots are not space messages"),
        };
        let frame = pb::ReplicaFrame { frame: Some(payload) };
        let bytes = frame.encoded_len();
        let sent = Charge::claim(&self.backlog, &self.shared, bytes)
            .is_some_and(|charge| self.queue.try_send((frame, charge)).is_ok());
        if !sent {
            self.overflow.notify_one();
        }
    }
}

#[tonic::async_trait]
impl SpaceReplica for Owner {
    type ParticipateStream =
        std::pin::Pin<Box<dyn tonic::codegen::tokio_stream::Stream<Item = Result<pb::ReplicaFrame, Status>> + Send>>;
    async fn close_space(&self, req: Request<pb::ReplicaSpace>) -> Result<Response<pb::ReplicaResult>, Status> {
        grpc::accept(&self.0, &req, &req.get_ref().key)?;
        let status = crate::admin::close_local(&self.0, &req.into_inner().key).await;
        Ok(control::result(status))
    }

    async fn recording_webhook(&self, req: Request<pb::ReplicaWebhook>) -> Result<Response<pb::ReplicaResult>, Status> {
        grpc::accept(&self.0, &req, &req.get_ref().key)?;
        let event = req.into_inner();
        let status =
            crate::admin::egress_local(&self.0, &event.key, &event.session_id, event.authorization, event.body).await;
        Ok(control::result(status))
    }

    async fn list_members(&self, req: Request<pb::ReplicaList>) -> Result<Response<pb::ReplicaMembers>, Status> {
        grpc::authenticate(&self.0, &req)?;
        Ok(Response::new(control::local_members(&self.0, tokio::time::Instant::now() + Duration::from_secs(1)).await))
    }

    async fn participate(
        &self,
        request: Request<Streaming<pb::ReplicaCommand>>,
    ) -> Result<Response<Self::ParticipateStream>, Status> {
        grpc::authenticate(&self.0, &request)?;
        let mut incoming = request.into_inner();
        let first = tokio::time::timeout(Duration::from_secs(5), incoming.message())
            .await
            .map_err(|_| Status::deadline_exceeded("Missing space join"))??;
        let Some(Action::Join(join)) = first.and_then(|c| c.action) else {
            return Err(Status::invalid_argument("Expected space join"));
        };
        if remote(&self.0, &join.key) || !join.key.strip_suffix(&join.local_name).is_some_and(|w| w.ends_with('.')) {
            return Err(Status::unavailable("Wrong space owner"));
        }
        let id =
            join.user.as_ref().ok_or_else(|| Status::invalid_argument("Missing participant"))?.space_user_id.clone();
        let (peer, rx) = Remote::new(self.0.budgets.outboxes.clone());
        let peer = Arc::new(peer);
        let space = get_or_spawn(&self.0, &join.key, &join.local_name);
        tokio::spawn(async move {
            let leave = tokio::select! {
                _=peer.queue.closed()=>None,
                _=peer.overflow.notified()=>None,
                _=space.closed()=>None,
                result=receive(&space,&id,peer.clone(),join,incoming)=>result,
            };
            let _ = space.send(SpaceCmd::Leave { session: peer.clone(), id, query_id: leave }).await;
            drop(space);
            // Late recording results use a weak recipient. Keep it until the room
            // has drained its outstanding replies, without retaining the actor.
            if leave.is_some() {
                let _ = tokio::time::timeout(Duration::from_secs(60), peer.queue.closed()).await;
            }
        });
        let frames = ReceiverStream::new(rx).map(|(frame, _)| Ok(frame));
        Ok(Response::new(grpc::until_shutdown(&self.0, frames)))
    }
}

async fn receive(
    space: &SpaceHandle,
    id: &str,
    session: Arc<dyn Recipient>,
    first: pb::ReplicaJoin,
    mut input: Streaming<pb::ReplicaCommand>,
) -> Option<i32> {
    let attempts = JoinAttempts::default();
    let mut pending = HashMap::<i32, oneshot::Sender<()>>::new();
    let mut action = Action::Join(first);
    loop {
        let cmd = match action {
            Action::Join(join) => {
                let user = commands::member(join.user?);
                if user.space_user_id != id {
                    return None;
                }
                let filter = match join.filter {
                    0 => FilterType::AllUsers,
                    1 => FilterType::LiveStreamingUsers,
                    2 => FilterType::LiveStreamingUsersWithFeedback,
                    _ => return None,
                };
                attempts.start(join.query_id, || space.clone())?;
                Some(SpaceCmd::Join {
                    session: session.clone(),
                    user,
                    filter,
                    properties_to_sync: join.properties,
                    attempts: attempts.clone(),
                    query_id: join.query_id,
                })
            }
            Action::Leave(leave) => return leave.query_id,
            Action::Cancel(q) => {
                if attempts.contains(q) && attempts.should_leave_on_abort(q) {
                    return None;
                }
                if let Some(tx) = pending.remove(&q) {
                    let _ = tx.send(());
                }
                None
            }
            other => {
                let command = if let Action::State(query) = other {
                    let (tx, cancelled) = oneshot::channel();
                    pending.retain(|_, tx| !tx.is_closed());
                    pending.insert(query.query_id, tx);
                    SpaceCmd::StateQuery {
                        session: session.clone(),
                        id: id.into(),
                        query_id: query.query_id,
                        cancelled,
                        recording_guard: Some(space.clone()),
                        query: query.state?.query,
                    }
                } else {
                    commands::decode(id.to_owned(), other)?
                };
                Some(SpaceCmd::Relayed { session: session.clone(), id: id.into(), command: Box::new(command) })
            }
        };
        if let Some(cmd) = cmd {
            space.send(cmd).await.ok()?;
        }
        action = input.message().await.ok()??.action?;
    }
}

/// Only successive streams for the same session and space must wait for
/// each other. Other spaces and room commands continue independently.
#[derive(Default)]
pub(crate) struct Links(HashMap<String, oneshot::Receiver<()>>);
impl Links {
    pub(crate) fn open(&mut self, app: &AppState, key: &str, local: &str) -> SpaceHandle {
        if !remote(app, key) {
            return get_or_spawn(app, key, local);
        }
        self.0.retain(|_, rx| matches!(rx.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
        let (done, wait) = oneshot::channel();
        let previous = self.0.insert(key.into(), wait);
        participate(app.clone(), key.into(), local.into(), previous, done)
    }
}

fn participate(
    app: AppState,
    key: String,
    local: String,
    previous: Option<oneshot::Receiver<()>>,
    done: oneshot::Sender<()>,
) -> SpaceHandle {
    let (tx, mut rx) = mpsc::channel(CAPACITY);
    tokio::spawn(async move {
        if let Some(previous) = previous {
            let _ = previous.await;
        }
        let Some(first @ SpaceCmd::Join { .. }) = rx.recv().await else { return };
        let SpaceCmd::Join { ref session, ref attempts, .. } = first else { return };
        let mut link = Link {
            session: session.clone(),
            membership: Arc::downgrade(&attempts.0),
            pending: HashMap::new(),
            cancels: Default::default(),
            leaving: false,
            successor: Some(done),
        };
        let action = link.command(first, &key, &local);
        let _ = link.run(&app, &key, &local, action, &mut rx).await;
        rx.close();
        while let Some(cmd) = rx.recv().await {
            link.command(cmd, &key, &local);
        }
        for (id, reply) in &link.pending {
            if !matches!(reply, Pending::Leave { silent: true }) {
                link.session.push(wire::answer_error(*id, "Space connection closed"));
            }
        }
        if !link.leaving && link.membership.upgrade().is_some_and(|m| m.lock().handle.is_some()) {
            link.session.push(wire::sub(pb::sub_message::Message::SpaceDestroyedMessage(pb::SpaceDestroyedMessage {
                space_name: local,
            })));
        }
    });
    tx
}

enum Pending {
    Join,
    Leave { silent: bool },
    State(tokio::task::AbortHandle),
}

struct Link {
    session: Arc<dyn Recipient>,
    membership: std::sync::Weak<Mutex<Membership>>,
    pending: HashMap<i32, Pending>,
    cancels: tokio::task::JoinSet<Option<i32>>,
    leaving: bool,
    successor: Option<oneshot::Sender<()>>,
}

impl Link {
    fn command(&mut self, cmd: SpaceCmd, key: &str, local: &str) -> Action {
        match cmd {
            SpaceCmd::Join { user, filter, properties_to_sync, query_id, .. } => {
                self.pending.insert(query_id, Pending::Join);
                commands::join(key, local, user, filter, properties_to_sync, query_id)
            }
            SpaceCmd::Leave { query_id, .. } => {
                self.leaving = true;
                let id = query_id.unwrap_or_else(|| (i32::MIN..).find(|id| !self.pending.contains_key(id)).unwrap());
                self.pending.insert(id, Pending::Leave { silent: query_id.is_none() });
                Action::Leave(pb::ReplicaLeave { query_id: Some(id) })
            }
            SpaceCmd::StateQuery { query_id, cancelled, query, .. } => {
                let abort = self.cancels.spawn(async move { cancelled.await.ok().map(|_| query_id) });
                self.pending.insert(query_id, Pending::State(abort));
                Action::State(pb::ReplicaQuery { query_id, state: Some(pb::SpaceStateQuery { query }) })
            }
            SpaceCmd::CancelJoin(id) => Action::Cancel(id),
            update => commands::encode(update),
        }
    }

    fn deliver(&mut self, frame: Payload) -> Option<()> {
        let frame = match frame {
            Payload::Direct(bytes) => {
                let message = pb::ServerToClientMessage::decode(bytes.clone()).ok()?.message?;
                if let pb::server_to_client_message::Message::AnswerMessage(answer) = message {
                    match self.pending.remove(&answer.id) {
                        Some(Pending::State(cancel)) => cancel.abort(),
                        Some(Pending::Leave { silent }) => {
                            if !silent {
                                self.session.push(Frame::Direct(bytes));
                            }
                            // The owner has removed this membership. Late recording replies
                            // can drain on the old stream while the next participation starts.
                            if matches!(answer.answer, Some(pb::answer_message::Answer::LeaveSpaceAnswer(_)))
                                && let Some(successor) = self.successor.take()
                            {
                                let _ = successor.send(());
                            }
                            return Some(());
                        }
                        Some(Pending::Join) => {
                            if let Some(lease) = self.membership.upgrade() {
                                let mut m = lease.lock();
                                if let Some(join) = m.queries.get_mut(&answer.id) {
                                    if matches!(answer.answer, Some(pb::answer_message::Answer::JoinSpaceAnswer(_))) {
                                        *join = Some(Instant::now());
                                    } else {
                                        m.queries.remove(&answer.id);
                                        if m.queries.is_empty() {
                                            m.handle = None;
                                        }
                                    }
                                }
                            }
                        }
                        None => {}
                    }
                }
                Frame::Direct(bytes)
            }
            Payload::BatchEntry(bytes) => {
                let batch = pb::BatchMessage::decode(bytes.clone()).ok()?;
                if matches!(batch.payload.first()?.message, Some(pb::sub_message::Message::SpaceDestroyedMessage(_))) {
                    self.leaving = true;
                }
                let (kind, cue) = wire::sub_metadata(batch.payload.first()?.message.as_ref()?);
                Frame::Sub(Sub::new(bytes, kind, cue))
            }
        };
        self.session.push(frame);
        Some(())
    }

    async fn run(
        &mut self,
        app: &AppState,
        key: &str,
        local: &str,
        first: Action,
        rx: &mut mpsc::Receiver<SpaceCmd>,
    ) -> Option<()> {
        let mut client = grpc::space_client(app, key).await.ok()?;
        let (tx, input) = mpsc::channel(CAPACITY);
        let send = |action| tx.try_send(pb::ReplicaCommand { action: Some(action) }).ok();
        send(first)?;
        let mut output = tokio::time::timeout(Duration::from_secs(5), client.participate(ReceiverStream::new(input)))
            .await
            .ok()?
            .ok()?
            .into_inner();
        let mut closing = None;
        loop {
            tokio::select! {
                _=async {tokio::time::sleep_until(closing.unwrap()).await},if closing.is_some()=>return None,
                cmd=rx.recv(),if !self.leaving=>{
                    let action=self.command(cmd?,key,local);
                    send(action)?;
                }
                result=self.cancels.join_next(), if !self.cancels.is_empty()=>if let Some(Ok(Some(id)))=result {send(Action::Cancel(id))?;},
                frame=output.message()=>self.deliver(frame.ok()??.frame?)?,
            }
            if self.leaving {
                closing.get_or_insert_with(|| tokio::time::Instant::now() + Duration::from_secs(60));
            }
            if self.leaving && self.pending.is_empty() {
                return Some(());
            }
        }
    }
}
