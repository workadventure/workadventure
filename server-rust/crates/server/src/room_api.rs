//! The Room API (gRPC, ROOM_API_PORT): variables and events of a room for trusted callers (RoomApiServer +
//! the back's handlers). Every call carries `X-API-Key`: without an admin it must be ROOM_API_SECRET_KEY and the
//! room must be under FRONT_URL; with ADMIN_API_URL, the admin authorizes the key for that room.
//!
//! Reading or writing a variable, or listening, brings the room up (getOrCreateRoom); an event to a room
//! nobody is in goes nowhere. A listening stream keeps its room alive.

use std::pin::Pin;

use std::task::{Context, Poll};
use tokio::sync::mpsc;
use tonic::codegen::tokio_stream::{Stream, StreamExt};
use tonic::{Request, Response, Status};
use wa_proto::room_api as api;
use wa_proto::room_api::room_api_server::{RoomApi, RoomApiServer};

use crate::AppState;
use crate::moderation_peers::routing::grpc;
use crate::room_actor::{self, ListenerItem, ListenerSender, RoomApiCmd, RoomCmd, RoomHandle};
use crate::wire;

pub fn enabled(state: &AppState) -> bool {
    ["ADMIN_API_URL", "ROOM_API_SECRET_KEY"].iter().any(|k| state.config.raw.get(*k).is_some_and(|v| !v.is_empty()))
}

pub fn routes(state: &AppState) -> Option<axum::Router> {
    enabled(state).then(|| tonic::service::Routes::new(service(state.clone())).into_axum_router())
}

pub fn service(state: AppState) -> RoomApiServer<Api> {
    build_service(state, false)
}

pub(crate) fn private_service(state: AppState) -> RoomApiServer<Api> {
    build_service(state, true)
}

fn build_service(state: AppState, private: bool) -> RoomApiServer<Api> {
    let limit = state.config.grpc_max_message_size;
    RoomApiServer::new(Api { state, private }).max_decoding_message_size(limit).max_encoding_message_size(limit)
}

pub struct Api {
    private: bool,
    state: AppState,
}

fn room_under_front(front: &str, room: &str) -> bool {
    if matches!(front, "" | "/") {
        return true;
    }

    // Path-only deployments have no configured origin. Resolve both paths against
    // the same base for URL normalization without admitting an absolute room URL.
    let (front, room) = if front.starts_with('/') {
        if !room.starts_with('/') {
            return false;
        }
        let base = reqwest::Url::parse("https://local.invalid/").expect("valid base URL");
        (base.join(front), base.join(room))
    } else {
        (reqwest::Url::parse(front), reqwest::Url::parse(room))
    };
    let (Ok(front), Ok(room)) = (front, room) else {
        return false;
    };
    let prefix = front.path().strip_suffix('/').unwrap_or(front.path());
    front.origin() == room.origin()
        && room.path().strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Api {
    async fn route<T>(&self, request: &Request<T>, room: &str) -> Result<Option<grpc::Relay>, Status> {
        if self.private {
            grpc::accept(&self.state, request, room)?;
            return Ok(None);
        }
        let deadline = grpc::deadline(request);
        self.authorize(request, room).await?;
        let client = grpc::within(deadline, grpc::owner_client(&self.state, room)).await?;
        Ok(client.map(|client| grpc::Relay { client, deadline }))
    }

    /// AuthenticationGuard.
    async fn authorize<T>(&self, request: &Request<T>, room: &str) -> Result<(), Status> {
        let Some(key) = request.metadata().get("x-api-key").and_then(|v| v.to_str().ok()).filter(|k| !k.is_empty())
        else {
            return Err(Status::unauthenticated("X-API-Key metadata not defined!"));
        };
        if let Some(admin) = &self.state.admin {
            return admin.room_api_authorize(key, room).await;
        }
        let config = &self.state.config;
        if config.raw.get("ROOM_API_SECRET_KEY").map(String::as_str) != Some(key) {
            return Err(Status::unauthenticated("Wrong API key"));
        }
        if !room_under_front(&config.front_url, room) {
            return Err(Status::permission_denied("You cannot interact with this room!"));
        }
        Ok(())
    }

    async fn subscribe<T>(
        &self,
        room: &str,
        name: String,
        command: impl FnOnce(String, ListenerSender<T>) -> RoomApiCmd,
    ) -> Result<Subscription<T>, Status> {
        let room = room_actor::get_or_spawn(&self.state, room);
        let (tx, rx) = mpsc::channel(LISTENER_CAPACITY + 1);
        room.send(RoomCmd::Api(command(name.clone(), tx)))
            .await
            .map_err(|_| Status::unavailable("The room is closing"))?;
        Ok(Subscription { room, name, rx })
    }

    async fn ask<T>(
        &self,
        room: &str,
        cmd: impl FnOnce(&RoomHandle, tokio::sync::oneshot::Sender<T>) -> RoomApiCmd,
    ) -> Result<T, Status> {
        Self::ask_room(room_actor::get_or_spawn(&self.state, room), cmd).await
    }

    async fn ask_room<T>(
        handle: RoomHandle,
        cmd: impl FnOnce(&RoomHandle, tokio::sync::oneshot::Sender<T>) -> RoomApiCmd,
    ) -> Result<T, Status> {
        let (reply, answer) = tokio::sync::oneshot::channel();
        handle.send(RoomCmd::Api(cmd(&handle, reply))).await.map_err(|_| Status::unavailable("The room is closing"))?;
        answer.await.map_err(|_| Status::internal("The room did not answer"))
    }
}

const LISTENER_CAPACITY: usize = 64;

/// The handle keeps the room alive until the gRPC client cancels or finishes.
struct Subscription<T> {
    room: RoomHandle,
    name: String,
    rx: mpsc::Receiver<ListenerItem<T>>,
}

impl<T> Stream for Subscription<T> {
    type Item = Result<T, Status>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx).map(|item| {
            item.map(|item| match item {
                ListenerItem::Update(value) => Ok(value),
                ListenerItem::Overflow => Err(Status::resource_exhausted("Room API listener queue full")),
                ListenerItem::Unavailable(reason) => Err(Status::unknown(reason)),
            })
        })
    }
}

impl<T> Drop for Subscription<T> {
    fn drop(&mut self) {
        self.rx.close();
        let cmd = RoomCmd::Api(RoomApiCmd::PruneListeners { name: std::mem::take(&mut self.name) });
        if let Err(mpsc::error::TrySendError::Full(cmd)) = self.room.try_send(cmd)
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let room = self.room.clone();
            runtime.spawn(async move {
                let _ = room.send(cmd).await;
            });
        }
    }
}

type Streamed<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>;

fn variable_value(raw: &str) -> Result<prost_types::Value, Status> {
    // Deletion uses an empty string. JSON null has its own protobuf kind.
    if raw.is_empty() {
        return Ok(Default::default());
    }
    let json = serde_json::from_str(raw).map_err(|_| Status::data_loss("Invalid room variable JSON"))?;
    Ok(wire::json_to(&json))
}

#[tonic::async_trait]
impl RoomApi for Api {
    async fn read_variable(
        &self,
        request: Request<api::VariableRequest>,
    ) -> Result<Response<prost_types::Value>, Status> {
        if let Some(mut owner) = self.route(&request, &request.get_ref().room).await? {
            let request = owner.request(request);
            return grpc::within(owner.deadline, owner.client.read_variable(request)).await;
        }
        let r = request.into_inner();
        let value = self
            .ask(&r.room, |_, reply| RoomApiCmd::Read { name: r.name.clone(), reply })
            .await?
            .map_err(Status::unknown)?;
        Ok(Response::new(variable_value(value.as_deref().unwrap_or_default())?))
    }

    type listenVariableStream = Streamed<prost_types::Value>;

    async fn listen_variable(
        &self,
        request: Request<api::VariableRequest>,
    ) -> Result<Response<Self::listenVariableStream>, Status> {
        if let Some(mut owner) = self.route(&request, &request.get_ref().room).await? {
            let request = owner.request(request);
            let response = grpc::within(owner.deadline, owner.client.listen_variable(request)).await?;
            return Ok(response.map(|stream| grpc::until_shutdown(&self.state, stream)));
        }
        let r = request.into_inner();
        let subscription = self.subscribe(&r.room, r.name, |name, tx| RoomApiCmd::ListenVariable { name, tx }).await?;
        let stream = subscription.map(|item| item.and_then(|value| variable_value(&value)));
        Ok(Response::new(grpc::until_shutdown(&self.state, stream)))
    }

    async fn save_variable(&self, request: Request<api::SaveVariableRequest>) -> Result<Response<()>, Status> {
        if let Some(mut owner) = self.route(&request, &request.get_ref().room).await? {
            let request = owner.request(request);
            return grpc::within(owner.deadline, owner.client.save_variable(request)).await;
        }
        let r = request.into_inner();
        // JSON.stringify(value): an unset Value is `undefined`, stored as nothing.
        let value = r.value.as_ref().and_then(wire::defined_json).map(|v| v.to_string()).unwrap_or_default();
        self.ask(&r.room, |room, reply| RoomApiCmd::Save { room: room.clone(), name: r.name.clone(), value, reply })
            .await?
            // grpc-js forwards the back's ordinary VariableError as UNKNOWN.
            .map_err(Status::unknown)?;
        Ok(Response::new(()))
    }

    async fn broadcast_event(&self, request: Request<api::DispatchEventRequest>) -> Result<Response<()>, Status> {
        if let Some(mut owner) = self.route(&request, &request.get_ref().room).await? {
            let request = owner.request(request);
            return grpc::within(owner.deadline, owner.client.broadcast_event(request)).await;
        }
        let r = request.into_inner();
        // Nobody there: nothing to do, the room is not brought up for it.
        if let Some(room) = self.state.rooms.get(&r.room) {
            Self::ask_room(room, |_, reply| RoomApiCmd::Broadcast {
                name: r.name,
                data: r.data,
                targets: r.target_user_ids,
                reply,
            })
            .await?;
        }
        Ok(Response::new(()))
    }

    type listenToEventStream = Streamed<api::EventResponse>;

    async fn listen_to_event(
        &self,
        request: Request<api::EventRequest>,
    ) -> Result<Response<Self::listenToEventStream>, Status> {
        if let Some(mut owner) = self.route(&request, &request.get_ref().room).await? {
            let request = owner.request(request);
            let response = grpc::within(owner.deadline, owner.client.listen_to_event(request)).await?;
            return Ok(response.map(|stream| grpc::until_shutdown(&self.state, stream)));
        }
        let r = request.into_inner();
        let subscription = self.subscribe(&r.room, r.name, |name, tx| RoomApiCmd::ListenEvent { name, tx }).await?;
        let stream = subscription.map(|item| item.map(|(data, sender_id)| api::EventResponse { data, sender_id }));
        Ok(Response::new(grpc::until_shutdown(&self.state, stream)))
    }
}

#[cfg(test)]
mod tests;
