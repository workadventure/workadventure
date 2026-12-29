//! The owner of one room: a task with a bounded mailbox. Rooms run in parallel on every core; inside a room
//! the logic is sequential, and the fan-out only pushes shared bytes into the recipients' outboxes (their
//! writer tasks, on any core, do the rest).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinSet;

use wa_core::areas::{self, AreaVariables, VarKey};
use wa_core::geometry::{Position, Viewport};
use wa_core::room::{Clock, Event, JoinRequest, Room, Sink, UserId};
use wa_core::social::{FollowMsg, Invitations};
use wa_core::user::{AvatarTextures, DetailsChange};
use wa_core::variables::{RoomVariables, VariableError, Writer};
use wa_core::wam::{Editor, Wam};
use wa_proto::messages as pb;

use crate::AppState;
use crate::admin_socket::AdminListener;
use crate::custom_entities;
use crate::map_storage::{CachedMap, MapChange, MapSlot, Storage};
use crate::metrics::METRICS;
use crate::outbox::Frame;
use crate::player_variables::{OwnerVariables, PendingVariables};
use crate::registry::ActorRegistry;
use crate::room_map;
use crate::session::Session;
use crate::session::SessionInfo;
use crate::wire;

/// The room's sessions by user id. FxHash: the fan-out looks a recipient up for every delivery, and the ids are ours.
type Sessions = rustc_hash::FxHashMap<UserId, Arc<Session>>;

mod admin;
mod fanout;
mod map_file;
pub(crate) mod resource_url;
mod social;
mod variables;

use fanout::*;
use map_file::*;

pub const MAILBOX: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerVariableScope {
    Unresolved,
    Room,
    World(String),
}

impl PlayerVariableScope {
    fn resolve(app: &AppState, room_url: &str, details: &serde_json::Value) -> Self {
        if app.admin.is_none() {
            // The browser scopes LocalAdmin's "default" group by origin. Redis must do the same.
            if crate::local_admin::is_storage_room(room_url)
                && details["group"] == "default"
                && let Some(origin) = crate::local_admin::world_of(room_url)
            {
                return Self::World(origin);
            }
            return Self::Room;
        }
        use serde::Deserialize;
        let Ok(map) = crate::admin_types::MapDetailsData::deserialize(details) else {
            return Self::Unresolved;
        };
        match map.group {
            Some(group) if !group.is_empty() => Self::World(group),
            _ => Self::Room,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum MeetingProvider {
    Jitsi,
    BigBlueButton,
}

/// Settings and the requested meeting's WAM override from the same room snapshot.
pub struct MeetingDetails {
    pub(crate) tags: Option<Arc<RemoteMeetingTags>>,
    pub(crate) version: i32,
    pub(crate) settings: serde_json::Value,
    pub(crate) current: Option<MeetingMap>,
}

pub(crate) struct MeetingMap {
    pub(crate) source: Option<room_map::MapSource>,
    pub(crate) jitsi_tag: Option<String>,
}

pub enum RoomCmd {
    /// The connection is up: roomConnectedMessage, with the map edits the client's copy of the WAM misses.
    Connect {
        session: Arc<Session>,
    },
    Join {
        session: Arc<Session>,
        request: JoinRequest,
        /// All its saved variables, for roomJoinedMessage.playerVariable.
        player_variables: Option<Box<PendingVariables>>,
    },
    Move {
        user: UserId,
        position: Position,
        viewport: Viewport,
    },
    MoveDenied {
        user: UserId,
        origin: (i32, i32),
        viewport: Viewport,
    },
    Viewport {
        user: UserId,
        viewport: Viewport,
    },
    Details {
        user: UserId,
        change: DetailsChange,
    },
    Avatar {
        user: UserId,
        textures: AvatarTextures,
    },
    /// Where is that player? (askPositionMessage: walk to them, or locate them.)
    AskPosition {
        user: UserId,
        target_uuid: String,
        target_id: Option<UserId>,
        action: pb::ask_position_message::AskType,
    },
    /// By session: the room resolves the user itself, so a leave sent right after a join (FIFO) is never lost.
    Leave {
        session: Arc<Session>,
    },
    /// editMapCommandMessage.
    Edit {
        session: Arc<Session>,
        command: pb::EditMapCommandMessage,
    },
    /// Map files were changed over HTTP.
    MapFiles(MapChange),
    /// setAreaPropertyVariableMessage (a lock, for now).
    SetAreaVariable {
        session: Arc<Session>,
        variable: pb::SetAreaPropertyVariableMessage,
    },
    /// A player query must resolve to a joined user before dispatch.
    PlayerEvent {
        session: Arc<Session>,
        query_id: i32,
        event: pb::SendEventQuery,
    },
    /// Events from the Room API or admin carry no player id.
    Event {
        sender: Option<UserId>,
        name: String,
        data: Option<prost_types::Value>,
        targets: Vec<UserId>,
    },
    /// Between players of the room: follow, bubble lock, emotes, items, invitations, kicks.
    Social {
        session: Arc<Session>,
        act: Social,
    },
    /// From the Room API.
    Api(RoomApiCmd),
    /// The admin socket watches this room: who is here now, then who comes and goes.
    AdminListen(AdminListener),
    /// Already authorized. Apply the result even if the moderator left during the Admin request.
    Kick {
        banned: bool,
        uuid: String,
        reason: String,
    },
    /// From the admin: reload the room (dispatchRoomRefresh), a message to everyone, the world is full, a
    /// message of an external module to one user.
    Refresh,
    /// sendAdminMessageToRoom: a text to everyone in the room. The admin's /message has no sender and no place;
    /// a player's announcement has both.
    AdminMessage(pb::SendUserMessage),
    MeetingDetails {
        jitsi_room: Option<String>,
        reply: tokio::sync::oneshot::Sender<MeetingDetails>,
    },
    MeetingMapUnavailable {
        version: i32,
        provider: MeetingProvider,
    },
    /// The group from GameRoom.create, used for player variables throughout the room's lifetime.
    PlayerVariableGroup(tokio::sync::oneshot::Sender<PlayerVariableScope>),
    /// The latest group from the admin's map details, including any refresh.
    Group(tokio::sync::oneshot::Sender<Option<String>>),
    /// Who is in the room (getWorldUsers), with the room's URL.
    Users(tokio::sync::oneshot::Sender<(String, Vec<WorldUser>)>),
    WorldFull,
    ExternalModule(pb::ExternalModuleMessage),
    /// For `GET /rooms`: the URL and the number of users.
    Describe {
        reply: tokio::sync::oneshot::Sender<(String, usize)>,
    },
    /// The moderator tag of the meeting room whose space is `space` (the slug the front joins): GameRoom's
    /// getModeratorTagForLivekitRoom, from the WAM the room keeps.
    ModeratorTag {
        space: String,
        reply: tokio::sync::oneshot::Sender<Option<String>>,
    },
    /// variableMessage: a room variable (WA.state).
    Variable {
        session: Arc<Session>,
        // Keep this actor registered from enqueue through any declaration reload.
        room: RoomHandle,
        name: String,
        value: String,
    },
}

pub enum Social {
    FollowRequest(pb::FollowRequestMessage),
    FollowConfirmation(pb::FollowConfirmationMessage),
    FollowAbort(pb::FollowAbortMessage),
    LockGroup(bool),
    Emote(String),
    Item { event: pb::ItemEventMessage, snapshot: String },
    Entity(pb::EntityMessage),
    InvitationRequest(pb::MeetingInvitationRequestMessage),
    InvitationResponse(pb::MeetingInvitationResponseMessage),
}

pub type RoomHandle = tokio::sync::mpsc::Sender<RoomCmd>;

/// Queue each announcement independently so a full mailbox only delays its own delivery.
pub(crate) async fn announce_to_rooms(app: &AppState, targets: &[impl AsRef<str>], command: impl Fn() -> RoomCmd) {
    let rooms = targets.iter().filter_map(|url| app.rooms.get(url.as_ref()));
    let command = &command;
    let sends = rooms.map(|room| async move {
        if let Ok(slot) = room.reserve().await {
            slot.send(command());
        }
    });
    futures_util::future::join_all(sends).await;
}

/// A listener queue reserves one extra slot for a terminal overflow signal.
pub enum ListenerItem<T> {
    Update(T),
    Overflow,
}

pub type ListenerSender<T> = tokio::sync::mpsc::Sender<ListenerItem<T>>;

pub enum RoomApiCmd {
    Broadcast {
        name: String,
        data: Option<prost_types::Value>,
        targets: Vec<UserId>,
        reply: tokio::sync::oneshot::Sender<()>,
    },
    /// The JSON text of a variable, whoever may read it.
    Read {
        name: String,
        reply: tokio::sync::oneshot::Sender<Option<String>>,
    },
    /// Set as the Room API: the map's tag rules do not apply.
    Save {
        // An accepted write stays with this actor even when the calling RPC is cancelled.
        room: RoomHandle,
        name: String,
        value: String,
        reply: tokio::sync::oneshot::Sender<Result<(), String>>,
    },
    /// The next values of a variable (JSON text); none is replayed.
    ListenVariable {
        name: String,
        tx: ListenerSender<String>,
    },
    /// The events of that name, with their sender.
    ListenEvent {
        name: String,
        tx: ListenerSender<EventData>,
    },
    PruneListeners {
        name: String,
    },
}

struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
    }

    fn monotonic_ms(&self) -> u64 {
        crate::clock::monotonic_ms()
    }
}

pub fn get_or_spawn(app: &AppState, url: &str) -> RoomHandle {
    app.rooms.get_or_spawn_loading(url, |ready| {
        let (tx, rx) = tokio::sync::mpsc::channel(MAILBOX);
        let room = Room::new(url, app.room_config, Box::new(SystemClock));
        tokio::spawn(run(room, rx, app.clone(), ready));
        tx
    })
}

/// The Room API's listeners in a room: variable name or event name -> streams.
#[derive(Default)]
struct Listeners<T> {
    by_name: HashMap<String, Vec<ListenerSender<T>>>,
}

impl<T: Clone> Listeners<T> {
    fn add(&mut self, name: String, tx: ListenerSender<T>) {
        self.by_name.entry(name).or_default().push(tx);
    }

    fn retain(&mut self, name: &str, keep: impl FnMut(&ListenerSender<T>) -> bool) {
        let Some(list) = self.by_name.get_mut(name) else { return };
        list.retain(keep);
        if list.is_empty() {
            self.by_name.remove(name);
        }
    }

    fn prune(&mut self, name: &str) {
        self.retain(name, |tx| !tx.is_closed());
    }

    fn send(&mut self, name: &str, value: T) {
        self.retain(name, |tx| {
            // Only this actor writes to the queue. A slow stream drains its prefix
            // and receives a terminal error without delaying any other listener.
            if tx.capacity() <= 1 {
                let _ = tx.try_send(ListenerItem::Overflow);
                return false;
            }
            tx.try_send(ListenerItem::Update(value.clone())).is_ok()
        });
    }
}

pub type EventData = (Option<prost_types::Value>, Option<UserId>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MapEpoch(u64);

// Dropping the actor or replacing a map cancels its outstanding Redis read.
type RedisRecovery = JoinSet<HashMap<String, String>>;

// Retain only conference rules from the remote map already loaded for room variables.
// Local storage files can change independently of an Admin refresh.
pub(crate) struct RemoteMeetingTags {
    pub(crate) url: reqwest::Url,
    pub(crate) rules: wa_core::wam::MeetingTags,
}

struct VariableReload {
    meeting_tags: Option<Arc<RemoteMeetingTags>>,
    source: Option<room_map::MapSource>,
    epoch: MapEpoch,
    defs: room_map::Defs,
    saved: HashMap<String, String>,
    redis_recovery: RedisRecovery,
}

impl VariableReload {
    async fn load(app: &AppState, url: &str, epoch: MapEpoch, source: Option<room_map::MapSource>) -> Self {
        let map = room_map::load_tmj(app, source.as_ref()).await;
        let meeting_tags = match (&source, &map) {
            (Some(room_map::MapSource::Remote(remote)), Ok(map)) if map["layers"].is_array() => {
                Some(Arc::new(RemoteMeetingTags {
                    url: remote.clone(),
                    rules: wa_core::wam::MeetingTags::from_tmj(map, url),
                }))
            }
            _ => None,
        };
        let defs = map.and_then(|map| wa_core::variables::from_tmj(&map));
        let snapshot = if defs.as_ref().is_ok_and(|vars| vars.iter().any(|v| v.persist)) {
            app.redis.room_snapshot(url).await
        } else {
            Default::default()
        };
        let mut redis_recovery = RedisRecovery::new();
        if snapshot.incomplete {
            let redis = app.redis.clone();
            let url = url.to_owned();
            redis_recovery.spawn(async move {
                let mut delay = Duration::from_millis(250);
                loop {
                    tokio::time::sleep(delay).await;
                    let snapshot = redis.room_snapshot(&url).await;
                    if !snapshot.incomplete {
                        return snapshot.values;
                    }
                    delay = (delay * 2).min(Duration::from_secs(5));
                }
            });
        }
        Self { meeting_tags, source, epoch, defs, saved: snapshot.values, redis_recovery }
    }
}

fn apply_variable_reload(
    current_epoch: MapEpoch,
    meeting_tags: &mut Option<Arc<RemoteMeetingTags>>,
    current_source: &mut Option<room_map::MapSource>,
    room_vars: &mut RoomVariables,
    map_warning: &mut Option<&'static str>,
    redis_recovery: &mut RedisRecovery,
    reload: VariableReload,
) -> bool {
    if reload.epoch != current_epoch {
        return false;
    }
    *meeting_tags = reload.meeting_tags;
    *map_warning = reload.defs.as_ref().err().copied();
    if let Ok(defs) = reload.defs {
        if *current_source != reload.source {
            room_vars.reload(Some(defs), reload.saved);
        } else if reload.redis_recovery.is_empty() {
            room_vars.refresh(defs, reload.saved);
        } else {
            room_vars.refresh_during_recovery(defs, reload.saved);
        }
        *current_source = reload.source;
        *redis_recovery = reload.redis_recovery;
    }
    true
}

/// The writer of a variable sent by a player.
fn player<'a>(room: &'a Room, session: &'a Session) -> Writer<'a> {
    Writer::User {
        name: room.find(&session.info.user_uuid, session.user_id()).map_or("", |u| u.profile.name.as_str()),
        tags: &session.info.tags,
    }
}

fn room_variable_frame(name: &str, value: &str) -> Frame {
    wire::sub(pb::sub_message::Message::VariableMessage(pb::VariableMessage {
        name: name.to_owned(),
        value: value.to_owned(),
    }))
}

fn publish_variable(
    sessions: &Sessions,
    listeners: &mut Listeners<String>,
    readable_by: Option<&String>,
    name: &str,
    value: &str,
) {
    listeners.send(name, value.to_owned());
    let frame = room_variable_frame(name, value);
    for s in sessions.values() {
        if readable_by.is_none_or(|tag| s.info.tags.contains(tag)) {
            s.push(frame.clone());
        }
    }
}

fn member_join(info: &SessionInfo, name: &str, room: &str) -> String {
    serde_json::json!({"type": "MemberJoin", "data": {"uuid": info.user_uuid, "name": name, "ipAddress": info.ip_address, "roomId": room}}).to_string()
}

fn tell_admins(admins: &mut Vec<AdminListener>, event: &str) {
    admins.retain(|listener| listener.send(event.to_owned()));
}

fn send_follow(messages: Vec<FollowMsg>, sessions: &Sessions) {
    use pb::server_to_client_message::Message as Top;
    for m in messages {
        let (to, frame) = match m {
            FollowMsg::Confirmation { to, leader, follower } => {
                (to, Top::FollowConfirmationMessage(pb::FollowConfirmationMessage { leader, follower }))
            }
            FollowMsg::Abort { to, leader, follower } => {
                (to, Top::FollowAbortMessage(pb::FollowAbortMessage { leader, follower }))
            }
        };
        if let Some(s) = sessions.get(&to) {
            s.push(wire::direct(frame));
        }
    }
}

fn refuse(session: &Session, e: impl std::fmt::Display) {
    session.push(wire::direct(pb::server_to_client_message::Message::ErrorMessage(pb::ErrorMessage {
        message: e.to_string(),
    })));
    session.end_after_queued();
}

pub struct WorldUser {
    pub space_user_id: Option<String>,
    pub uuid: String,
    pub name: String,
    pub ip: String,
}

pub use crate::moderation_peers::world_users;

/// A room and everything its task owns. Commands run one at a time, in order; I/O runs in other tasks.
struct RoomActor {
    room: Room,
    app: AppState,
    url: String,
    map: Option<MapFile>,
    map_epoch: MapEpoch,
    meeting_tags: Option<Arc<RemoteMeetingTags>>,
    variable_source: Option<room_map::MapSource>,
    room_vars: RoomVariables,
    map_warning: Option<&'static str>,
    meeting_warnings: HashSet<MeetingProvider>,
    vars_loaded: std::time::Instant,
    map_reload: JoinSet<VariableReload>,
    redis_recovery: RedisRecovery,
    retries: Vec<variables::PendingVariable>,
    // A standalone save would otherwise drop the last strong handle before a follow-up read.
    api_hold: Option<(RoomHandle, tokio::time::Instant)>,
    var_listeners: Listeners<String>,
    event_listeners: Listeners<EventData>,
    variables: AreaVariables,
    admins: Vec<AdminListener>,
    version: i32,
    invitations: Invitations,
    // Updating an existing item keeps its first position in the join snapshot.
    items: indexmap::IndexMap<i32, String>,
    sessions: Sessions,
    /// Connected clients receive map changes and public events before joining the simulation.
    loading: Vec<Arc<Session>>,
    owners: HashMap<UserId, Box<OwnerVariables>>,
    groups_seen: u64,
    group_gauge: i64,
    registry: Arc<ActorRegistry<RoomCmd>>,
    details: serde_json::Value,
    player_variable_scope: PlayerVariableScope,
    refresh_task: Option<tokio::task::JoinHandle<admin::RefreshStep>>,
    pending_refresh_load: Option<(MapEpoch, serde_json::Value)>,
    refresh_again: bool,
}

async fn run(
    room: Room,
    mut mailbox: tokio::sync::mpsc::Receiver<RoomCmd>,
    app: AppState,
    ready: crate::registry::Readiness,
) {
    let room = room;
    let registry = app.rooms.clone();
    let url = room.url().to_owned();
    METRICS.nb_rooms.inc();
    // Like GameRoom.create, the WAM is read before anybody joins.
    let details = room_map::details(&app, &url).await;
    let player_variable_scope = PlayerVariableScope::resolve(&app, &url, &details);
    let map = match room_map::map_ref(&app, &url, &details) {
        Some(map) => Some(MapFile::open(&app, map, &details).await),
        None => None,
    };
    // Like getVariableManager: the map is read, then the saved values, before anybody joins.
    let source =
        room_map::source(&app, &url, &details, map.as_ref().and_then(|m| Some((m.rel.as_str(), m.wam.as_ref()?))));
    let VariableReload { meeting_tags, source, defs, saved, redis_recovery, .. } =
        VariableReload::load(&app, &url, MapEpoch(0), source).await;
    let mut room_vars = RoomVariables::new(defs.as_ref().ok().cloned());
    room_vars.restore(saved);
    let map_warning = defs.err();
    let vars_loaded = std::time::Instant::now();
    // A refused write may come from a map changed since: it is read again (at most every 10 s) and the writes
    // waiting for it are tried again.
    let map_reload: JoinSet<VariableReload> = JoinSet::new();
    let retries: Vec<variables::PendingVariable> = Vec::new();
    let var_listeners: Listeners<String> = Listeners::default();
    let event_listeners: Listeners<EventData> = Listeners::default();
    let mut variables = AreaVariables::default();
    // The admin sockets watching this room.
    let admins: Vec<AdminListener> = Vec::new();
    // GameRoom starts at version 1 and increments before notifying users.
    let version = 1i32;
    let invitations = Invitations::default();
    if let Some(wam) = map.as_ref().and_then(|m| m.wam.as_ref()) {
        variables.track(wam.areas(), std::iter::empty());
    }
    let sessions: Sessions = Sessions::default();
    let groups_seen = 0u64;
    let group_gauge = 0i64;

    let mut a = RoomActor {
        room,
        app,
        url,
        map,
        map_epoch: MapEpoch(0),
        meeting_tags,
        variable_source: source,
        room_vars,
        map_warning,
        meeting_warnings: HashSet::new(),
        vars_loaded,
        map_reload,
        redis_recovery,
        retries,
        api_hold: None,
        var_listeners,
        event_listeners,
        variables,
        admins,
        version,
        invitations,
        items: Default::default(),
        sessions,
        loading: Vec::new(),
        owners: HashMap::new(),
        groups_seen,
        group_gauge,
        registry,
        details,
        player_variable_scope,
        refresh_task: None,
        pending_refresh_load: None,
        refresh_again: false,
    };
    // Before this point the actor cannot have admitted a session.
    ready.mark_ready();
    loop {
        let viewer_delay = a.room.viewer_budget_delay_ms().map(std::time::Duration::from_millis);
        let viewer_timer = async {
            match viewer_delay {
                Some(delay) => tokio::time::sleep(delay).await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::pin!(viewer_timer);
        let api_deadline = a.api_hold.as_ref().map(|(_, deadline)| *deadline);
        let refresh_in_flight = a.refresh_task.is_some();
        let cmd = tokio::select! {
            _ = async { tokio::time::sleep_until(api_deadline.expect("active Room API hold")).await }, if api_deadline.is_some() => {
                a.api_hold = None;
                continue;
            }
            cmd = mailbox.recv() => match cmd {
                Some(cmd) => cmd,
                None => break,
            },
            result = async { a.refresh_task.as_mut().expect("refresh task is active").await }, if refresh_in_flight => {
                a.refresh_fetched(result).await;
                continue;
            }
            done = MapFile::next_done(&mut a.map) => {
                a.handle_map_done(done);
                continue;
            }
            Some(result) = a.redis_recovery.join_next(), if !a.redis_recovery.is_empty() => {
                match result {
                    Ok(saved) => {
                        for (name, change) in a.room_vars.recover_snapshot(saved) {
                            let value = a.room_vars.get(&name).unwrap_or_default();
                            publish_variable(
                                &a.sessions, &mut a.var_listeners, change.readable_by.as_ref(), &name, value,
                            );
                        }
                    }
                    Err(error) => tracing::error!(%error, room = %a.url, "Redis recovery task failed"),
                }
                continue;
            }
            Some(result) = a.map_reload.join_next(), if !a.map_reload.is_empty() => {
                match result {
                    Ok(reload) => {
                        if a.install_variables(reload) {
                            a.vars_loaded = std::time::Instant::now();
                            a.flush_retries();
                        } else if a.map_reload.is_empty()
                            && a.refresh_task.is_none()
                            && a.pending_refresh_load.is_none()
                            && !a.retries.is_empty()
                        {
                            a.spawn_variable_reload();
                        }
                    }
                    Err(error) => {
                        tracing::error!(%error, room = %a.url, "variable reload task failed");
                        if a.map_reload.is_empty()
                            && a.refresh_task.is_none()
                            && a.pending_refresh_load.is_none()
                        {
                            a.flush_retries();
                        }
                    }
                }
                continue;
            }
            _ = &mut viewer_timer => {
                a.room.tick_viewer_budgets(&mut Fanout::new(&mut a.sessions));
                a.metrics();
                continue;
            }
        };
        a.handle(cmd).await;
        a.metrics();
    }
    // Nobody holds a handle on this room any more.
    if let Some(task) = a.refresh_task.take() {
        task.abort();
        let _ = task.await;
    }
    if let Some(m) = &mut a.map {
        m.drain().await;
    }
    a.registry.forget_dead(&a.url);
    METRICS.nb_rooms.dec();
}

impl RoomActor {
    fn remove_session(&mut self, user: UserId) -> Option<Arc<Session>> {
        let session = self.sessions.remove(&user)?;
        self.owners.remove(&user);
        for (recipient, invitation_id) in self.invitations.left(user) {
            self.close_invitation(recipient, invitation_id);
        }
        METRICS.room_client_left(&self.url);
        tell_admins(
            &mut self.admins,
            &serde_json::json!({"type": "MemberLeave", "data": {"uuid": session.info.user_uuid}}).to_string(),
        );
        Some(session)
    }

    fn leave_session(&mut self, user: UserId) -> Option<Arc<Session>> {
        let changes = self.variables.moved(self.room.position_of(user), None);
        self.room.leave(user, &mut Fanout::new(&mut self.sessions));
        Fanout::new(&mut self.sessions).variables(changes);
        self.remove_session(user)
    }

    fn kick_sessions(&mut self, uuid: &str, kind: &str, reason: &str) {
        use pb::server_to_client_message::Message as Top;
        for id in self.room.ids_of(uuid) {
            if let Some(session) = self.leave_session(id) {
                session.push(wire::direct(Top::BanUserMessage(pb::BanUserMessage {
                    r#type: kind.into(),
                    message: reason.to_owned(),
                })));
                session.end_after_queued();
            }
        }
    }

    fn handle_map_done(&mut self, done: Result<map_file::Done, tokio::task::JoinError>) {
        match done {
            Ok(done) => {
                let loaded_refresh = match &done {
                    map_file::Done::Loaded { refresh, .. } => *refresh,
                    _ => None,
                };
                let refresh_load = match (loaded_refresh, &self.pending_refresh_load) {
                    (Some(epoch), Some((pending_epoch, _))) if epoch == *pending_epoch => {
                        self.pending_refresh_load.take()
                    }
                    _ => None,
                };
                if let (Some((_, details)), map_file::Done::Loaded { wam, .. }) = (&refresh_load, &done)
                    && self.unresolved_refresh_wam(details, wam.as_ref())
                {
                    // Resume queued edits against the working WAM, before finish() can replace it.
                    let outcome = self.map.as_mut().and_then(|m| m.finish_failed());
                    self.deliver_map(outcome);
                    self.finish_refresh();
                    return;
                }
                let mut outcome = self.map.as_mut().and_then(|m| m.finish(done));
                if refresh_load.is_some() {
                    outcome = outcome.filter(|o| !matches!(o, map_file::Outcome::Reloaded));
                }
                self.deliver_map(outcome);
                if let Some((epoch, details)) = refresh_load
                    && epoch == self.map_epoch
                {
                    self.spawn_reload_metadata(epoch, details);
                }
            }
            Err(error) => {
                tracing::error!(%error, room = %self.url, "map file task failed");
                let outcome = self.map.as_mut().and_then(|m| m.finish_failed());
                self.deliver_map(outcome);
                if let Some((epoch, _)) = self.pending_refresh_load
                    && self.map.as_ref().is_none_or(|m| !m.has_refresh_load(epoch))
                {
                    self.pending_refresh_load = None;
                    self.finish_refresh();
                }
            }
        }
    }

    pub(super) fn spawn_variable_reload(&mut self) {
        self.vars_loaded = std::time::Instant::now();
        let (app2, url2) = (self.app.clone(), self.url.clone());
        let epoch = self.map_epoch;
        let stored = self.map.as_ref().and_then(|map| {
            let wam = map.wam.as_ref()?;
            Some(room_map::source(&app2, &url2, &self.details, Some((&map.rel, wam))))
        });
        self.map_reload.spawn(async move {
            let source = match stored {
                Some(source) => source,
                None => room_map::source(&app2, &url2, &room_map::details(&app2, &url2).await, None),
            };
            VariableReload::load(&app2, &url2, epoch, source).await
        });
    }

    async fn handle(&mut self, cmd: RoomCmd) {
        match cmd {
            RoomCmd::Connect { session } => self.handle_connect(session),
            RoomCmd::Edit { session, command } => self.handle_edit(session, command),
            cmd @ (RoomCmd::SetAreaVariable { .. } | RoomCmd::Event { .. } | RoomCmd::Variable { .. }) => {
                self.variables(cmd).await
            }
            RoomCmd::PlayerEvent { session, query_id, event } => {
                if session.user_id().is_none() && !self.retries.is_empty() {
                    self.retries.push(variables::PendingVariable::PlayerEvent(session, query_id, event));
                } else {
                    self.player_event(session, query_id, event);
                }
            }
            RoomCmd::Social { session, act } => self.social(session, act).await,
            cmd @ (RoomCmd::Api(_)
            | RoomCmd::AdminListen(_)
            | RoomCmd::Kick { .. }
            | RoomCmd::Refresh
            | RoomCmd::AdminMessage(_)
            | RoomCmd::MeetingDetails { .. }
            | RoomCmd::MeetingMapUnavailable { .. }
            | RoomCmd::PlayerVariableGroup(_)
            | RoomCmd::Group(_)
            | RoomCmd::Users(_)
            | RoomCmd::WorldFull
            | RoomCmd::ExternalModule(_)
            | RoomCmd::Describe { .. }) => self.admin(cmd).await,
            RoomCmd::ModeratorTag { space, mut reply } => {
                let Some(map) = room_map::map_ref(&self.app, &self.url, &self.details) else {
                    let _ = reply.send(None);
                    return;
                };
                if let Some(wam) = self.current_meeting_wam(&map.path) {
                    let _ = reply.send(wam.livekit_room_admin_tag(&self.url, &space));
                } else {
                    // Storage may be remote. Keep the room mailbox responsive during an alias reload.
                    let storage = self.app.storage.clone();
                    tokio::spawn(async move {
                        tokio::select! {
                            _ = reply.closed() => {}
                            result = room_map::meeting_wam(&storage, &map.path) => {
                                let tag = result.ok().flatten().and_then(|wam| wam.livekit_room_admin_tag(&map.room_url, &space));
                                let _ = reply.send(tag);
                            }
                        }
                    });
                }
            }
            RoomCmd::MapFiles(change) => self.handle_map_files(change),
            RoomCmd::Join { session, request, player_variables } => {
                if self.retries.is_empty() {
                    self.handle_join(session, request, player_variables);
                } else {
                    // The initial snapshot must observe the same declarations and writes as a Room API read.
                    self.retries.push(variables::PendingVariable::Join(session, Box::new(request), player_variables));
                }
            }
            RoomCmd::Leave { session } => self.handle_leave(session),
            RoomCmd::Move { user, position, viewport } => {
                let from = self.room.position_of(user);
                let mut out = Fanout::new(&mut self.sessions);
                self.room.move_user(user, position, &mut out);
                self.room.set_viewport(user, viewport, &mut out);
                if from.is_some() {
                    out.variables(self.variables.moved(from, self.room.position_of(user)));
                }
            }
            RoomCmd::MoveDenied { user, origin, viewport } => {
                self.room.set_viewer_origin(user, origin);
                self.room.set_viewport(user, viewport, &mut Fanout::new(&mut self.sessions));
            }
            RoomCmd::Viewport { user, viewport } => {
                self.room.set_viewport(user, viewport, &mut Fanout::new(&mut self.sessions));
            }
            RoomCmd::Details { user, change } => self.handle_details(user, change),
            RoomCmd::Avatar { user, textures } => {
                self.room.update_avatar(user, textures, &mut Fanout::new(&mut self.sessions));
            }
            RoomCmd::AskPosition { user, target_uuid, target_id, action } => {
                if let Some(target) = self.room.find(&target_uuid, target_id) {
                    self.send_position(user, target, action);
                }
            }
        }
    }

    fn handle_connect(&mut self, session: Arc<Session>) {
        if self.player_variable_scope == PlayerVariableScope::Unresolved {
            refuse(&session, "Could not load room map details");
            // Another handle (e.g. the Room API) can keep the failed room alive.
            if self.refresh_task.is_none() && self.pending_refresh_load.is_none() {
                self.request_refresh();
            }
            return;
        }
        let commands = self.map.as_ref().map_or_else(Vec::new, |m| {
            m.history.lock().after(SystemClock.monotonic_ms(), session.info.last_command_id.as_deref())
        });
        session.push(wire::direct(pb::server_to_client_message::Message::RoomConnectedMessage(
            pb::RoomConnectedMessage {
                edit_map_commands_array_message: Some(pb::EditMapCommandsArrayMessage { edit_map_commands: commands }),
                tag: session.info.tags.clone(),
                // The front keeps a player out of the areas it may not enter unless it edits the map (93fe50b5d7).
                can_edit: session.info.can_edit,
            },
        )));
        self.loading.push(session);
    }

    fn room_listeners(&self) -> impl Iterator<Item = &Arc<Session>> {
        self.sessions.values().chain(&self.loading)
    }

    fn broadcast_to_room(&self, frame: Frame) {
        for listener in self.room_listeners() {
            listener.push(frame.clone());
        }
    }

    fn handle_edit(&mut self, session: Arc<Session>, command: pb::EditMapCommandMessage) {
        let outcome = match &mut self.map {
            Some(m) => m.submit(Pending::Edit { session, command }),
            None => {
                Some(Outcome::Edited { session, id: command.id, result: Err("This map cannot be edited".to_owned()) })
            }
        };
        self.deliver_map(outcome);
    }

    fn handle_map_files(&mut self, change: MapChange) {
        let Some(m) = self.map.as_mut().filter(|m| change.concerns(&m.rel)) else { return };
        match change {
            // The users are asked to reload: the file they have is not the one the room now uses.
            MapChange::Replaced(_) | MapChange::PublishedFiles(_) => {
                let outcome = m.submit(Pending::Load { refresh: None });
                self.deliver_map(outcome);
            }
            // Like the back: deleteMapMessage, then the connection closes ("Map was deleted.").
            MapChange::Deleted(_) | MapChange::DeletedFiles(_) => {
                m.wam = None;
                // Drop the senders so each gRPC stream drains its queued updates and ends.
                self.var_listeners = Listeners::default();
                self.event_listeners = Listeners::default();
                m.queue.clear();
                m.min_load_seq = m.load_seq;
                self.retries.retain(|request| {
                    if let variables::PendingVariable::Join(session, ..) = request {
                        session.end_after_queued();
                        return false;
                    }
                    true
                });
                self.pending_refresh_load = None;
                self.finish_refresh();
                let frame =
                    wire::direct(pb::server_to_client_message::Message::DeleteMapMessage(pb::DeleteMapMessage {}));
                for s in self.room_listeners() {
                    s.push(frame.clone());
                    s.end_after_queued();
                }
            }
        }
    }

    fn handle_join(
        &mut self,
        session: Arc<Session>,
        mut request: wa_core::room::JoinRequest,
        player_variables: Option<Box<PendingVariables>>,
    ) {
        if session.is_disconnecting() {
            return;
        }
        if self.player_variable_scope == PlayerVariableScope::Unresolved {
            refuse(&session, "Could not load room map details");
            return;
        }
        let player_variables = player_variables.map(|pending| Box::new(pending.finish(&self.app.redis)));
        let snapshot = if let Some(owner) = &player_variables {
            let (visible, snapshot) = owner.join();
            request.variables = visible;
            snapshot
        } else {
            if matches!(self.player_variable_scope, PlayerVariableScope::World(_)) {
                request.variables = wa_core::user::VisibleVariables::new(Default::default(), Some(Default::default()));
            }
            Vec::new()
        };
        let at = (f64::from(request.position.x), f64::from(request.position.y));
        let from =
            request.profile.tab_id.as_deref().and_then(|tab| self.room.position_of_tab(&request.profile.uuid, tab));
        // Stage occupancy too: crossing a boundary can unlock an area or change its capacity flag.
        let mut areas = self.variables.clone();
        let changes = areas.moved(from, Some(at));
        let current = areas
            .all()
            .map(|((area, property, key), value)| pb::AreaPropertyVariableMessage {
                area_id: area.clone(),
                property_id: property.clone(),
                key: key.clone(),
                value: value.clone(),
            })
            .collect();
        let readable = self
            .room_vars
            .readable(&session.info.tags)
            .into_iter()
            .map(|(name, value)| pb::VariableMessage { name, value })
            .collect();
        self.loading.retain(|s| !Arc::ptr_eq(s, &session));
        let mut fanout = Fanout { sessions: &mut self.sessions, joining: Some(session.clone()) };
        let Some(joined) = self.room.try_join(request, &mut fanout, |id, req| {
            session.complete_join(
                id,
                wire::direct(pb::server_to_client_message::Message::RoomJoinedMessage(pb::RoomJoinedMessage {
                    current_user_id: id,
                    character_textures: wire::textures_to(&req.profile.textures),
                    companion_texture: req
                        .profile
                        .companion
                        .as_ref()
                        .map(|c| pb::CompanionTextureMessage { url: c.url.clone(), id: c.id.clone() }),
                    can_edit: req.profile.can_edit,
                    activated_invite_user: session.info.activated_invite_user,
                    user_room_token: session.info.user_room_token.clone(),
                    area_property_variable: current,
                    variable: readable,
                    item: self
                        .items
                        .iter()
                        .map(|(id, state)| pb::ItemStateMessage { item_id: *id, state_json: state.clone() })
                        .collect(),
                    player_variable: snapshot,
                    applications: session.info.applications.clone(),
                })),
            )
        }) else {
            return;
        };
        self.variables = areas;
        self.api_hold = None;
        if let Some(owner) = player_variables {
            self.owners.insert(joined.user_id, owner);
        }
        if let Some(warning) = self.map_warning {
            session.push(wire::sub(pb::sub_message::Message::ErrorMessage(pb::ErrorMessage {
                message: warning.to_owned(),
            })));
        }
        Fanout::new(&mut self.sessions).variables(changes);
        if joined.duplicate {
            session.push(wire::direct(pb::server_to_client_message::Message::DuplicateUserConnectedMessage(
                pb::DuplicateUserConnectedMessage {},
            )));
        }
        if let Some(old) = joined.replaced.and_then(|id| self.remove_session(id)) {
            old.end_replaced();
        }
        METRICS.room_client_joined(&self.url);
        if !self.admins.is_empty() {
            let name = self.room.user(joined.user_id).map(|u| u.profile.name.clone()).unwrap_or_default();
            tell_admins(&mut self.admins, &member_join(&session.info, &name, &self.url));
        }
    }

    fn handle_leave(&mut self, session: Arc<Session>) {
        if let Some(user) = session.user_id() {
            self.leave_session(user);
        } else {
            use variables::PendingVariable::{Join, PlayerEvent};
            self.loading.retain(|s| !Arc::ptr_eq(s, &session));
            self.retries.retain(|request| {
                !matches!(request, Join(waiting, ..) | PlayerEvent(waiting, ..) if Arc::ptr_eq(waiting, &session))
            });
        }
    }

    fn handle_details(&mut self, user: UserId, change: wa_core::user::DetailsChange) {
        let expired = change.variable.as_ref().is_some_and(|variable| self.player_variable(user, variable));
        self.room.update_details_with_expiry(user, change, expired, &mut Fanout::new(&mut self.sessions));
    }

    fn send_position(&self, user: UserId, target: &wa_core::room::User, action: pb::ask_position_message::AskType) {
        use pb::ask_position_message::AskType;
        use pb::server_to_client_message::Message as Top;
        let Some(session) = self.sessions.get(&user) else { return };
        let position = Some(wire::position_to(&target.position));
        session.push(wire::direct(match action {
            AskType::Locate => Top::LocatePositionMessage(pb::LocatePositionMessage {
                position,
                user_id: target.id,
                user_uuid: target.profile.uuid.clone(),
            }),
            AskType::Move => Top::MoveToPositionMessage(pb::MoveToPositionMessage { position }),
        }));
    }

    /// Group metrics, from the counters of the core.
    fn metrics(&mut self) {
        let created = self.room.groups_created();
        if created > self.groups_seen {
            METRICS.counter_groups_per_room.with_label_values(&[&self.url]).inc_by(created - self.groups_seen);
            self.groups_seen = created;
        }
        let groups = self.room.group_count() as i64;
        if groups != self.group_gauge {
            if groups == 0 {
                let _ = METRICS.nb_groups_per_room.remove_label_values(&[&self.url]);
            } else {
                METRICS.nb_groups_per_room.with_label_values(&[&self.url]).set(groups);
            }
            self.group_gauge = groups;
        }
    }
}

#[cfg(test)]
mod variable_reload_tests {
    use super::*;

    fn variable(name: &str) -> wa_core::variables::VariableDef {
        wa_core::variables::VariableDef {
            name: name.into(),
            default: None,
            persist: false,
            readable_by: None,
            writable_by: None,
        }
    }

    #[tokio::test]
    async fn same_map_refresh_keeps_restored_values_until_redis_recovers() {
        let mut defs: Vec<_> = ["door", "cleared", "secret", "pending", "local"].into_iter().map(variable).collect();
        for def in &mut defs {
            def.persist = true;
        }
        defs[0].default = Some("false".into());
        defs[2].readable_by = Some("vip".into());
        let mut vars = RoomVariables::new(Some(defs.clone()));
        vars.restore(defs.iter().map(|def| (def.name.clone(), "true".into())));
        defs[2].readable_by = None;
        let mut recovery = RedisRecovery::new();
        recovery.spawn(async { HashMap::from([("pending".into(), "2".into()), ("local".into(), "1".into())]) });
        let mut active = RedisRecovery::new();
        let source = || Some(room_map::MapSource::Storage("hall.tmj".into()));
        let reload = VariableReload {
            meeting_tags: None,
            source: source(),
            epoch: MapEpoch(1),
            defs: Ok(defs),
            saved: HashMap::from([("pending".into(), "1".into())]),
            redis_recovery: recovery,
        };
        assert!(apply_variable_reload(
            MapEpoch(1),
            &mut None,
            &mut source(),
            &mut vars,
            &mut None,
            &mut active,
            reload
        ));
        assert_eq!(vars.get("door"), Some("true"));
        assert_eq!(vars.get("cleared"), Some("true"));
        assert_eq!(vars.get("secret"), None, "a changed ACL cannot carry the previous value forward");
        assert_eq!(vars.get("pending"), Some("1"));
        vars.set_during_recovery("local", "3", Writer::RoomApi).unwrap();

        let saved = active.join_next().await.unwrap().unwrap();
        let changes = vars.recover_snapshot(saved);
        assert_eq!(changes.len(), 3);
        assert_eq!(vars.get("door"), Some("false"));
        assert_eq!(vars.get("cleared"), None);
        assert_eq!(vars.get("pending"), Some("2"));
        assert_eq!(vars.get("local"), Some("3"));
    }

    #[test]
    fn malformed_map_permissions_keep_existing_values_restricted() {
        let mut secret = variable("secret");
        secret.persist = true;
        secret.readable_by = Some("vip".into());
        let mut vars = RoomVariables::new(Some(vec![secret]));
        vars.restore([("secret".into(), "42".into())]);
        let map = serde_json::json!({"layers":[{"type":"objectgroup", "objects":[
            {"class":"variable", "name":"secret", "properties":[
                {"name":"persist", "value":true}, {"name":"readableBy", "value":42}
            ]}
        ]}]});
        let reload = VariableReload {
            meeting_tags: None,
            source: None,
            epoch: MapEpoch(1),
            defs: wa_core::variables::from_tmj(&map),
            saved: HashMap::from([("secret".into(), "42".into())]),
            redis_recovery: RedisRecovery::new(),
        };
        let mut warning = None;
        assert!(apply_variable_reload(
            MapEpoch(1),
            &mut None,
            &mut None,
            &mut vars,
            &mut warning,
            &mut RedisRecovery::new(),
            reload
        ));
        assert!(vars.readable(&[]).is_empty());
        assert_eq!(vars.readable(&["vip".into()]).len(), 1);
        assert!(warning.is_some());
    }

    #[test]
    fn a_stale_map_reload_does_not_replace_current_variable_definitions() {
        let mut room_vars = RoomVariables::new(Some(vec![variable("currentMapOnly")]));
        let mut map_warning = None;

        let applied = apply_variable_reload(
            MapEpoch(2),
            &mut None,
            &mut None,
            &mut room_vars,
            &mut map_warning,
            &mut RedisRecovery::new(),
            VariableReload {
                meeting_tags: None,
                source: None,
                epoch: MapEpoch(1),
                defs: Ok(vec![variable("staleMapOnly")]),
                saved: HashMap::new(),
                redis_recovery: RedisRecovery::new(),
            },
        );

        assert!(!applied, "a reload from an older map must be discarded");
        assert!(room_vars.set("currentMapOnly", "1", Writer::RoomApi).is_ok());
        assert!(room_vars.set("staleMapOnly", "1", Writer::RoomApi).is_err());
    }
}

#[cfg(test)]
mod refresh_load_tests {
    use super::*;
    use crate::config::{Config, Env};
    use crate::map_storage::MapRef;

    async fn test_actor(dir: &std::path::Path) -> RoomActor {
        std::fs::create_dir_all(dir.join("maps")).unwrap();
        std::fs::write(
            dir.join("maps/a.wam"),
            r#"{"version":"2.1.0","mapUrl":"./a.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
        )
        .unwrap();
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".to_owned(), "test".to_owned()),
                ("STORAGE_DIRECTORY".to_owned(), dir.to_str().unwrap().to_owned()),
            ]
            .into_iter()
            .collect(),
        ))
        .unwrap();
        let app = AppState::new(config);
        let url = "http://play.test/~/maps/a.wam".to_owned();
        let room = Room::new(&url, app.room_config, Box::new(SystemClock));
        let map =
            MapFile::open(&app, MapRef { path: "maps/a.wam".into(), room_url: url.clone() }, &serde_json::Value::Null)
                .await;
        RoomActor {
            room,
            registry: app.rooms.clone(),
            app,
            url,
            map: Some(map),
            map_epoch: MapEpoch(1),
            meeting_tags: None,
            variable_source: None,
            room_vars: RoomVariables::new(None),
            map_warning: None,
            meeting_warnings: HashSet::new(),
            vars_loaded: std::time::Instant::now(),
            map_reload: JoinSet::new(),
            redis_recovery: RedisRecovery::new(),
            retries: Vec::new(),
            api_hold: None,
            var_listeners: Listeners::default(),
            event_listeners: Listeners::default(),
            variables: AreaVariables::default(),
            admins: Vec::new(),
            version: 1,
            invitations: Invitations::default(),
            items: Default::default(),
            sessions: Sessions::default(),
            loading: Vec::new(),
            owners: HashMap::new(),
            groups_seen: 0,
            group_gauge: 0,
            details: serde_json::json!({}),
            player_variable_scope: PlayerVariableScope::Room,
            refresh_task: None,
            pending_refresh_load: None,
            refresh_again: false,
        }
    }

    #[tokio::test]
    async fn deleting_a_map_drains_and_closes_only_its_room_api_subscriptions() {
        let dir = std::env::temp_dir().join(format!("wa-deleted-streams-{}", std::process::id()));
        let mut actor = test_actor(&dir).await;
        let (variables, mut scores) = tokio::sync::mpsc::channel(4);
        let (events, mut turns) = tokio::sync::mpsc::channel(4);
        actor.var_listeners.add("score".into(), variables);
        actor.event_listeners.add("turn".into(), events);
        actor.handle_map_files(MapChange::Deleted("maps/other.wam".into()));
        actor.var_listeners.send("score", "7".into());
        actor.event_listeners.send("turn", (None, Some(2)));
        actor.handle_map_files(MapChange::DeletedFiles(Arc::new(["maps/a.wam".to_owned()].into())));
        assert!(matches!(scores.try_recv(), Ok(ListenerItem::Update(value)) if value == "7"));
        assert!(matches!(turns.try_recv(), Ok(ListenerItem::Update((None, Some(2))))));
        assert!(scores.is_closed() && turns.is_closed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn deleting_a_map_during_refresh_releases_waiting_variable_requests() {
        let dir = std::env::temp_dir().join(format!("wa-deleted-refresh-{}", std::process::id()));
        let mut actor = test_actor(&dir).await;
        actor.pending_refresh_load = Some((MapEpoch(1), serde_json::json!({})));
        let (reply, mut answer) = tokio::sync::oneshot::channel();
        actor.retries.push(variables::PendingVariable::Read("score".into(), reply));
        actor.handle_map_files(MapChange::Deleted("maps/a.wam".into()));
        assert_eq!(answer.try_recv(), Ok(None));
        assert!(actor.retries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn map_file_join_error_on_refresh_load_clears_pending_and_triggers_refresh_again() {
        let dir = std::env::temp_dir().join(format!("wa-rust-join-err-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut actor = test_actor(&dir).await;
        actor.pending_refresh_load = Some((MapEpoch(1), serde_json::json!({})));
        actor.refresh_again = true;
        {
            let map = actor.map.as_mut().unwrap();
            map.in_flight_refresh = Some(MapEpoch(1));
            map.io.spawn(async { panic!("simulated map load panic") });
        }

        let result = tokio::time::timeout(std::time::Duration::from_secs(1), MapFile::next_done(&mut actor.map))
            .await
            .expect("next_done must surface JoinError instead of hanging");
        assert!(result.is_err());
        actor.handle_map_done(result);

        assert!(actor.pending_refresh_load.is_none(), "failed refresh load must clear pending_refresh_load");
        assert!(!actor.refresh_again, "refresh_again must be consumed");
        assert!(actor.refresh_task.is_some(), "refresh_again must schedule a new refresh");

        if let Some(task) = actor.refresh_task.take() {
            task.abort();
            let _ = task.await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn map_file_join_error_before_queued_refresh_load_preserves_pending_and_pumps_queue() {
        let dir = std::env::temp_dir().join(format!("wa-rust-join-err-queued-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut actor = test_actor(&dir).await;
        actor.pending_refresh_load = Some((MapEpoch(1), serde_json::json!({})));
        {
            let map = actor.map.as_mut().unwrap();
            map.queue.push_back(Pending::Load { refresh: Some(MapEpoch(1)) });
            map.io.spawn(async { panic!("simulated earlier task panic") });
        }

        let result = MapFile::next_done(&mut actor.map).await;
        assert!(result.is_err());
        actor.handle_map_done(result);

        assert!(
            actor.pending_refresh_load.is_some(),
            "pending_refresh_load must stay active when its Load was still queued"
        );
        assert!(actor.map.as_ref().unwrap().has_refresh_load(MapEpoch(1)));

        let loaded = MapFile::next_done(&mut actor.map).await;
        assert!(matches!(loaded, Ok(map_file::Done::Loaded { refresh: Some(MapEpoch(1)), .. })));
        actor.handle_map_done(loaded);
        assert!(actor.pending_refresh_load.is_none());
        if let Some(task) = actor.refresh_task.take() {
            task.abort();
            let _ = task.await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
