//! A room: who is where, who sees whom, and the proximity bubbles.
//!
//! The room is plain synchronous state. It is driven by one owner (an actor in the server) and tells the
//! outside world what happened through the `Sink` port: an event plus the list of recipients, so the adapter
//! can encode each event once and fan it out.

mod groups;
mod visibility;

use std::collections::{HashMap, HashSet};

pub use groups::Group;
use visibility::Zone;

use crate::geometry::{Position, Viewport, ZoneKey, ZoneRect, viewport_zones, zone_of};
use crate::social::{FollowMsg, Follows};
use crate::spatial::Grid;
use crate::user::{AVATAR_VARIABLE, Appearance, Availability, AvatarTextures, DetailsChange, PlayerVariable, Profile};
use crate::viewer_budget::{PeerSnapshot, Seat, ViewerBudgets, ViewerLimits};

pub type UserId = i32;
pub type GroupId = i32;

const AVATAR_SNAPSHOT_MAX_UTF16: usize = 16_384;

/// Time source, for the bubble space names.
pub trait Clock: Send {
    fn now_ms(&self) -> u64;

    fn monotonic_ms(&self) -> u64 {
        self.now_ms()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RoomConfig {
    /// MINIMUM_DISTANCE: two players closer than this start a bubble.
    pub minimum_distance: f64,
    /// GROUP_RADIUS: a player closer than this to the center of a bubble joins it.
    pub group_radius: f64,
    /// MAX_PER_GROUP.
    pub max_per_group: usize,
    pub viewer_budget: Option<ViewerLimits>,
}

impl Default for RoomConfig {
    fn default() -> Self {
        Self { minimum_distance: 64.0, group_radius: 48.0, max_per_group: 4, viewer_budget: None }
    }
}

#[derive(Debug)]
pub struct User {
    pub id: UserId,
    pub profile: Profile,
    pub position: Position,
    pub appearance: Appearance,
    move_version: u64,
    pub group: Option<GroupId>,
    zone: ZoneKey,
    watched: Option<ZoneRect>,
}

impl User {
    fn xy(&self) -> (f64, f64) {
        (f64::from(self.position.x), f64::from(self.position.y))
    }
}

pub enum Event<'a> {
    /// Sent to the joining player only, before anything else about the room.
    RoomJoined(&'a User),
    UserJoined(&'a User),
    UserMoved(&'a User),
    UserLeft(UserId),
    FollowAbort {
        leader: UserId,
        follower: UserId,
    },
    GroupUpdated(&'a Group),
    GroupDeleted(GroupId),
    GroupUsersUpdated(&'a Group),
    DetailsUpdated(UserId, &'a DetailsChange),
    /// The recipient entered a bubble and must join its space.
    JoinGroupSpace(&'a Group),
    /// The recipient left a bubble and must leave its space.
    LeaveGroupSpace(&'a str),
    /// An emote above a player's head.
    Emote(UserId, &'a str),
}

/// Outbound port.
pub trait Sink {
    fn emit(&mut self, recipients: &[UserId], event: Event<'_>);
}

pub struct JoinRequest {
    pub profile: Profile,
    pub position: Position,
    pub availability: Availability,
    pub viewport: Viewport,
    pub chat_id: Option<String>,
    /// The player's public variables, shown to everyone who sees them.
    pub variables: crate::user::VisibleVariables,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Joined {
    pub user_id: UserId,
    /// A previous connection of the same browser tab, removed from the room: its connection must be closed.
    pub replaced: Option<UserId>,
    /// The same user (uuid) was already connected from elsewhere.
    pub duplicate: bool,
}

pub struct Room {
    url: String,
    config: RoomConfig,
    clock: Box<dyn Clock>,
    users: HashMap<UserId, User>,
    users_by_uuid: HashMap<String, HashSet<UserId>>,
    users_by_tab: HashMap<(String, String), UserId>,
    follows: Follows,
    groups: HashMap<GroupId, Group>,
    zones: HashMap<ZoneKey, Zone>,
    viewer_budgets: Option<ViewerBudgets>,
    user_grid: Grid<UserId>,
    group_grid: Grid<GroupId>,
    next_user_id: UserId,
    next_group_id: GroupId,
    groups_created: u64,
}

pub(super) fn emit(sink: &mut impl Sink, to: &[UserId], event: Event<'_>) {
    if !to.is_empty() {
        sink.emit(to, event);
    }
}

impl Room {
    pub fn new(url: impl Into<String>, config: RoomConfig, clock: Box<dyn Clock>) -> Self {
        let cell = config.minimum_distance.max(config.group_radius);
        let viewer_budgets = config.viewer_budget.map(ViewerBudgets::new);
        Self {
            url: url.into(),
            config,
            clock,
            users: HashMap::new(),
            users_by_uuid: HashMap::new(),
            users_by_tab: HashMap::new(),
            follows: Follows::default(),
            groups: HashMap::new(),
            zones: HashMap::new(),
            viewer_budgets,
            user_grid: Grid::new(cell),
            group_grid: Grid::new(cell),
            next_user_id: 1,
            next_group_id: 0,
            groups_created: 0,
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Where everybody is.
    pub fn positions(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.users.values().map(User::xy)
    }

    pub fn position_of(&self, id: UserId) -> Option<(f64, f64)> {
        self.users.get(&id).map(User::xy)
    }

    pub fn position_of_tab(&self, uuid: &str, tab: &str) -> Option<(f64, f64)> {
        let id = self.users_by_tab.get(&(uuid.to_owned(), tab.to_owned()))?;
        self.position_of(*id)
    }

    pub fn user(&self, id: UserId) -> Option<&User> {
        self.users.get(&id)
    }

    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.get(&id)
    }

    /// A player by uuid; `id` picks one connection when the same user is connected twice (askPositionMessage).
    pub fn find(&self, uuid: &str, id: Option<UserId>) -> Option<&User> {
        let ids = self.users_by_uuid.get(uuid)?;
        let id = id.filter(|i| ids.contains(i)).or_else(|| ids.iter().min().copied())?;
        self.users.get(&id)
    }

    /// Every connection of a player (tabs, devices), oldest first.
    pub fn ids_of(&self, uuid: &str) -> Vec<UserId> {
        let mut ids: Vec<UserId> = self.users_by_uuid.get(uuid).into_iter().flatten().copied().collect();
        ids.sort_unstable();
        ids
    }

    pub fn user_count(&self) -> usize {
        self.users.len()
    }

    pub fn group_count(&self) -> usize {
        self.groups.len()
    }

    pub fn groups_created(&self) -> u64 {
        self.groups_created
    }

    pub fn is_empty(&self) -> bool {
        self.users.is_empty()
    }

    /// A player enters the room. They get `RoomJoined`, then what their viewport shows, then their bubble.
    pub fn join(&mut self, req: JoinRequest, sink: &mut impl Sink) -> Joined {
        self.try_join(req, sink, |_, _| true).expect("unconditional admission")
    }

    /// Admit the snapshot before replacing a tab or notifying any observers.
    pub fn try_join(
        &mut self,
        req: JoinRequest,
        sink: &mut impl Sink,
        admit: impl FnOnce(UserId, &JoinRequest) -> bool,
    ) -> Option<Joined> {
        // Ids start at 2, like the back.
        let id = self.next_user_id + 1;
        if !admit(id, &req) {
            return None;
        }
        self.next_user_id = id;
        let tab_key = req.profile.tab_id.clone().map(|tab| (req.profile.uuid.clone(), tab));
        let replaced = tab_key.as_ref().and_then(|k| self.users_by_tab.get(k).copied());
        if let Some(old) = replaced {
            self.leave(old, sink);
        }
        let duplicate = self.users_by_uuid.get(&req.profile.uuid).is_some_and(|s| !s.is_empty());

        let zone = zone_of(f64::from(req.position.x), f64::from(req.position.y));
        let user = User {
            id,
            profile: req.profile,
            position: req.position,
            appearance: Appearance {
                availability: req.availability,
                chat_id: req.chat_id,
                variables: req.variables,
                ..Appearance::default()
            },
            move_version: 0,
            group: None,
            zone,
            watched: None,
        };
        self.users_by_uuid.entry(user.profile.uuid.clone()).or_default().insert(id);
        if let Some(k) = tab_key {
            self.users_by_tab.insert(k, id);
        }
        self.user_grid.set(id, f64::from(user.position.x), f64::from(user.position.y));
        self.users.insert(id, user);
        self.zones.entry(zone).or_default().users.insert(id);
        if let Some(budgets) = &mut self.viewer_budgets {
            budgets.add_viewer(id);
        }

        emit(sink, &[id], Event::RoomJoined(&self.users[&id]));
        self.notify_user_entered(id, None, sink);
        self.set_viewport(id, req.viewport, sink);
        self.update_user_group(id, sink);
        Some(Joined { user_id: id, replaced, duplicate })
    }

    pub fn confirm_follow(&mut self, follower: UserId, leader: UserId, sink: &mut impl Sink) -> Vec<FollowMsg> {
        let messages = self.follows.confirm(follower, leader, &self.group_members(follower));
        self.recheck_former_followers(&messages, sink);
        messages
    }

    /// Snapshot before aborting. Confirmed followers receive individual cancellations,
    /// and a player already following someone else must keep that relationship.
    pub fn pending_follow_recipients(&self, leader: UserId) -> Vec<UserId> {
        let mut members = self.group_members(leader);
        members.retain(|&id| id != leader && !self.follows.is_following(id));
        members
    }

    pub fn abort_follow(&mut self, sender: UserId, leader: UserId, sink: &mut impl Sink) -> Vec<FollowMsg> {
        let messages = self.follows.abort(sender, leader);
        self.recheck_former_followers(&messages, sink);
        messages
    }

    // A follow can hold a bubble together beyond its normal radius. Recheck each former
    // follower once, even if the leader left the bubble earlier by entering a silent zone.
    fn recheck_former_followers(&mut self, messages: &[FollowMsg], sink: &mut impl Sink) {
        for &message in messages {
            if let FollowMsg::Abort { to, follower, .. } = message
                && to == follower
                && self.users.get(&follower).is_some_and(|u| u.group.is_some())
            {
                self.update_user_group(follower, sink);
            }
        }
    }

    pub fn leave(&mut self, id: UserId, sink: &mut impl Sink) {
        if !self.users.contains_key(&id) {
            return;
        }
        let messages = self.follows.left(id);
        for &message in &messages {
            if let FollowMsg::Abort { to, leader, follower } = message {
                emit(sink, &[to], Event::FollowAbort { leader, follower });
            }
        }
        if self.users[&id].group.is_some() {
            self.leave_group(id, sink);
        }
        let user = self.users.remove(&id).expect("checked above");
        self.user_grid.remove(id);
        if let Some(set) = self.users_by_uuid.get_mut(&user.profile.uuid) {
            set.remove(&id);
            if set.is_empty() {
                self.users_by_uuid.remove(&user.profile.uuid);
            }
        }
        if let Some(tab) = &user.profile.tab_id {
            let key = (user.profile.uuid.clone(), tab.clone());
            if self.users_by_tab.get(&key) == Some(&id) {
                self.users_by_tab.remove(&key);
            }
        }
        let watchers = self.zones.get_mut(&user.zone).map_or_else(Vec::new, |zone| {
            zone.users.remove(&id);
            zone.watchers.iter().copied().filter(|watcher| *watcher != id).collect()
        });
        if self.viewer_budgets.is_none() {
            emit(sink, &watchers, Event::UserLeft(id));
        } else {
            for watcher in watchers {
                self.notify_peer_left(watcher, id, sink);
            }
        }
        self.release_zone(user.zone);
        if let Some(rect) = user.watched {
            for z in rect.zones() {
                if let Some(zone) = self.zones.get_mut(&z) {
                    zone.watchers.remove(&id);
                }
                self.release_zone(z);
            }
        }
        if let Some(budgets) = &mut self.viewer_budgets {
            budgets.remove_viewer(id);
        }
        self.recheck_former_followers(&messages, sink);
    }

    pub fn move_user(&mut self, id: UserId, position: Position, sink: &mut impl Sink) {
        let Some(user) = self.users.get_mut(&id) else { return };
        let old_zone = user.zone;
        user.position = position;
        user.move_version = user.move_version.saturating_add(1);
        let new_zone = zone_of(f64::from(position.x), f64::from(position.y));
        self.user_grid.set(id, f64::from(position.x), f64::from(position.y));
        let now_ms = self.clock.monotonic_ms();
        if let Some(budgets) = &mut self.viewer_budgets {
            budgets.set_origin(id, (position.x, position.y), now_ms);
        }
        if new_zone == old_zone {
            let to: Vec<UserId> = self
                .zones
                .get(&new_zone)
                .into_iter()
                .flat_map(|zone| zone.watchers.iter().copied())
                .filter(|watcher| *watcher != id)
                .collect();
            if self.viewer_budgets.is_none() {
                emit(sink, &to, Event::UserMoved(&self.users[&id]));
            } else {
                for watcher in to {
                    self.notify_peer_moved(watcher, id, sink);
                }
            }
        } else {
            self.users.get_mut(&id).expect("checked above").zone = new_zone;
            if let Some(zone) = self.zones.get_mut(&old_zone) {
                zone.users.remove(&id);
            }
            self.zones.entry(new_zone).or_default().users.insert(id);
            self.notify_user_left_zone(id, old_zone, new_zone, sink);
            self.notify_user_entered(id, Some(old_zone), sink);
            self.release_zone(old_zone);
        }
        self.update_user_group(id, sink);
    }

    /// Changes what a player watches. Returns false for an invalid viewport (ignored).
    pub fn set_viewport(&mut self, id: UserId, viewport: Viewport, sink: &mut impl Sink) -> bool {
        let Some((rect, _cropped)) = viewport_zones(&viewport) else { return false };
        let Some(user) = self.users.get_mut(&id) else { return false };
        let old = user.watched.replace(rect);
        if let Some(budgets) = &mut self.viewer_budgets {
            budgets.set_viewport_center(
                id,
                (viewport.left, viewport.top, viewport.right, viewport.bottom),
                self.clock.monotonic_ms(),
            );
        }
        if old == Some(rect) {
            return true;
        }
        for z in rect.zones() {
            if old.is_some_and(|o| o.contains(z)) {
                continue;
            }
            let (users, groups) = {
                let zone = self.zones.entry(z).or_default();
                zone.watchers.insert(id);
                (
                    zone.users.iter().copied().filter(|user| *user != id).collect::<Vec<_>>(),
                    zone.groups.iter().copied().collect::<Vec<_>>(),
                )
            };
            for peer in users {
                self.notify_peer_joined(id, peer, sink);
            }
            for group in groups {
                emit(sink, &[id], Event::GroupUpdated(&self.groups[&group]));
            }
        }
        if let Some(old) = old {
            for z in old.zones() {
                if rect.contains(z) {
                    continue;
                }
                let Some(zone) = self.zones.get_mut(&z) else { continue };
                zone.watchers.remove(&id);
                let (users, groups) = (
                    zone.users.iter().copied().filter(|user| *user != id).collect::<Vec<_>>(),
                    zone.groups.iter().copied().collect::<Vec<_>>(),
                );
                for peer in users {
                    self.notify_peer_left(id, peer, sink);
                }
                for group in groups {
                    emit(sink, &[id], Event::GroupDeleted(group));
                }
                self.release_zone(z);
            }
        }
        true
    }

    pub fn set_viewer_origin(&mut self, id: UserId, point: (i32, i32)) {
        let now_ms = self.clock.monotonic_ms();
        if let Some(budgets) = &mut self.viewer_budgets {
            budgets.set_origin(id, point, now_ms);
        }
    }

    pub fn viewer_budget_deadline_ms(&self) -> Option<u64> {
        self.viewer_budgets.as_ref().and_then(ViewerBudgets::next_deadline)
    }

    pub fn viewer_budget_delay_ms(&self) -> Option<u64> {
        let now_ms = self.clock.monotonic_ms();
        self.viewer_budget_deadline_ms().map(|deadline| deadline.saturating_sub(now_ms))
    }

    pub fn tick_viewer_budgets(&mut self, sink: &mut impl Sink) {
        let now_ms = self.clock.monotonic_ms();
        let due = self.viewer_budgets.as_mut().map_or_else(Vec::new, |budgets| budgets.due_viewers(now_ms));
        for viewer in due {
            let peer_ids = self.viewer_budgets.as_ref().map_or_else(Vec::new, |budgets| budgets.peer_ids(viewer));
            let peers = peer_ids
                .into_iter()
                .filter_map(|user_id| {
                    let user = self.users.get(&user_id)?;
                    Some(PeerSnapshot {
                        user_id,
                        x: f64::from(user.position.x),
                        y: f64::from(user.position.y),
                        moving: user.position.moving,
                        move_version: user.move_version,
                    })
                })
                .collect::<Vec<_>>();
            let Some(tick) = self.viewer_budgets.as_mut().map(|budgets| budgets.tick(viewer, &peers, now_ms)) else {
                continue;
            };
            for change in tick.seat_changes {
                match (change.from, change.to) {
                    (Seat::Out, Seat::Reduced | Seat::Full) => self.emit_peer_joined(viewer, change.user_id, sink),
                    (Seat::Reduced | Seat::Full, Seat::Out) => emit(sink, &[viewer], Event::UserLeft(change.user_id)),
                    _ => {}
                }
            }
            for (peer, version) in tick.moves {
                if let Some(user) = self.users.get(&peer).filter(|user| user.move_version == version) {
                    emit(sink, &[viewer], Event::UserMoved(user));
                }
            }
        }
    }

    pub fn update_details(&mut self, id: UserId, change: DetailsChange, sink: &mut impl Sink) {
        self.update_details_with_expiry(id, change, false, sink);
    }

    pub fn update_details_with_expiry(
        &mut self,
        id: UserId,
        mut change: DetailsChange,
        other_scope_expired: bool,
        sink: &mut impl Sink,
    ) {
        let Some(user) = self.users.get_mut(&id) else { return };
        let was_silent = user.appearance.availability.is_silent();
        let a = &mut user.appearance;
        if change.remove_outline_color == Some(true) {
            a.outline_color = None;
        } else if let Some(color) = change.outline_color {
            a.outline_color = Some(color);
        }
        if change.availability != Availability::UNCHANGED {
            a.availability = change.availability;
        }
        if let Some(show) = change.show_voice_indicator {
            a.show_voice_indicator = show;
        }
        if let Some(chat_id) = &change.chat_id {
            a.chat_id = Some(chat_id.clone());
        }
        if let Some(say) = &change.say {
            a.say = (!say.message.is_empty()).then(|| say.clone());
        }
        if let Some(variable) = &mut change.variable
            && !a.variables.apply(variable, other_scope_expired)
        {
            change.variable = None;
        }
        let is_silent = a.availability.is_silent();
        if change != DetailsChange::default() {
            let to = self.known_watchers(id, self.users[&id].zone);
            emit(sink, &to, Event::DetailsUpdated(id, &change));
        }
        if self.users[&id].group.is_some() && is_silent {
            self.leave_group(id, sink);
        } else if was_silent && !is_silent {
            // Back from a silent status: join whoever is next to us without waiting for a move.
            self.update_user_group(id, sink);
        }
    }

    pub fn update_avatar(&mut self, id: UserId, textures: AvatarTextures, sink: &mut impl Sink) {
        let value = textures.to_json();
        let refresh_snapshot = value.encode_utf16().count() <= AVATAR_SNAPSHOT_MAX_UTF16;
        let Some(user) = self.users.get_mut(&id) else { return };
        user.appearance.variables.set_avatar(value.clone());
        if refresh_snapshot {
            user.profile.textures = textures.to_vec();
        }
        let zone = user.zone;
        let recipients = self.known_watchers(id, zone);
        let change = DetailsChange {
            variable: Some(PlayerVariable {
                name: AVATAR_VARIABLE.to_owned(),
                value,
                public: true,
                persist: false,
                ttl: None,
                scope: 0,
            }),
            ..DetailsChange::default()
        };
        emit(sink, &recipients, Event::DetailsUpdated(id, &change));
        if refresh_snapshot {
            emit(sink, &recipients, Event::UserJoined(&self.users[&id]));
        }
    }

    /// emotePromptMessage: the players who see the actor's zone, not the actor.
    pub fn emote(&self, id: UserId, emote: &str, sink: &mut impl Sink) {
        let Some(user) = self.users.get(&id) else { return };
        let to = self.known_watchers(id, user.zone);
        emit(sink, &to, Event::Emote(id, emote));
    }

    fn known_watchers(&self, id: UserId, zone: ZoneKey) -> Vec<UserId> {
        self.watchers(zone)
            .filter(|w| *w != id && self.viewer_budgets.as_ref().is_none_or(|budgets| budgets.knows(*w, id)))
            .collect()
    }
}
