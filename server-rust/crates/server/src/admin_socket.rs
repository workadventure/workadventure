//! `/ws/admin/rooms` (ADMIN_SOCKETS_TOKEN): the admin back-office's browser watches rooms and bans people.
//! Messages are JSON: `{event: "listen", roomIds, jwt}` and `{event: "banned", world, message: {userUuid,
//! message}, jwt}` in; `MemberJoin`, `MemberLeave` and `Error` out. The JWT, signed with ADMIN_SOCKETS_TOKEN,
//! lists the rooms it may watch (`authorizedRoomIds`).

pub(crate) mod replica;
use crate::moderation_peers::routing::grpc;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::time::timeout;

use crate::AppState;
use crate::jwt;
use crate::room_actor::{self, RoomCmd, RoomHandle};

const DRAIN_TIMEOUT: Duration = Duration::from_secs(10);
type QueuedEvent = (String, OwnedSemaphorePermit);

/// All rooms watched by one connection share both limits. The permit travels
/// with the frame until the socket sends it or the queue is dropped.
#[derive(Clone)]
pub struct AdminListener {
    tx: mpsc::Sender<QueuedEvent>,
    immediate: Arc<Semaphore>,
    bytes: Arc<Semaphore>,
    overflow: watch::Sender<()>,
}

impl AdminListener {
    fn channel(limit: usize) -> (Self, mpsc::Receiver<QueuedEvent>, watch::Receiver<()>) {
        let (tx, events) = mpsc::channel(1000);
        let (overflow, overflowed) = watch::channel(());
        (
            Self { tx, immediate: Arc::new(Semaphore::new(1)), bytes: Arc::new(Semaphore::new(limit)), overflow },
            events,
            overflowed,
        )
    }

    pub(crate) fn is_other_active_socket(&self, other: &Self) -> bool {
        !self.tx.is_closed() && !self.tx.same_channel(&other.tx)
    }

    pub(crate) fn send(&self, event: String) -> bool {
        // The first frame can go straight to the writer, even with a small queue limit.
        let permit = self.immediate.clone().try_acquire_owned().ok().or_else(|| {
            let size = u32::try_from(event.len()).ok()?;
            self.bytes.clone().try_acquire_many_owned(size).ok()
        });
        if let Some(permit) = permit {
            match self.tx.try_send((event, permit)) {
                Ok(()) => return true,
                Err(mpsc::error::TrySendError::Closed(_)) => return false,
                Err(mpsc::error::TrySendError::Full(_)) => {}
            }
        }
        self.overflow.send_replace(());
        false
    }
}

pub async fn ws_admin_rooms(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    if *state.shutdown.borrow() {
        return crate::observability::intentional_refusal(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    }
    let Some(secret) = state.config.raw.get("ADMIN_SOCKETS_TOKEN").filter(|v| !v.is_empty()).cloned() else {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    };
    ws.max_message_size(16 * 1024 * 1024).on_upgrade(move |socket| run(socket, state, secret))
}

async fn close(socket: &mut WebSocket, code: u16, error: &str, reason: &'static str) {
    let _ = timeout(DRAIN_TIMEOUT, async {
        let _ =
            socket.send(Message::Text(json!({"type": "Error", "data": {"message": error}}).to_string().into())).await;
        socket.send(Message::Close(Some(CloseFrame { code, reason: reason.into() }))).await
    })
    .await;
}

struct CloseError {
    code: u16,
    error: String,
    reason: &'static str,
}

#[derive(Deserialize)]
struct AdminCommand {
    jwt: String,
    #[serde(flatten)]
    action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "lowercase", rename_all_fields = "camelCase")]
enum Action {
    Listen { room_ids: Vec<String> },
    Banned { world: String, message: Ban },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ban {
    user_uuid: String,
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdminClaims {
    authorized_room_ids: Vec<String>,
}

#[derive(Clone, Copy)]
enum Failure {
    Lost,
    Overflow,
    Ban,
}

type Delivery = Result<(), Failure>;

/// The futures hold the watched rooms alive. Losing any stream requires a new snapshot.
#[derive(Default)]
struct Subscriptions {
    ids: HashSet<String>,
    remote: HashMap<usize, replica::Watch>,
    closed: FuturesUnordered<BoxFuture<'static, Failure>>,
    pending: FuturesUnordered<BoxFuture<'static, Delivery>>,
}

impl Subscriptions {
    // Keep the writer and room-loss monitoring responsive when one mailbox is full.
    // Finish one command across all rooms before reading the next command.
    fn dispatch(&mut self, room: RoomHandle, command: RoomCmd) {
        match room.try_send(command) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Closed(_)) => self.pending.push(Box::pin(async { Err(Failure::Lost) })),
            Err(mpsc::error::TrySendError::Full(command)) => {
                self.pending.push(Box::pin(async move {
                    timeout(DRAIN_TIMEOUT, room.send(command))
                        .await
                        .map_err(|_| Failure::Overflow)?
                        .map_err(|_| Failure::Lost)
                }));
            }
        }
    }

    fn local(&mut self, state: &AppState, listener: &AdminListener, id: String) {
        let room = room_actor::get_or_spawn(state, &id);
        self.dispatch(room.clone(), RoomCmd::AdminListen(listener.clone()));
        if self.ids.insert(id) {
            self.closed.push(Box::pin(async move {
                room.closed().await;
                Failure::Lost
            }));
        }
    }

    fn listen(&mut self, state: &AppState, listener: &AdminListener, ids: Vec<String>) {
        let mut seen = HashSet::new();
        let mut remote = HashMap::<usize, Vec<String>>::new();
        for id in ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(slot) = grpc::remote_slot(state, &id) {
                remote.entry(slot).or_default().push(id);
            } else {
                self.local(state, listener, id);
            }
        }
        for (slot, ids) in remote {
            let watch = self.remote.entry(slot).or_insert_with(|| {
                let (watch, closed) = replica::Watch::start(state.clone(), slot, listener.clone());
                self.closed.push(closed);
                watch
            });
            self.pending.push(watch.refresh(ids));
        }
    }

    fn ban(&mut self, state: &AppState, ids: Vec<String>, message: Ban) {
        let mut remote = HashMap::<usize, Vec<String>>::new();
        let mut local = Vec::new();
        for id in ids {
            if let Some(slot) = grpc::remote_slot(state, &id) {
                remote.entry(slot).or_default().push(id);
            } else {
                local.push(id);
            }
        }
        let app = state.clone();
        self.pending.push(Box::pin(async move {
            // Complete independent deliveries even if one mailbox is stalled.
            let local_calls = local.iter().filter_map(|id| {
                let room = app.rooms.get(id)?;
                let command =
                    RoomCmd::Kick { banned: true, uuid: message.user_uuid.clone(), reason: message.message.clone() };
                Some(async move { matches!(timeout(DRAIN_TIMEOUT, room.send(command)).await, Ok(Ok(()))) })
            });
            let routed = remote.into_iter().map(|(slot, ids)| replica::ban(&app, slot, ids, &message));
            let broadcast = async {
                if !local.is_empty() && app.config.moderation.is_some() && !grpc::enabled(&app) {
                    crate::moderation_peers::relay_ban(&app, &local, &message.user_uuid, &message.message, true).await;
                }
            };
            let (local, remote, ()) = tokio::join!(
                futures_util::future::join_all(local_calls),
                futures_util::future::join_all(routed),
                broadcast
            );
            if local.into_iter().chain(remote).all(|ok| ok) { Ok(()) } else { Err(Failure::Ban) }
        }));
    }
}

fn handle_incoming_message(
    incoming: Option<Result<Message, axum::Error>>,
    state: &AppState,
    secret: &str,
    listener: &AdminListener,
    rooms: &mut Subscriptions,
) -> ControlFlow<Option<CloseError>> {
    let text = match incoming {
        Some(Ok(Message::Text(t))) => t.to_string(),
        Some(Ok(Message::Binary(b))) => String::from_utf8_lossy(&b).into_owned(),
        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return ControlFlow::Break(None),
        Some(Ok(_)) => return ControlFlow::Continue(()),
    };
    let Ok(command) = serde_json::from_str::<AdminCommand>(&text) else {
        return ControlFlow::Break(Some(CloseError {
            code: 1007,
            error: "Invalid message received! The connection has been closed.".to_owned(),
            reason: "Invalid message received!",
        }));
    };
    let Some(claims) = jwt::open_unexpiring(secret, &command.jwt)
        .ok()
        .and_then(|value| serde_json::from_value::<AdminClaims>(value).ok())
    else {
        return ControlFlow::Break(Some(CloseError {
            code: 1008,
            error: "Admin socket access refused! The connection has been closed.".to_owned(),
            reason: "Access refused",
        }));
    };
    match command.action {
        Action::Listen { room_ids } => {
            let authorized: HashSet<_> = claims.authorized_room_ids.into_iter().collect();
            let refused: Vec<_> = room_ids.iter().filter(|id| !authorized.contains(*id)).collect();
            if !refused.is_empty() {
                return ControlFlow::Break(Some(CloseError {
                    code: 1008,
                    error: format!("Admin socket refused, listening of: {}", json!(refused)),
                    reason: "Access refused",
                }));
            }
            rooms.listen(state, listener, room_ids);
        }
        Action::Banned { world, message } => {
            let mut seen = HashSet::new();
            let ids: Vec<_> = claims
                .authorized_room_ids
                .into_iter()
                .filter(|id| id.split('/').nth(5) == Some(&world) && seen.insert(id.clone()))
                .collect();
            rooms.ban(state, ids, message);
        }
    }
    ControlFlow::Continue(())
}

async fn run(mut socket: WebSocket, state: AppState, secret: String) {
    let (listener, mut events, mut overflowed) = AdminListener::channel(state.config.admin_ws_max_backpressure_bytes);
    let mut rooms = Subscriptions::default();
    let failure = loop {
        tokio::select! {
            Some(delivered) = rooms.pending.next() => {
                if let Err(reason) = delivered { break reason; }
            }
            incoming = socket.recv(), if rooms.pending.is_empty() => {
                match handle_incoming_message(incoming, &state, &secret, &listener, &mut rooms) {
                    ControlFlow::Continue(()) => {}
                    ControlFlow::Break(Some(err)) => return close(&mut socket, err.code, &err.error, err.reason).await,
                    ControlFlow::Break(None) => return,
                }
            }
            Some((event, _permit)) = events.recv() => {
                match timeout(DRAIN_TIMEOUT, socket.send(Message::Text(event.into()))).await {
                    Ok(Ok(())) => {}
                    Ok(Err(_)) => return,
                    Err(_) => break Failure::Overflow,
                }
            }
            Some(reason) = rooms.closed.next() => break reason,
            _ = overflowed.changed() => break Failure::Overflow,
        }
    };
    match failure {
        Failure::Lost => {
            let frame = CloseFrame { code: 1011, reason: "Admin Connection lost to back server".into() };
            let _ = timeout(DRAIN_TIMEOUT, socket.send(Message::Close(Some(frame)))).await;
            return;
        }
        Failure::Ban => {
            return close(&mut socket, 1011, "Could not deliver the ban to all room owners.", "Ban delivery failed")
                .await;
        }
        Failure::Overflow => {}
    }
    close(
        &mut socket,
        1013,
        "Admin socket fell behind and missed room updates. The connection has been closed.",
        "Backpressure limit exceeded",
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overflowed_admin_snapshot_signals_that_the_socket_must_close() {
        let (listener, mut events, overflowed) = AdminListener::channel(4096);
        assert!(listener.send("first".into()));
        let _in_flight = events.try_recv().unwrap();
        for _ in 0..1000 {
            assert!(listener.send("x".into()));
        }
        assert!(!listener.send("snapshot member".into()));
        assert!(overflowed.has_changed().unwrap());
        assert_eq!(events.try_recv().unwrap().0, "x");
        assert_eq!(listener.bytes.available_permits(), 4096 - 999);
    }

    #[test]
    fn different_rooms_share_the_socket_byte_limit_until_delivery() {
        let (listener, mut events, overflowed) = AdminListener::channel(4);
        let other_room = listener.clone();
        assert!(listener.send("immediate".into()));
        let _in_flight = events.try_recv().unwrap();
        assert!(listener.send("é".into()));
        let pending = events.try_recv().unwrap();
        assert!(other_room.send("ab".into()));
        assert!(!listener.send("x".into()));
        assert!(overflowed.has_changed().unwrap());
        drop(pending);
        assert_eq!(other_room.bytes.available_permits(), 2);
        drop(events);
        assert_eq!(listener.bytes.available_permits(), 4);
        assert!(!listener.send("x".into()));
    }
}
