//! A socket keeps one bidirectional stream per remote owner. Its lifetime is
//! tied to the socket's select loop, including while the rooms are idle.
use super::*;
use futures_util::stream::{self, BoxStream};
use tokio::sync::Notify;
use tonic::codegen::tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status, Streaming};
use wa_proto::replica::{
    WatchReply, WatchRooms,
    admin_replica_server::{AdminReplica, AdminReplicaServer},
    watch_reply::Item,
};

pub(crate) struct Owner(AppState);

pub(crate) fn service(state: AppState) -> AdminReplicaServer<Owner> {
    let limit = state.config.grpc_max_message_size;
    AdminReplicaServer::new(Owner(state)).max_decoding_message_size(limit).max_encoding_message_size(limit)
}

struct Feed {
    state: AppState,
    commands: Streaming<WatchRooms>,
    listener: AdminListener,
    events: mpsc::Receiver<QueuedEvent>,
    overflow: watch::Receiver<()>,
    rooms: Subscriptions,
    accepting: bool,
}

#[tonic::async_trait]
impl AdminReplica for Owner {
    type WatchStream = BoxStream<'static, Result<WatchReply, Status>>;
    async fn watch(&self, request: Request<Streaming<WatchRooms>>) -> Result<Response<Self::WatchStream>, Status> {
        grpc::authenticate(&self.0, &request)?;
        let (listener, events, overflow) = AdminListener::channel(self.0.config.admin_ws_max_backpressure_bytes);
        let feed = Feed {
            state: self.0.clone(),
            commands: request.into_inner(),
            listener,
            events,
            overflow,
            rooms: Subscriptions::default(),
            accepting: false,
        };
        Ok(Response::new(grpc::until_shutdown(&self.0, stream::try_unfold(feed, Feed::next))))
    }
}

impl Feed {
    async fn next(mut self) -> Result<Option<(WatchReply, Self)>, Status> {
        let full = || Status::resource_exhausted("Admin snapshot overflow");
        let lost = || Status::unavailable("Watched room closed");
        let item = loop {
            if self.accepting && self.rooms.pending.is_empty() {
                self.accepting = false;
                break Item::Accepted(());
            }
            tokio::select! {
                _ = self.overflow.changed() => return Err(full()),
                Some(_) = self.rooms.closed.next() => return Err(lost()),
                Some(result) = self.rooms.pending.next() => {
                    result.map_err(|why| match why {
                        Failure::Overflow => full(),
                        _ => lost(),
                    })?;
                }
                Some((event, _permit)) = self.events.recv() => break Item::EventJson(event),
                command = self.commands.message(), if !self.accepting => {
                    let Some(command) = command? else { return Ok(None) };
                    if command.room_ids.iter().any(|id| grpc::remote(&self.state, id)) {
                        return Err(Status::unavailable("Wrong room owner"));
                    }
                    for id in command.room_ids {
                        self.rooms.local(&self.state, &self.listener, id);
                    }
                    self.accepting = true;
                }
            }
        };
        Ok(Some((WatchReply { item: Some(item) }, self)))
    }
}

pub(super) struct Watch {
    commands: mpsc::Sender<WatchRooms>,
    accepted: Arc<Notify>,
}

impl Watch {
    pub(super) fn start(state: AppState, slot: usize, listener: AdminListener) -> (Self, BoxFuture<'static, Failure>) {
        let (commands, input) = mpsc::channel(1);
        let accepted = Arc::new(Notify::new());
        let watch = Self { commands, accepted: accepted.clone() };
        let monitor = async move {
            let Ok(mut client) = grpc::admin_peer(&state, slot).await else { return Failure::Lost };
            let Ok(response) = client.watch(ReceiverStream::new(input)).await else { return Failure::Lost };
            let mut output = response.into_inner();
            loop {
                match output.message().await {
                    Ok(Some(WatchReply { item: Some(Item::EventJson(event)) })) => {
                        if !listener.send(event) {
                            return Failure::Overflow;
                        }
                    }
                    Ok(Some(WatchReply { item: Some(Item::Accepted(())) })) => accepted.notify_one(),
                    Err(e) if e.code() == tonic::Code::ResourceExhausted => return Failure::Overflow,
                    _ => return Failure::Lost,
                }
            }
        };
        (watch, Box::pin(monitor))
    }

    // The socket reads the next command only after every owner has queued
    // this command. At most one acknowledgment is outstanding per owner.
    pub(super) fn refresh(&self, room_ids: Vec<String>) -> BoxFuture<'static, Delivery> {
        let accepted = self.accepted.clone();
        let result = self.commands.try_send(WatchRooms { room_ids });
        Box::pin(async move {
            result.map_err(|_| Failure::Lost)?;
            timeout(DRAIN_TIMEOUT, accepted.notified()).await.map_err(|_| Failure::Lost)
        })
    }
}

pub(super) async fn ban(state: &AppState, slot: usize, ids: Vec<String>, message: &Ban) -> bool {
    let deliver = async {
        let Ok(client) = grpc::ban_peer(state, slot).await else { return false };
        let calls = stream::iter(ids)
            .map(move |room_id| {
                let mut client = client.clone();
                let request = wa_proto::messages::BanMessage {
                    room_id,
                    recipient_uuid: message.user_uuid.clone(),
                    message: message.message.clone(),
                    r#type: "banned".into(),
                };
                async move { client.ban(request).await.is_ok() }
            })
            .buffer_unordered(16);
        calls.fold(true, |complete, ok| async move { complete && ok }).await
    };
    timeout(DRAIN_TIMEOUT, deliver).await.unwrap_or(false)
}
