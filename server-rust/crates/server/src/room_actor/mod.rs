//! The owner of one room: a task with a bounded mailbox. Rooms run in parallel on every core; inside a room
//! the logic is sequential, and the fan-out only pushes shared bytes into the recipients' outboxes (their
//! writer tasks, on any core, do the rest).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use tokio::task::JoinSet;

use wa_core::areas::{self, AreaVariables, VarKey};
use wa_core::geometry::{Position, Viewport};
use wa_core::room::{Clock, Event, JoinRequest, Room, Sink, UserId};
use wa_core::social::{FollowMsg, Invitations};
use wa_core::user::{AvatarTextures, DetailsChange};
use wa_core::variables::{RoomVariables, VariableError, Writer};
use wa_core::wam::{Edit, Editor, History, Wam};
use wa_proto::messages as pb;

use crate::AppState;
use crate::custom_entities;
use crate::map_storage::{CachedMap, MapChange, MapSlot, Storage};
use crate::metrics::METRICS;
use crate::outbox::Frame;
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
    fn from_details(app: &AppState, details: &serde_json::Value) -> Self {
        // LocalAdmin presents local WAMs as group "default" only to the pusher.
        if app.admin.is_none() {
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

pub enum RoomCmd {
    /// The connection is up: roomConnectedMessage, with the map edits the client's copy of the WAM misses.
    Connect {
        session: Arc<Session>,
    },
    Join {
        session: Arc<Session>,
        request: JoinRequest,
        /// All its saved variables, for roomJoinedMessage.playerVariable.
        player_variables: Vec<pb::VariableMessage>,
    },
    Move {
        user: UserId,
        position: Position,
        viewport: Option<Viewport>,
    },
    MoveDenied {
        user: UserId,
        origin: (i32, i32),
        viewport: Option<Viewport>,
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
        locate: bool,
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
    /// sendEventQuery (sender set) or the admin's global event: receivedEventMessage to every user, the sender
    /// included, or to the targets only (GameRoom.dispatchEvent).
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
    AdminListen {
        tx: tokio::sync::mpsc::Sender<String>,
        overflow: tokio::sync::watch::Sender<()>,
    },
    /// A ban from the admin socket: everyone of that player is sent away, as banned.
    AdminBan {
        uuid: String,
        reason: String,
    },
    /// From the admin: reload the room (dispatchRoomRefresh), a message to everyone, the world is full, a
    /// message of an external module to one user.
    Refresh,
    /// sendAdminMessageToRoom: a text to everyone in the room. The admin's /message has no sender and no place;
    /// a player's announcement has both.
    AdminMessage(pb::SendUserMessage),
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
    Item(pb::ItemEventMessage),
    InvitationRequest(pb::MeetingInvitationRequestMessage),
    InvitationResponse(pb::MeetingInvitationResponseMessage),
    /// banPlayerMessage with kick, from an admin (checked by the caller): every connection of that player.
    Kick {
        uuid: String,
        reason: String,
        banned: bool,
    },
}

pub type RoomHandle = tokio::sync::mpsc::Sender<RoomCmd>;

/// A listener queue reserves one extra slot for a terminal overflow signal.
pub enum ListenerItem<T> {
    Update(T),
    Overflow,
}

pub type ListenerSender<T> = tokio::sync::mpsc::Sender<ListenerItem<T>>;

pub enum RoomApiCmd {
    /// The JSON text of a variable, whoever may read it.
    Read {
        name: String,
        reply: tokio::sync::oneshot::Sender<Option<String>>,
    },
    /// Set as the Room API: the map's tag rules do not apply.
    Save {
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
        static STARTED_AT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        u64::try_from(STARTED_AT.get_or_init(std::time::Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

pub fn get_or_spawn(app: &AppState, url: &str) -> RoomHandle {
    app.rooms.get_or_spawn(url, || {
        let (tx, rx) = tokio::sync::mpsc::channel(MAILBOX);
        let room = Room::new(url, app.room_config, Box::new(SystemClock));
        tokio::spawn(run(room, rx, app.clone()));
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

struct VariableReload {
    epoch: MapEpoch,
    defs: room_map::Defs,
    saved: HashMap<String, String>,
    redis_recovery: RedisRecovery,
}

impl VariableReload {
    async fn load(app: &AppState, url: &str, epoch: MapEpoch, defs: room_map::Defs) -> Self {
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
        Self { epoch, defs, saved: snapshot.values, redis_recovery }
    }
}

fn apply_variable_reload(
    current_epoch: MapEpoch,
    room_vars: &mut RoomVariables,
    map_warning: &mut Option<&'static str>,
    redis_recovery: &mut RedisRecovery,
    reload: VariableReload,
) -> bool {
    if reload.epoch != current_epoch {
        return false;
    }
    *map_warning = reload.defs.as_ref().err().copied();
    if reload.defs.is_ok() {
        *redis_recovery = reload.redis_recovery;
    }
    room_vars.reload(reload.defs.ok(), reload.saved);
    true
}

/// The writer of a variable sent by a player.
fn player<'a>(room: &'a Room, session: &'a Session) -> Writer<'a> {
    Writer::User {
        name: room.find(&session.info.user_uuid, session.user_id()).map_or("", |u| u.profile.name.as_str()),
        tags: &session.info.tags,
    }
}

/// VariablesManager.setVariable, then the room gets it (each user who may read it, the writer included) and
/// Redis too when it persists.
#[allow(clippy::too_many_arguments)]
fn set_variable(
    vars: &mut RoomVariables,
    app: &AppState,
    url: &str,
    sessions: &Sessions,
    listeners: &mut Listeners<String>,
    writer: Writer<'_>,
    name: &str,
    value: &str,
) -> Result<(), VariableError> {
    let Some(changed) = vars.set(name, value, writer)? else { return Ok(()) };
    if changed.persist {
        app.redis.save_room_variable(url, name, value);
    }
    publish_variable(sessions, listeners, changed.readable_by.as_ref(), name, value);
    Ok(())
}

fn publish_variable(
    sessions: &Sessions,
    listeners: &mut Listeners<String>,
    readable_by: Option<&String>,
    name: &str,
    value: &str,
) {
    listeners.send(name, value.to_owned());
    let frame = wire::sub(pb::sub_message::Message::VariableMessage(pb::VariableMessage {
        name: name.to_owned(),
        value: value.to_owned(),
    }));
    for s in sessions.values() {
        if readable_by.is_none_or(|tag| s.info.tags.contains(tag)) {
            s.push(frame.clone());
        }
    }
}

fn member_join(info: &SessionInfo, name: &str, room: &str) -> String {
    serde_json::json!({"type": "MemberJoin", "data": {"uuid": info.user_uuid, "name": name, "ipAddress": info.ip_address, "roomId": room}}).to_string()
}

struct AdminListener {
    tx: tokio::sync::mpsc::Sender<String>,
    overflow: tokio::sync::watch::Sender<()>,
}

fn send_admin_event(
    tx: &tokio::sync::mpsc::Sender<String>,
    overflow: &tokio::sync::watch::Sender<()>,
    event: String,
) -> bool {
    match tx.try_send(event) {
        Ok(()) => true,
        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
            overflow.send_replace(());
            false
        }
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => false,
    }
}

fn send_admin_events(
    tx: &tokio::sync::mpsc::Sender<String>,
    overflow: &tokio::sync::watch::Sender<()>,
    events: impl IntoIterator<Item = String>,
) -> bool {
    events.into_iter().all(|event| send_admin_event(tx, overflow, event))
}

/// A socket that cannot keep up is told to close, rather than staying connected after it misses an event.
fn tell_admins(admins: &mut Vec<AdminListener>, event: &str) {
    admins.retain(|listener| send_admin_event(&listener.tx, &listener.overflow, event.to_owned()));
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
    pub uuid: String,
    pub name: String,
    pub ip: String,
}

/// Every user in a room of the world (a room whose URL starts with it). None when a room does not answer
/// within a second: a partial list would hide users.
pub async fn world_users(app: &AppState, world: &str) -> Option<Vec<WorldUser>> {
    let asks = app.rooms.live().into_iter().map(|room| async move {
        let (tx, rx) = tokio::sync::oneshot::channel();
        room.send(RoomCmd::Users(tx)).await.ok()?;
        tokio::time::timeout(std::time::Duration::from_secs(1), rx).await.ok()?.ok()
    });
    let mut users = Vec::new();
    for answer in futures_util::future::join_all(asks).await {
        let (url, mut list) = answer?;
        if url.starts_with(world) {
            users.append(&mut list);
        }
    }
    Some(users)
}

/// A room and everything its task owns. Commands run one at a time, in order; I/O runs in other tasks.
struct RoomActor {
    room: Room,
    app: AppState,
    url: String,
    map: Option<MapFile>,
    map_epoch: MapEpoch,
    room_vars: RoomVariables,
    map_warning: Option<&'static str>,
    vars_loaded: std::time::Instant,
    map_reload: JoinSet<VariableReload>,
    redis_recovery: RedisRecovery,
    retries: Vec<(variables::VariableSource, String, String)>,
    // A standalone save would otherwise drop the last strong handle before a follow-up read.
    api_hold: Option<(RoomHandle, tokio::time::Instant)>,
    var_listeners: Listeners<String>,
    event_listeners: Listeners<EventData>,
    variables: AreaVariables,
    admins: Vec<AdminListener>,
    version: i32,
    invitations: Invitations,
    items: std::collections::BTreeMap<i32, String>,
    sessions: Sessions,
    groups_seen: u64,
    group_gauge: i64,
    registry: Arc<ActorRegistry<RoomCmd>>,
    details: serde_json::Value,
    player_variable_scope: PlayerVariableScope,
    refresh_task: Option<tokio::task::JoinHandle<admin::RefreshStep>>,
    pending_refresh_load: Option<(MapEpoch, serde_json::Value)>,
    refresh_again: bool,
}

async fn run(room: Room, mut mailbox: tokio::sync::mpsc::Receiver<RoomCmd>, app: AppState) {
    let room = room;
    let (registry, storage) = (app.rooms.clone(), app.storage.clone());
    let url = room.url().to_owned();
    METRICS.nb_rooms.inc();
    // Like GameRoom.create, the WAM is read before anybody joins.
    let details = room_map::details(&app, &url).await;
    let player_variable_scope = PlayerVariableScope::from_details(&app, &details);
    let dir = details["wamUrl"].as_str().map(|u| crate::map_storage::world_folder(&app.config, u)).unwrap_or_default();
    let map = match room_map::map_ref(&app, &url, &details) {
        Some(map) => Some(MapFile::open(storage.clone(), map, dir, resource_url::ResourceUrl::new(app.clone())).await),
        None => None,
    };
    // Like getVariableManager: the map is read, then the saved values, before anybody joins.
    let defs = room_map::variable_defs_from_details(
        &app,
        &details,
        map.as_ref().and_then(|m| Some((m.rel.as_str(), m.wam.as_ref()?))),
    )
    .await;
    let VariableReload { defs, saved, redis_recovery, .. } = VariableReload::load(&app, &url, MapEpoch(0), defs).await;
    let mut room_vars = RoomVariables::new(defs.as_ref().ok().cloned());
    room_vars.restore(saved);
    let map_warning = defs.err();
    let vars_loaded = std::time::Instant::now();
    // A refused write may come from a map changed since: it is read again (at most every 10 s) and the writes
    // waiting for it are tried again.
    let map_reload: JoinSet<VariableReload> = JoinSet::new();
    let retries: Vec<(variables::VariableSource, String, String)> = Vec::new();
    let var_listeners: Listeners<String> = Listeners::default();
    let event_listeners: Listeners<EventData> = Listeners::default();
    let mut variables = AreaVariables::default();
    // The admin sockets watching this room.
    let admins: Vec<AdminListener> = Vec::new();
    // GameRoom starts at version 1 and increments before notifying users.
    let version = 1i32;
    let invitations = Invitations::default();
    // itemEventMessage: the last state of each item, for those who join later.
    let items: std::collections::BTreeMap<i32, String> = std::collections::BTreeMap::new();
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
        room_vars,
        map_warning,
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
        items,
        sessions,
        groups_seen,
        group_gauge,
        registry,
        details,
        player_variable_scope,
        refresh_task: None,
        pending_refresh_load: None,
        refresh_again: false,
    };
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
                        for (name, value) in saved {
                            if let Some(change) = a.room_vars.recover(&name, &value) {
                                publish_variable(
                                    &a.sessions, &mut a.var_listeners, change.readable_by.as_ref(), &name, &value,
                                );
                            }
                        }
                    }
                    Err(error) => tracing::error!(%error, room = %a.url, "Redis recovery task failed"),
                }
                continue;
            }
            Some(result) = a.map_reload.join_next(), if !a.map_reload.is_empty() => {
                match result {
                    Ok(reload) => {
                        if apply_variable_reload(
                            a.map_epoch, &mut a.room_vars, &mut a.map_warning, &mut a.redis_recovery, reload,
                        ) {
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
        if matches!(
            cmd,
            RoomCmd::Join { .. } | RoomCmd::Api(RoomApiCmd::ListenVariable { .. } | RoomApiCmd::ListenEvent { .. })
        ) {
            // A session or subscription owns the room from here on.
            a.api_hold = None;
        }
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
        METRICS.room_client_left(&self.url);
        Some(session)
    }

    fn leave_session(&mut self, user: UserId) -> Option<Arc<Session>> {
        let changes = self.variables.moved(self.room.position_of(user), None);
        self.room.leave(user, &mut Fanout::new(&mut self.sessions));
        Fanout::new(&mut self.sessions).variables(changes);
        let session = self.remove_session(user)?;
        tell_admins(
            &mut self.admins,
            &serde_json::json!({"type": "MemberLeave", "data": {"uuid": session.info.user_uuid}}).to_string(),
        );
        Some(session)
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
                let mut outcomes = self.map.as_mut().map_or_else(Vec::new, |m| m.finish(done));
                let refresh_load = match (loaded_refresh, &self.pending_refresh_load) {
                    (Some(epoch), Some((pending_epoch, _))) if epoch == *pending_epoch => {
                        self.pending_refresh_load.take()
                    }
                    _ => None,
                };
                if refresh_load.is_some() {
                    outcomes.retain(|o| !matches!(o, map_file::Outcome::Reloaded));
                }
                deliver(outcomes, &self.map, &mut self.variables, &self.room, &mut self.sessions, &self.url);
                if let Some((epoch, details)) = refresh_load
                    && epoch == self.map_epoch
                {
                    self.spawn_reload_metadata(epoch, details);
                }
            }
            Err(error) => {
                tracing::error!(%error, room = %self.url, "map file task failed");
                let outcomes = self.map.as_mut().map_or_else(Vec::new, |m| m.finish_failed());
                deliver(outcomes, &self.map, &mut self.variables, &self.room, &mut self.sessions, &self.url);
                if let Some((epoch, _)) = self.pending_refresh_load
                    && self.map.as_ref().is_none_or(|m| !m.has_refresh_load(epoch))
                {
                    self.pending_refresh_load = None;
                    if std::mem::take(&mut self.refresh_again) {
                        self.request_refresh();
                    }
                }
            }
        }
    }

    pub(super) fn spawn_variable_reload(&mut self) {
        self.vars_loaded = std::time::Instant::now();
        let (app2, url2) = (self.app.clone(), self.url.clone());
        let wam = self.map.as_ref().and_then(|m| Some((m.rel.clone(), m.wam.clone()?)));
        let epoch = self.map_epoch;
        self.map_reload.spawn(async move {
            let defs = room_map::variable_defs(&app2, &url2, wam.as_ref().map(|(rel, wam)| (rel.as_str(), wam))).await;
            VariableReload::load(&app2, &url2, epoch, defs).await
        });
    }

    async fn handle(&mut self, cmd: RoomCmd) {
        match cmd {
            RoomCmd::Connect { session } => self.handle_connect(session),
            RoomCmd::Edit { session, command } => self.handle_edit(session, command),
            cmd @ (RoomCmd::SetAreaVariable { .. } | RoomCmd::Event { .. } | RoomCmd::Variable { .. }) => {
                self.variables(cmd).await
            }
            RoomCmd::Social { session, act } => self.social(session, act).await,
            cmd @ (RoomCmd::Api(_)
            | RoomCmd::AdminListen { .. }
            | RoomCmd::AdminBan { .. }
            | RoomCmd::Refresh
            | RoomCmd::AdminMessage(_)
            | RoomCmd::PlayerVariableGroup(_)
            | RoomCmd::Group(_)
            | RoomCmd::Users(_)
            | RoomCmd::WorldFull
            | RoomCmd::ExternalModule(_)
            | RoomCmd::Describe { .. }) => self.admin(cmd).await,
            RoomCmd::ModeratorTag { space, reply } => {
                let wam = self.map.as_ref().and_then(|m| m.wam.as_ref());
                let _ = reply.send(wam.and_then(|w| w.livekit_room_admin_tag(&self.url, &space)));
            }
            RoomCmd::MapFiles(change) => self.handle_map_files(change),
            RoomCmd::Join { session, request, player_variables } => {
                self.handle_join(session, request, player_variables)
            }
            RoomCmd::Leave { session } => self.handle_leave(session),
            RoomCmd::Move { user, position, viewport } => {
                let from = self.room.position_of(user);
                let mut out = Fanout::new(&mut self.sessions);
                self.room.move_user(user, position, &mut out);
                if let Some(v) = viewport {
                    self.room.set_viewport(user, v, &mut out);
                }
                if from.is_some() {
                    out.variables(self.variables.moved(from, self.room.position_of(user)));
                }
            }
            RoomCmd::MoveDenied { user, origin, viewport } => {
                self.room.set_viewer_origin(user, origin);
                if let Some(v) = viewport {
                    self.room.set_viewport(user, v, &mut Fanout::new(&mut self.sessions));
                }
            }
            RoomCmd::Viewport { user, viewport } => {
                self.room.set_viewport(user, viewport, &mut Fanout::new(&mut self.sessions));
            }
            RoomCmd::Details { user, change } => self.handle_details(user, change),
            RoomCmd::Avatar { user, textures } => {
                self.room.update_avatar(user, textures, &mut Fanout::new(&mut self.sessions));
            }
            RoomCmd::AskPosition { user, target_uuid, target_id, locate } => {
                self.handle_ask_position(user, &target_uuid, target_id, locate);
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
            let latest = m.wam.as_ref().and_then(Wam::last_command_id);
            m.history.after(session.info.last_command_id.as_deref(), latest).into_iter().cloned().collect()
        });
        session.push(wire::direct(pb::server_to_client_message::Message::RoomConnectedMessage(
            pb::RoomConnectedMessage {
                edit_map_commands_array_message: Some(pb::EditMapCommandsArrayMessage { edit_map_commands: commands }),
                tag: session.info.tags.clone(),
                // The front keeps a player out of the areas it may not enter unless it edits the map (93fe50b5d7).
                can_edit: session.info.can_edit,
            },
        )));
    }

    fn handle_edit(&mut self, session: Arc<Session>, command: pb::EditMapCommandMessage) {
        let outcomes = match &mut self.map {
            Some(m) => m.submit(Pending::Edit { session, command }),
            None => {
                vec![Outcome::Edited { session, id: command.id, result: Err("This map cannot be edited".to_owned()) }]
            }
        };
        deliver(outcomes, &self.map, &mut self.variables, &self.room, &mut self.sessions, &self.url);
    }

    fn handle_map_files(&mut self, change: MapChange) {
        let Some(m) = self.map.as_mut().filter(|m| change.concerns(&m.rel)) else { return };
        match change {
            // The users are asked to reload: the file they have is not the one the room now uses.
            MapChange::Replaced(_) => {
                let outcomes = m.submit(Pending::Load { refresh: None });
                deliver(outcomes, &self.map, &mut self.variables, &self.room, &mut self.sessions, &self.url);
            }
            // Like the back: deleteMapMessage, then the connection closes ("Map was deleted.").
            MapChange::Deleted(_) => {
                m.wam = None;
                m.queue.clear();
                m.min_load_seq = m.load_seq;
                self.pending_refresh_load = None;
                if std::mem::take(&mut self.refresh_again) {
                    self.request_refresh();
                }
                let frame =
                    wire::direct(pb::server_to_client_message::Message::DeleteMapMessage(pb::DeleteMapMessage {}));
                for s in self.sessions.values() {
                    s.push(frame.clone());
                    s.end_after_queued();
                }
            }
        }
    }

    fn handle_join(
        &mut self,
        session: Arc<Session>,
        request: wa_core::room::JoinRequest,
        player_variables: Vec<pb::VariableMessage>,
    ) {
        if session.is_disconnecting() || self.player_variable_scope == PlayerVariableScope::Unresolved {
            return;
        }
        let at = (f64::from(request.position.x), f64::from(request.position.y));
        let from =
            request.profile.tab_id.as_deref().and_then(|tab| self.room.position_of_tab(&request.profile.uuid, tab));
        let changes = self.variables.moved(from, Some(at));
        let current = self
            .variables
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
        let joining = session.clone();
        let joined = self.room.join(
            request,
            &mut Fanout {
                sessions: &mut self.sessions,
                joining: Some(session.clone()),
                variables: current,
                room_variables: readable,
                items: self
                    .items
                    .iter()
                    .map(|(id, state)| pb::ItemStateMessage { item_id: *id, state_json: state.clone() })
                    .collect(),
                player_variables,
            },
        );
        if let Some(warning) = self.map_warning {
            joining.push(wire::sub(pb::sub_message::Message::ErrorMessage(pb::ErrorMessage {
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
            old.end();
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
        }
    }

    fn handle_details(&mut self, user: UserId, change: wa_core::user::DetailsChange) {
        // A persisted variable reaches the player's other tabs, as their own (updateDataUserSameUUID).
        if change.variable.as_ref().is_some_and(|v| v.persist)
            && let Some(uuid) = self.room.user(user).map(|u| u.profile.uuid.clone())
        {
            let update = pb::SetPlayerDetailsMessage {
                set_variable: wire::details_to(&change).set_variable,
                ..Default::default()
            };
            for brother in self.room.ids_of(&uuid).into_iter().filter(|b| *b != user) {
                if let Some(s) = self.sessions.get(&brother) {
                    s.push(wire::sub(pb::sub_message::Message::PlayerDetailsUpdatedMessage(
                        pb::PlayerDetailsUpdatedMessage { user_id: brother, details: Some(update.clone()) },
                    )));
                }
            }
        }
        self.room.update_details(user, change, &mut Fanout::new(&mut self.sessions));
    }

    fn handle_ask_position(&self, user: UserId, target_uuid: &str, target_id: Option<i32>, locate: bool) {
        let (Some(target), Some(session)) = (self.room.find(target_uuid, target_id), self.sessions.get(&user)) else {
            return;
        };
        let position = Some(wire::position_to(&target.position));
        session.push(wire::direct(if locate {
            pb::server_to_client_message::Message::LocatePositionMessage(pb::LocatePositionMessage {
                position,
                user_id: target.id,
                user_uuid: target.profile.uuid.clone(),
            })
        } else {
            pb::server_to_client_message::Message::MoveToPositionMessage(pb::MoveToPositionMessage { position })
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
mod admin_listener_tests {
    use super::*;

    #[test]
    fn an_overflowed_admin_snapshot_signals_that_the_socket_must_close() {
        let (tx, mut events) = tokio::sync::mpsc::channel(1);
        tx.try_send("already queued".to_owned()).unwrap();
        let (overflow, overflowed) = tokio::sync::watch::channel(());

        let sent = send_admin_events(&tx, &overflow, ["snapshot member".to_owned()]);

        assert!(!sent, "a partial snapshot must not register as a live listener");
        assert!(overflowed.has_changed().unwrap(), "the socket must learn that its snapshot was incomplete");
        assert_eq!(events.try_recv().unwrap(), "already queued");
        assert!(events.try_recv().is_err());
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

    #[test]
    fn a_stale_map_reload_does_not_replace_current_variable_definitions() {
        let mut room_vars = RoomVariables::new(Some(vec![variable("currentMapOnly")]));
        let mut map_warning = None;

        let applied = apply_variable_reload(
            MapEpoch(2),
            &mut room_vars,
            &mut map_warning,
            &mut RedisRecovery::new(),
            VariableReload {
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
    use crate::map_storage::{MapLock, MapRef};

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
        let map = MapFile::open(
            app.storage.clone(),
            MapRef { path: "maps/a.wam".into(), lock: MapLock::Room(url.clone()) },
            String::new(),
            resource_url::ResourceUrl::new(app.clone()),
        )
        .await;
        RoomActor {
            room,
            registry: app.rooms.clone(),
            app,
            url,
            map: Some(map),
            map_epoch: MapEpoch(1),
            room_vars: RoomVariables::new(None),
            map_warning: None,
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
            items: std::collections::BTreeMap::new(),
            sessions: Sessions::default(),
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
