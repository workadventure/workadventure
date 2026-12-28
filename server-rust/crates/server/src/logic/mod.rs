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

struct Logic {
    parts_session: std::sync::Arc<crate::session::Session>,
    app: AppState,
    room: Option<RoomHandle>,
    joined: bool,
    name: String,
    availability: Availability,
    chat_id: Option<String>,
    textures: Vec<Texture>,
    avatar: AvatarSlot,
    chat_areas: Option<chat::AreaQueue>,
    /// Joined spaces, by the name the front uses.
    spaces: HashMap<String, JoinAttempts>,
    query_tasks: queries::QueryTasks,
    moves: MoveState,
    /// A logged player's saved variables in this room.
    saved: crate::player_variables::Mine,
    /// The same in the room's world, when the room has one.
    saved_world: Option<crate::player_variables::Mine>,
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
        chat_id: session.info.chat_id.clone(),
        textures: session.info.initial_textures.clone(),
        avatar: AvatarSlot::default(),
        chat_areas: None,
        parts_session: session.clone(),
        app: app.clone(),
        room: Some(room),
        joined: false,
        name: String::new(),
        availability: Availability::ONLINE,
        spaces: HashMap::new(),
        query_tasks: queries::QueryTasks::default(),
        moves: MoveState::new(),
        saved: Default::default(),
        saved_world: None,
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
            _ = session.joined.notified(), if producer.is_some() => logic.analytics_connected(),
            _ = logic.query_tasks.reap(), if !logic.query_tasks.is_empty() => {}
            result = logic.avatar.settled(), if logic.avatar.is_pending() => {
                if let Some(result) = result {
                    logic.finish_avatar(result).await;
                }
            }
            // Client messages remain FIFO within the inbox; completed tasks are reaped between them.
            message = inbox.recv() => match message {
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
        if let Some(room) = &self.room {
            let _ = room.send(cmd).await;
        }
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
        if !self.joined || self.parts_session.user_id().is_none() {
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
        let Some(user) = session.user_id().filter(|_| self.joined) else {
            self.avatar_ack(&result.request_id, None);
            return;
        };
        let Ok(textures) = result.textures else {
            self.avatar_ack(&result.request_id, None);
            return;
        };
        self.textures = textures.to_vec();
        self.to_room(RoomCmd::Avatar { user, textures: textures.clone() }).await;
        if let Some(id) = session.space_user_id() {
            let update = DetailsUpdate { textures: Some(textures.clone()), ..DetailsUpdate::default() };
            for space in self.spaces.values().filter_map(JoinAttempts::handle) {
                let _ = space.send(SpaceCmd::Details { id: id.clone(), update: update.clone() }).await;
            }
        }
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
            room_name: info.room_name.clone(),
            visit_card_url: info.visit_card_url.clone(),
            tags: info.tags.clone(),
            uuid: info.user_uuid.clone(),
            chat_id: self.chat_id.clone(),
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
                if self.joined {
                    return;
                }
                let (Some(position), Some(viewport)) = (join.position_message, join.viewport_message) else {
                    session.end();
                    return;
                };
                self.name = join.name;
                self.availability = Availability(join.availability_status);
                // The back loads them when the user is created, before roomJoinedMessage.
                if session.info.is_logged {
                    use crate::player_variables::{Mine, key, world_key};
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
                        Mine::load_scopes(&self.app.redis, key(uuid, &session.info.room_id), world).await
                    else {
                        session.end_after_queued();
                        return;
                    };
                    (self.saved, self.saved_world) = scopes;
                }
                // A room override hides the world value even when the override is private.
                let room: std::collections::BTreeMap<_, _> = self
                    .saved
                    .saved
                    .iter()
                    .map(|(name, s)| (name.clone(), s.public.then(|| s.value.clone())))
                    .collect();
                let world = self.saved_world.as_ref().map(|w| {
                    w.saved.iter().filter(|(_, s)| s.public).map(|(name, s)| (name.clone(), s.value.clone())).collect()
                });
                let player_variables = self
                    .saved_world
                    .iter()
                    .flat_map(|w| &w.saved)
                    .filter(|(name, _)| !room.contains_key(name))
                    .chain(&self.saved.saved)
                    .map(|(name, s)| pb::VariableMessage { name: name.clone(), value: s.value.clone() })
                    .collect();
                let public = wa_core::user::VisibleVariables::new(room, world);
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
                    chat_id: self.chat_id.clone(),
                    variables: public,
                };
                self.joined = true;
                self.to_room(RoomCmd::Join { session: session.clone(), request, player_variables }).await;
            }
            M::EditMapCommandMessage(command) => self.to_room(RoomCmd::Edit { session, command }).await,
            M::SetAreaPropertyVariableMessage(_) | M::VariableMessage(_) if !self.joined => {}
            M::SetAreaPropertyVariableMessage(variable) => {
                self.to_room(RoomCmd::SetAreaVariable { session, variable }).await;
            }
            M::VariableMessage(v) => {
                if let Some(room) = &self.room {
                    let _ = room
                        .send(RoomCmd::Variable { session, room: room.clone(), name: v.name, value: v.value })
                        .await;
                }
            }
            M::FollowRequestMessage(m) => self.social(Social::FollowRequest(m)).await,
            M::FollowConfirmationMessage(m) => self.social(Social::FollowConfirmation(m)).await,
            M::FollowAbortMessage(m) => self.social(Social::FollowAbort(m)).await,
            M::LockGroupPromptMessage(m) => self.social(Social::LockGroup(m.lock)).await,
            M::EmotePromptMessage(m) => self.social(Social::Emote(m.emote)).await,
            M::EntityMessage(m) => self.social(Social::Entity(m)).await,
            M::ItemEventMessage(m) => self.social(Social::Item(m)).await,
            M::MeetingInvitationRequestMessage(m) => self.social(Social::InvitationRequest(m)).await,
            M::MeetingInvitationResponseMessage(m) => self.social(Social::InvitationResponse(m)).await,
            m @ (M::BanPlayerMessage(_)
            | M::PlayGlobalMessage(_)
            | M::ReportPlayerMessage(_)
            | M::UpdateChatIdMessage(_)) => self.moderation(m).await,
            M::UserMovesMessage(moves) => {
                let (Some(user), Some(position)) = (user, moves.position) else { return };
                let position = wire::position_from(&position);
                let viewport = moves.viewport.as_ref().map(wire::viewport_from);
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
                if let Some(chat_id) = &change.chat_id {
                    self.chat_id = Some(chat_id.clone());
                }
                if let Some(v) = &change.variable
                    && v.persist
                    && session.info.is_logged
                {
                    let ttl = crate::player_variables::ttl(v.ttl, self.app.config.player_variables_max_ttl);
                    let world = Scope::World as i32;
                    let store = match &mut self.saved_world {
                        Some(w) if v.scope == world => w,
                        _ => &mut self.saved,
                    };
                    store.save(&self.app.redis, &v.name, &v.value, v.public, ttl);
                }
                if let Some(id) = &space_user_id {
                    let update = DetailsUpdate::from(&change);
                    for space in self.spaces.values().filter_map(JoinAttempts::handle) {
                        let _ = space.send(SpaceCmd::Details { id: id.clone(), update: update.clone() }).await;
                    }
                }
                self.to_room(RoomCmd::Details { user, change }).await;
            }
            M::QueryMessage(query) => self.query(query).await,
            M::LeaveChatRoomAreaMessage(m) => self.leave_chat_room_area(m.room_id),
            M::AbortQueryMessage(abort) => {
                self.query_tasks.abort(abort.id);
                let local =
                    self.spaces.iter().find(|(_, m)| m.should_leave_on_abort(abort.id)).map(|(name, _)| name.clone());
                if let Some(local) = local
                    && let (Some(space), Some(id)) =
                        (self.spaces.remove(&local).and_then(JoinAttempts::take_handle), space_user_id)
                {
                    let _ = space.send(SpaceCmd::Leave { session, id, query_id: None }).await;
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
                self.to_room(RoomCmd::AskPosition {
                    user,
                    target_uuid: ask.user_identifier,
                    target_id: ask.user_id,
                    locate: ask.ask_type == pb::ask_position_message::AskType::Locate as i32,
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
        self.to_room(RoomCmd::Leave { session: session.clone() }).await;
        if let Some(id) = session.space_user_id() {
            for space in self.spaces.drain().filter_map(|(_, m)| m.take_handle()) {
                let _ = space.send(SpaceCmd::Leave { session: session.clone(), id: id.clone(), query_id: None }).await;
            }
        }
        self.room = None;
    }
}
