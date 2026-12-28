//! `/ws/admin/rooms` (ADMIN_SOCKETS_TOKEN): the admin back-office's browser watches rooms and bans people.
//! Messages are JSON: `{event: "listen", roomIds, jwt}` and `{event: "banned", world, message: {userUuid,
//! message}, jwt}` in; `MemberJoin`, `MemberLeave` and `Error` out. The JWT, signed with ADMIN_SOCKETS_TOKEN,
//! lists the rooms it may watch (`authorizedRoomIds`).

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;

use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::AppState;
use crate::jwt;
use crate::room_actor::{self, RoomCmd, RoomHandle};

pub async fn ws_admin_rooms(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    let Some(secret) = state.config.raw.get("ADMIN_SOCKETS_TOKEN").filter(|v| !v.is_empty()).cloned() else {
        return axum::http::StatusCode::NOT_FOUND.into_response();
    };
    ws.max_message_size(16 * 1024 * 1024).on_upgrade(move |socket| run(socket, state, secret))
}

async fn close(socket: &mut WebSocket, code: u16, error: &str, reason: &'static str) {
    let _ = socket.send(Message::Text(json!({"type": "Error", "data": {"message": error}}).to_string().into())).await;
    let _ = socket.send(Message::Close(Some(CloseFrame { code, reason: reason.into() }))).await;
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

async fn handle_incoming_message(
    incoming: Option<Result<Message, axum::Error>>,
    state: &AppState,
    secret: &str,
    tx: &mpsc::Sender<String>,
    overflow: &watch::Sender<()>,
    rooms: &mut HashMap<String, RoomHandle>,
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
            let mut seen = HashSet::new();
            for id in room_ids.iter().filter(|id| seen.insert(*id)) {
                let room = rooms.entry(id.clone()).or_insert_with(|| room_actor::get_or_spawn(state, id));
                let _ = room.send(RoomCmd::AdminListen { tx: tx.clone(), overflow: overflow.clone() }).await;
            }
        }
        Action::Banned { world, message } => {
            for id in claims.authorized_room_ids {
                if id.split('/').nth(5) == Some(&world)
                    && let Some(room) = state.rooms.get(&id)
                {
                    let _ = room
                        .send(RoomCmd::Kick {
                            banned: true,
                            uuid: message.user_uuid.clone(),
                            reason: message.message.clone(),
                        })
                        .await;
                }
            }
        }
    }
    ControlFlow::Continue(())
}

async fn run(mut socket: WebSocket, state: AppState, secret: String) {
    let (tx, mut events) = mpsc::channel::<String>(1000);
    let (overflow, mut overflowed) = watch::channel(());
    // The rooms watched, kept alive while the socket is.
    let mut rooms = HashMap::new();
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match handle_incoming_message(incoming, &state, &secret, &tx, &overflow, &mut rooms).await {
                    ControlFlow::Continue(()) => {}
                    ControlFlow::Break(Some(err)) => return close(&mut socket, err.code, &err.error, err.reason).await,
                    ControlFlow::Break(None) => return,
                }
            }
            Some(event) = events.recv() => {
                if socket.send(Message::Text(event.into())).await.is_err() {
                    return;
                }
            }
            _ = overflowed.changed() => {
                return close(
                    &mut socket,
                    1013,
                    "Admin socket fell behind and missed room updates. The connection has been closed.",
                    "Admin socket fell behind",
                )
                .await;
            }
        }
    }
}
