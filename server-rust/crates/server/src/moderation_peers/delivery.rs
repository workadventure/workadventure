use indexmap::IndexSet;
use std::borrow::Cow;
use std::collections::HashSet;

use super::*;
use crate::local_admin;
use futures_util::{StreamExt, future::join_all, stream::FuturesUnordered};

pub(crate) enum Targets {
    // Resolve aliases first. Each room gets one delivery per request on each replica.
    Exact(IndexSet<String>),
    Maps { origin: String, maps: HashSet<String> },
}

impl Targets {
    /// Whether this replica alone reaches every room, so that nothing is lost without a relay credential.
    fn stay_local(&self, app: &AppState) -> bool {
        match self {
            Self::Exact(rooms) => !rooms.iter().any(|room| routing::grpc::remote(app, room)),
            Self::Maps { maps, .. } => maps.is_empty() || routing::grpc::other_slots(app).next().is_none(),
        }
    }

    fn select(&self, live: impl FnOnce() -> Vec<String>) -> Cow<'_, IndexSet<String>> {
        match self {
            Self::Exact(rooms) => Cow::Borrowed(rooms),
            Self::Maps { origin, maps } => Cow::Owned(
                live()
                    .into_iter()
                    .filter(|url| {
                        local_admin::world_of(url).as_deref() == Some(origin.as_str())
                            && local_admin::wam_path(url).is_some_and(|key| maps.contains(&key))
                    })
                    .collect(),
            ),
        }
    }
}

#[derive(Clone, Copy)]
enum Action<'a> {
    Ban { uuid: &'a str, reason: &'a str, banned: bool },
    Message(&'a pb::SendUserMessage),
    Capacity,
}

impl Action<'_> {
    async fn send(self, mut client: RoomManagerClient<Channel>, room: &str, token: &MetadataValue<Ascii>) -> bool {
        let room_id = room.to_owned();
        match self {
            Self::Ban { uuid, reason, banned } => {
                client
                    .ban(authenticated(
                        BanMessage {
                            recipient_uuid: uuid.into(),
                            room_id,
                            message: reason.into(),
                            r#type: if banned { "banned" } else { "kicked" }.into(),
                        },
                        token,
                    ))
                    .await
            }
            Self::Message(m) => {
                client
                    .send_admin_message_to_room(authenticated(
                        pb::AdminRoomMessage {
                            room_id,
                            message: m.message.clone(),
                            r#type: m.r#type.clone(),
                            sender_name: m.sender_name.clone(),
                            sender_textures: m.sender_textures.clone(),
                            broadcast_to_world: m.broadcast_to_world,
                            join_url: m.join_url.clone(),
                        },
                        token,
                    ))
                    .await
            }
            Self::Capacity => {
                client
                    .send_world_full_warning_to_room(authenticated(
                        pb::WorldFullWarningToRoomMessage { room_id },
                        token,
                    ))
                    .await
            }
        }
        .is_ok()
    }
}

async fn relay(app: &AppState, targets: &Targets, action: Action<'_>) -> bool {
    let Some(settings) = &app.config.moderation else { return true };
    let credential = match action {
        Action::Ban { .. } => &settings.ban_token,
        Action::Message(_) | Action::Capacity => &settings.announcement_token,
    };
    let Some(token) = credential else { return targets.stay_local(app) };
    if match targets {
        Targets::Exact(rooms) => rooms.is_empty(),
        Targets::Maps { maps, .. } => maps.is_empty(),
    } {
        return true;
    }
    visit(app, settings, Coverage::Complete, |mut client| async move {
        let rooms = match targets {
            Targets::Exact(rooms) => Cow::Borrowed(rooms),
            Targets::Maps { .. } => {
                let mut request = authenticated((), &settings.token);
                request.metadata_mut().insert(ROOM_IDS_ONLY, MetadataValue::from_static("1"));
                let live = client.get_rooms(request).await.ok()?.into_inner();
                targets.select(|| live.room_description.into_iter().map(|r| r.room_id).collect())
            }
        };
        let mut calls = FuturesUnordered::new();
        let mut complete = true;
        for room in rooms.iter() {
            calls.push(action.send(client.clone(), room, token));
            if calls.len() == 16 {
                complete &= calls.next().await == Some(true);
            }
        }
        while let Some(ok) = calls.next().await {
            complete &= ok;
        }
        complete.then_some(())
    })
    .await
    .into_iter()
    .all(|result| result.is_some())
}

// Keep replies from responsive peers even if another peer reaches the deadline.
pub(super) async fn visit<T, F: Future<Output = Option<T>>>(
    app: &AppState,
    settings: &Settings,
    coverage: Coverage,
    call: impl Fn(RoomManagerClient<Channel>) -> F,
) -> Vec<Option<T>> {
    let limit = app.config.grpc_max_message_size;
    visit_channels(settings, coverage, |channel| {
        call(RoomManagerClient::new(channel).max_decoding_message_size(limit).max_encoding_message_size(limit))
    })
    .await
}

pub(super) async fn visit_channels<T, F: Future<Output = Option<T>>>(
    settings: &Settings,
    coverage: Coverage,
    call: impl Fn(Channel) -> F,
) -> Vec<Option<T>> {
    use tokio::time::{Instant, timeout_at};
    let deadline = Instant::now() + DEADLINE;
    let Ok(Some(endpoints)) = timeout_at(deadline, settings.endpoints(coverage)).await else { return vec![None] };
    let calls = endpoints.iter().map(|endpoint| async {
        timeout_at(deadline, async { call(endpoint.connect().await.ok()?).await }).await.ok().flatten()
    });
    let mut replies = join_all(calls).await;
    if settings.discovery.as_ref().is_some_and(|d| endpoints.len() + 1 < d.replicas) {
        replies.push(None);
    }
    replies
}

pub(crate) async fn relay_ban(app: &AppState, rooms: &[String], uuid: &str, reason: &str, banned: bool) {
    if !relay(app, &Targets::Exact(rooms.iter().cloned().collect()), Action::Ban { uuid, reason, banned }).await {
        tracing::warn!("Could not deliver a moderation action to all replicas");
    }
}

pub(crate) async fn announce(app: &AppState, targets: &Targets, message: Option<&pb::SendUserMessage>) -> bool {
    let rooms = targets.select(|| app.rooms.ready_keys());
    let local = crate::room_actor::announce_to_rooms(app, &rooms, || match message {
        Some(m) => RoomCmd::AdminMessage(m.clone()),
        None => RoomCmd::WorldFull,
    });
    let remote = relay(app, targets, message.map_or(Action::Capacity, Action::Message));
    tokio::join!(local, remote).1
}
