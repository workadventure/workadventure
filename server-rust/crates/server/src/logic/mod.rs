//! What a session does with the client messages (IoSocketController's message handler), one at a time and in
//! order. Room and space work is sent to their owner tasks; nothing here waits for them to answer.

use std::collections::HashMap;

use wa_core::geometry::Viewport;
use wa_core::room::JoinRequest;
use wa_core::space::{DetailsUpdate, FilterType, SpaceUser};
use wa_core::user::{Availability, AvatarTextures, DetailsChange, PlayerVariable, Profile, Texture};
use wa_proto::messages as pb;

use crate::AppState;
use crate::avatar::{self, AvatarRequest, AvatarResult, AvatarSlot};
use crate::local_admin;
use crate::metrics::METRICS;
use crate::move_limiter::{MoveState, MoveVerdict, MovingTransition};
use crate::room_actor::{self, PlayerVariableScope, RoomCmd, RoomHandle, Social};
use crate::session::SessionParts;
use crate::space_actor::{self, JoinAttempts, SpaceCmd};
use crate::wire;

mod analytics;
mod bbb;
mod chat;
mod meetings;
mod moderation;
mod queries;
mod spaces;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoomMembership {
    Connected,
    Joining,
    Joined,
}

struct Logic {
    parts_session: std::sync::Arc<crate::session::Session>,
    app: AppState,
    room: RoomHandle,
    membership: RoomMembership,
    name: String,
    availability: Availability,
    show_voice_indicator: bool,
    matrix_chat_id: Option<String>,
    // A presence update changes snapshots, never the account used for Matrix actions.
    display_chat_id: Option<String>,
    textures: Vec<Texture>,
    avatar: AvatarSlot,
    chat_areas: Option<chat::AreaQueue>,
    /// Joined spaces, by the name the front uses.
    spaces: HashMap<String, JoinAttempts>,
    space_links: space_actor::relay::Links,
    query_tasks: queries::QueryTasks,
    moves: MoveState,
    /// Open analytics intervals; None once the server stopped (they were ended then).
    timed: Option<crate::analytics::Timed>,
}

pub async fn run(parts: SessionParts, app: AppState) {
    let SessionParts { session, mut inbox, mut ended } = parts;
    let mut producer =
        app.analytics.as_ref().filter(|_| session.info.analytics_enabled).and_then(|a| a.session_producer());
    let mut shutdown = app.shutdown.subscribe();
    if *shutdown.borrow() {
        session.end();
        return;
    }
    if let Some(cid) = &session.info.connection_id
        && let Some(previous) = app.sessions.insert(cid.clone(), session.clone())
    {
        previous.displace().await;
    }
    // Like the back on connect: the room (and its map) exists from now on, and says it is ready.
    let room = room_actor::get_or_spawn(&app, &session.info.room_id);
    let _ = room.send(RoomCmd::Connect { session: session.clone() }).await;
    let mut logic = Logic {
        matrix_chat_id: session.info.chat_id.clone(),
        display_chat_id: None,
        textures: session.info.initial_textures.clone(),
        avatar: AvatarSlot::default(),
        chat_areas: None,
        parts_session: session.clone(),
        app: app.clone(),
        room,
        membership: RoomMembership::Connected,
        name: String::new(),
        availability: Availability::ONLINE,
        show_voice_indicator: false,
        spaces: HashMap::new(),
        space_links: Default::default(),
        query_tasks: queries::QueryTasks::default(),
        moves: MoveState::new(),
        timed: Some(Default::default()),
    };
    loop {
        tokio::select! {
            // Reap completed work before a busy inbox can starve its task limit.
            biased;
            Ok(()) = shutdown.changed(), if logic.timed.is_some() => {
                logic.end_intervals("pusher_shutdown");
                producer.take();
            }
            _ = logic.room.closed() => {
                session.end();
                break;
            }
            _ = session.joined.notified(), if logic.membership == RoomMembership::Joining => {
                logic.membership = RoomMembership::Joined;
                if producer.is_some() {
                    logic.analytics_connected();
                }
            }
            _ = logic.query_tasks.reap(), if !logic.query_tasks.is_empty() => {}
            result = logic.avatar.settled(), if logic.avatar.is_pending() => {
                if let Some(result) = result {
                    logic.finish_avatar(result).await;
                }
            }
            // Leave pipelined frames in the bounded inbox until the room has assigned the user ID.
            message = inbox.recv(), if logic.membership != RoomMembership::Joining => match message {
                Some(m) => logic.handle(m).await,
                None => break,
            },
            _ = ended.changed() => break,
        }
    }
    logic.end_intervals("socket_closed");
    drop(producer);
    logic.cleanup().await;
    if let Some(cid) = &session.info.connection_id {
        app.sessions.remove_if(cid, |_, s| std::sync::Arc::ptr_eq(s, &session));
    }
}

impl Logic {
    fn world_key(&self, local: &str) -> String {
        format!("{}.{}", self.parts_session.info.world, local)
    }

    async fn social(&self, act: Social) {
        self.to_room(RoomCmd::Social { session: self.parts_session.clone(), act }).await;
    }

    async fn to_room(&self, cmd: RoomCmd) {
        let _ = self.room.send(cmd).await;
    }

    async fn publish_details(&self, room: RoomCmd, id: Option<String>, update: DetailsUpdate) {
        let Some(id) = id.filter(|_| update != DetailsUpdate::default()) else {
            return self.to_room(room).await;
        };
        let spaces = self.spaces.values().filter_map(JoinAttempts::handle);
        self.publish(room, spaces, || SpaceCmd::Details { id: id.clone(), update: update.clone() }).await;
    }

    // Queue independently, then wait for every destination to preserve session order.
    async fn publish(
        &self,
        room: RoomCmd,
        spaces: impl Iterator<Item = space_actor::SpaceHandle>,
        command: impl Fn() -> SpaceCmd,
    ) {
        let sends = spaces.map(|space| {
            let command = &command;
            async move {
                if let Ok(slot) = space.reserve().await {
                    slot.send(command());
                }
            }
        });
        tokio::join!(self.to_room(room), futures_util::future::join_all(sends));
    }

    async fn to_space(&self, local: &str, cmd: SpaceCmd) {
        if let Some(space) = self.spaces.get(local).and_then(JoinAttempts::handle) {
            let _ = space.send(cmd).await;
        }
    }

    fn begin_avatar(&mut self, request: AvatarRequest) {
        if let Some(previous) = self.avatar.cancel() {
            self.avatar_ack(&previous, None);
        }
        let request_id = request.request_id;
        let Some(texture_ids) = request.texture_ids else {
            self.avatar_ack(&request_id, None);
            return;
        };
        if self.parts_session.is_ended() {
            return;
        }
        if self.membership != RoomMembership::Joined {
            self.avatar_ack(&request_id, None);
            return;
        }
        let app = self.app.clone();
        let info = &self.parts_session.info;
        let room_id = info.room_id.clone();
        let identifier = info.catalog_identifier.as_ref().unwrap_or(&info.user_uuid).clone();
        self.avatar
            .start(request_id, async move { avatar::resolve_for(&app, &room_id, &identifier, &texture_ids).await });
    }

    async fn finish_avatar(&mut self, result: AvatarResult) {
        let session = self.parts_session.clone();
        if session.is_ended() {
            return;
        }
        let Some(user) = session.user_id() else {
            self.avatar_ack(&result.request_id, None);
            return;
        };
        let Ok(textures) = result.textures else {
            self.avatar_ack(&result.request_id, None);
            return;
        };
        self.textures = textures.to_vec();
        let update = DetailsUpdate { textures: Some(textures.clone()), ..DetailsUpdate::default() };
        self.publish_details(RoomCmd::Avatar { user, textures: textures.clone() }, session.space_user_id(), update)
            .await;
        self.avatar_ack(&result.request_id, Some(&textures));
    }

    fn avatar_ack(&self, request_id: &str, textures: Option<&AvatarTextures>) {
        let mut value = serde_json::Map::new();
        value.insert("requestId".into(), serde_json::Value::String(request_id.to_owned()));
        if let Some(textures) = textures {
            value.insert(
                "textures".into(),
                serde_json::to_value(textures.as_slice()).expect("textures serialize to JSON"),
            );
        }
        let change = DetailsChange {
            variable: Some(PlayerVariable {
                name: avatar::ACK_VARIABLE.to_owned(),
                value: serde_json::Value::Object(value).to_string(),
                public: false,
                persist: false,
                ttl: None,
                scope: 0,
            }),
            ..DetailsChange::default()
        };
        let update = pb::PlayerDetailsUpdatedMessage {
            user_id: self.parts_session.user_id().unwrap_or_default(),
            details: Some(wire::details_to(&change)),
        };
        self.parts_session.push(wire::sub(pb::sub_message::Message::PlayerDetailsUpdatedMessage(update)));
    }

    fn space_user(&self, id: String) -> SpaceUser {
        let info = &self.parts_session.info;
        SpaceUser {
            space_user_id: id,
            name: self.name.clone(),
            play_uri: info.room_id.clone(),
            color: wire::color_of(&self.name),
            textures: self.textures.clone(),
            is_logged: info.is_logged,
            availability: self.availability,
            show_voice_indicator: self.show_voice_indicator,
            room_name: info.room_name.clone(),
            visit_card_url: info.visit_card_url.clone(),
            tags: info.tags.clone(),
            uuid: info.user_uuid.clone(),
            chat_id: self.display_chat_id.as_ref().or(self.matrix_chat_id.as_ref()).cloned(),
            ..SpaceUser::default()
        }
    }

    async fn handle(&mut self, message: pb::ClientToServerMessage) {
        use pb::client_to_server_message::Message as M;
        if let Some(t) = &mut self.timed {
            t.last_activity_ms = crate::redis_store::now_ms();
        }
        self.analytics_connected();
        let session = self.parts_session.clone();
        let user = session.user_id();
        let space_user_id = session.space_user_id();
        let Some(message) = message.message else { return };
        match message {
            M::JoinRoomFrontMessage(join) => {
                if self.membership != RoomMembership::Connected {
                    return;
                }
                let (Some(position), Some(viewport)) = (join.position_message, join.viewport_message) else {
                    session.end();
                    return;
                };
                self.name = join.name;
                self.availability = Availability(join.availability_status);
                // The back loads them when the user is created, before roomJoinedMessage.
                let player_variables = if session.info.is_logged {
                    use crate::player_variables::{PendingVariables, key, world_key};
                    let uuid = &session.info.user_uuid;
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    self.to_room(RoomCmd::PlayerVariableGroup(tx)).await;
                    let world = match rx.await {
                        Ok(PlayerVariableScope::World(group)) => Some(world_key(uuid, &group)),
                        Ok(PlayerVariableScope::Room) => None,
                        Ok(PlayerVariableScope::Unresolved) | Err(_) => {
                            session.end_after_queued();
                            return;
                        }
                    };
                    let Some(scopes) =
                        PendingVariables::load(&self.app.redis, key(uuid, &session.info.room_id), world).await
                    else {
                        session.end_after_queued();
                        return;
                    };
                    Some(Box::new(scopes))
                } else {
                    None
                };
                let info = &session.info;
                let request = JoinRequest {
                    profile: Profile {
                        uuid: info.user_uuid.clone(),
                        name: self.name.clone(),
                        textures: self.textures.clone(),
                        companion: info.companion.clone(),
                        visit_card_url: info.visit_card_url.clone(),
                        tags: info.tags.clone(),
                        is_logged: info.is_logged,
                        can_edit: info.can_edit,
                        ip_address: info.ip_address.clone(),
                        tab_id: Some(info.tab_id.clone()),
                    },
                    position: wire::position_from(&position),
                    availability: self.availability,
                    viewport: wire::viewport_from(&viewport),
                    chat_id: self.matrix_chat_id.clone(),
                    variables: Default::default(),
                };
                let join = RoomCmd::Join { session: session.clone(), request, player_variables };
                if self.room.send(join).await.is_ok() {
                    self.membership = RoomMembership::Joining;
                } else {
                    session.end();
                }
            }
            M::EditMapCommandMessage(command) => self.to_room(RoomCmd::Edit { session, command }).await,
            M::SetAreaPropertyVariableMessage(_) | M::VariableMessage(_)
                if self.membership != RoomMembership::Joined => {}
            M::SetAreaPropertyVariableMessage(variable) => {
                self.to_room(RoomCmd::SetAreaVariable { session, variable }).await;
            }
            M::VariableMessage(v) => {
                self.to_room(RoomCmd::Variable { session, room: self.room.clone(), name: v.name, value: v.value })
                    .await;
            }
            M::FollowRequestMessage(m) => self.social(Social::FollowRequest(m)).await,
            M::FollowConfirmationMessage(m) => self.social(Social::FollowConfirmation(m)).await,
            M::FollowAbortMessage(m) => self.social(Social::FollowAbort(m)).await,
            M::LockGroupPromptMessage(m) => self.social(Social::LockGroup(m.lock)).await,
            M::EmotePromptMessage(m) => self.social(Social::Emote(m.emote)).await,
            M::EntityMessage(m) => self.social(Social::Entity(m)).await,
            M::ItemEventMessage(m) => {
                // Live clients receive the original event. Late joiners get the parsed state.
                if serde_json::from_str::<serde::de::IgnoredAny>(&m.parameters_json).is_ok()
                    && let Some(snapshot) = wa_core::json::item_snapshot(&m.state_json)
                {
                    self.social(Social::Item { event: m, snapshot }).await;
                }
            }
            M::MeetingInvitationRequestMessage(m) => self.social(Social::InvitationRequest(m)).await,
            M::MeetingInvitationResponseMessage(m) => self.social(Social::InvitationResponse(m)).await,
            m @ (M::BanPlayerMessage(_)
            | M::PlayGlobalMessage(_)
            | M::ReportPlayerMessage(_)
            | M::UpdateChatIdMessage(_)) => self.moderation(m).await,
            M::UserMovesMessage(moves) => {
                let (Some(user), Some(position), Some(viewport)) = (user, moves.position, moves.viewport) else {
                    return;
                };
                let position = wire::position_from(&position);
                let viewport = wire::viewport_from(&viewport);
                let admission =
                    self.moves.judge_with_cpu(position.moving, crate::redis_store::now_ms(), self.app.cpu.overheated());
                if let Some(transition) = admission.transition {
                    METRICS.moving_socket_changed(transition == MovingTransition::Started);
                }
                if admission.verdict == MoveVerdict::Denied {
                    METRICS.move_denied();
                }
                match admission.verdict {
                    MoveVerdict::Forward => self.to_room(RoomCmd::Move { user, position, viewport }).await,
                    MoveVerdict::Denied | MoveVerdict::Overheated => {
                        self.to_room(RoomCmd::MoveDenied { user, origin: (position.x, position.y), viewport }).await;
                    }
                }
            }
            M::ViewportMessage(v) => {
                let Some(user) = user else { return };
                let viewport: Viewport = wire::viewport_from(&v);
                self.to_room(RoomCmd::Viewport { user, viewport }).await;
            }
            M::SetPlayerDetailsMessage(mut details) => {
                use pb::set_player_variable_message::Scope;
                if details.set_variable.as_ref().is_some_and(|v| Scope::try_from(v.scope).is_err()) {
                    details.set_variable = None;
                }
                let (request, details) = avatar::split(details);
                if let Some(request) = request {
                    self.begin_avatar(request);
                }
                let change = wire::details_from(&details);
                if change == DetailsChange::default() {
                    return;
                }
                let Some(user) = user else { return };
                if change.availability != Availability::UNCHANGED {
                    self.availability = change.availability;
                }
                if let Some(show) = change.show_voice_indicator {
                    self.show_voice_indicator = show;
                }
                if let Some(chat_id) = &change.chat_id {
                    self.display_chat_id = Some(chat_id.clone());
                }
                let update = DetailsUpdate::from(&change);
                self.publish_details(RoomCmd::Details { user, change }, space_user_id, update).await;
            }
            M::QueryMessage(query) => self.query(query).await,
            M::LeaveChatRoomAreaMessage(m) => self.leave_chat_room_area(m.room_id),
            M::AbortQueryMessage(abort) => {
                self.query_tasks.abort(abort.id);
                if let Some((name, attempts)) = self.spaces.iter().find(|(_, attempts)| attempts.contains(abort.id)) {
                    let local = name.clone();
                    if attempts.should_leave_on_abort(abort.id) {
                        if let (Some(space), Some(id)) =
                            (self.spaces.remove(&local).and_then(JoinAttempts::take_handle), space_user_id)
                        {
                            let _ = space.send(SpaceCmd::Leave { session, id, query_id: None }).await;
                        }
                    } else if space_actor::relay::remote(&self.app, &self.world_key(&local)) {
                        self.to_space(&local, SpaceCmd::CancelJoin(abort.id)).await;
                    }
                }
            }
            m @ (M::AddSpaceFilterMessage(_)
            | M::RemoveSpaceFilterMessage(_)
            | M::UpdateSpaceUserMessage(_)
            | M::UpdateSpaceMetadataMessage(_)
            | M::PublicEvent(_)
            | M::PrivateEvent(_)
            | M::BackEvent(_)) => self.space_message(m).await,
            M::AskPositionMessage(ask) => {
                let Some(user) = user else { return };
                let Ok(action) = pb::ask_position_message::AskType::try_from(ask.ask_type) else { return };
                self.to_room(RoomCmd::AskPosition {
                    user,
                    target_uuid: ask.user_identifier,
                    target_id: ask.user_id,
                    action,
                })
                .await;
            }
            // Any client frame is a pong.
            M::PingMessage(_) => {}
            m @ (M::AnalyticsEventReportMessage(_) | M::VideoQualityReportMessage(_)) => self.analytics_message(m),
        }
    }

    async fn cleanup(&mut self) {
        self.avatar.cancel();
        if let Some(transition) = self.moves.release() {
            METRICS.moving_socket_changed(transition == MovingTransition::Started);
        }
        self.query_tasks.shutdown().await;
        self.chat_areas.take();
        let session = self.parts_session.clone();
        let leave = RoomCmd::Leave { session: session.clone() };
        let Some(id) = session.space_user_id() else {
            return self.to_room(leave).await;
        };
        let spaces = std::mem::take(&mut self.spaces).into_values().filter_map(JoinAttempts::take_handle);
        self.publish(leave, spaces, || SpaceCmd::Leave { session: session.clone(), id: id.clone(), query_id: None })
            .await;
    }
}
