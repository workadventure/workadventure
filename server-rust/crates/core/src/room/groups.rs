use super::{Event, GroupId, Room, Sink, User, UserId, emit};
use crate::geometry::{ZoneKey, distance, zone_of};

impl User {
    fn available_for_group(&self) -> bool {
        self.group.is_none() && !self.position.moving && !self.appearance.availability.is_silent()
    }
}

pub struct Group {
    pub id: GroupId,
    /// In joining order.
    pub users: Vec<UserId>,
    pub x: f64,
    pub y: f64,
    pub locked: bool,
    /// The space the members join for audio/video.
    pub space_name: String,
    zone: Option<ZoneKey>,
    announced: GroupDescriptor,
}

impl Group {
    /// Observers see whole pixels, while proximity checks use the exact center.
    pub fn pixel_center(&self) -> (i32, i32) {
        (self.x.floor() as i32, self.y.floor() as i32)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GroupDescriptor {
    group_size: usize,
    locked: bool,
    user_ids: Vec<UserId>,
}

impl GroupDescriptor {
    pub(super) fn from_group(group: &Group) -> Self {
        Self { group_size: group.users.len(), locked: group.locked, user_ids: group.users.clone() }
    }

    pub(super) fn differs_beyond_position(&self, newer: &Self) -> bool {
        self.group_size != newer.group_size || self.locked != newer.locked || self.user_ids != newer.user_ids
    }
}

impl Room {
    pub(super) fn refresh_group_descriptor(&mut self, id: GroupId) -> bool {
        let group = self.groups.get_mut(&id).expect("group exists");
        let newer = GroupDescriptor::from_group(group);
        let changed = group.announced.differs_beyond_position(&newer);
        group.announced = newer;
        changed
    }

    /// lockGroupPromptMessage: a locked bubble takes nobody in; those who see its zone are told.
    pub fn lock_group(&mut self, id: UserId, lock: bool, sink: &mut impl Sink) {
        let Some(g) = self.users.get(&id).and_then(|u| u.group) else { return };
        let zone = {
            let Some(group) = self.groups.get_mut(&g) else { return };
            group.locked = lock;
            let Some(zone) = group.zone else { return };
            zone
        };
        if !self.refresh_group_descriptor(g) {
            return;
        }
        let to: Vec<UserId> = self.watchers(zone).collect();
        emit(sink, &to, Event::GroupUpdated(&self.groups[&g]));
    }

    /// The members of the user's bubble, the user included.
    pub fn group_members(&self, id: UserId) -> Vec<UserId> {
        self.users
            .get(&id)
            .and_then(|u| u.group)
            .and_then(|g| self.groups.get(&g))
            .map_or_else(Vec::new, |g| g.users.clone())
    }

    pub(super) fn silent(&self, id: UserId) -> bool {
        self.users[&id].appearance.availability.is_silent()
    }

    /// GameRoom.updateUserGroup.
    pub(super) fn update_user_group(&mut self, id: UserId, sink: &mut impl Sink) {
        if self.config.max_per_group < 2 || self.silent(id) {
            return;
        }
        match self.users[&id].group {
            None => {
                if self.users[&id].position.moving {
                    return;
                }
                match self.closest_available(id) {
                    Some(Closest::Group(g)) => self.group_join(g, id, sink),
                    Some(Closest::User(other)) => self.create_group(vec![id, other], sink),
                    None => {}
                }
            }
            Some(g) => {
                let center = self.group_center(g);
                let radius = self.config.group_radius;
                if distance(self.users[&id].xy(), center) > radius
                    && self.group_heads(g).any(|u| distance(self.users[&u].xy(), center) > radius)
                {
                    self.split_group(g, id, sink);
                }
            }
        }
        if let Some(g) = self.users[&id].group {
            self.group_update_position(g, sink);
            self.search_for_nearby_users(g, sink);
        }
    }

    fn closest_available(&self, id: UserId) -> Option<Closest> {
        let me = self.users[&id].xy();
        let mut best = self.config.minimum_distance.max(self.config.group_radius);
        let mut found = None;
        for other in self.user_grid.query_circle(me.0, me.1, self.config.minimum_distance) {
            let u = &self.users[&other];
            if other == id || !u.available_for_group() {
                continue;
            }
            let d = distance(me, u.xy());
            if d <= best && d <= self.config.minimum_distance {
                best = d;
                found = Some(Closest::User(other));
            }
        }
        for g in self.group_grid.query_circle(me.0, me.1, self.config.group_radius) {
            let group = &self.groups[&g];
            if group.users.len() >= self.config.max_per_group || group.locked {
                continue;
            }
            let d = distance(me, (group.x, group.y));
            if d <= best && d <= self.config.group_radius {
                best = d;
                found = Some(Closest::Group(g));
            }
        }
        found
    }

    fn group_leader(&self, g: GroupId) -> Option<UserId> {
        self.groups[&g].users.iter().copied().find(|u| self.follows.has_followers(*u))
    }

    /// A follower stuck behind an obstacle must not pull the bubble away from its leader.
    fn group_heads(&self, g: GroupId) -> impl Iterator<Item = UserId> + '_ {
        let leader = self.group_leader(g);
        let members = &self.groups[&g].users;
        // A silent leader leaves the bubble without ending the follow. If only followers
        // remain, use all of them so the bubble still has a center (Group.getGroupHeads).
        let is_head = move |u: &UserId| leader == Some(*u) || !self.follows.is_following(*u);
        let only_followers = leader.is_none() && !members.iter().any(is_head);
        members.iter().copied().filter(move |u| only_followers || is_head(u))
    }

    fn split_group(&mut self, g: GroupId, id: UserId, sink: &mut impl Sink) {
        if !self.follows.has_followers(id) {
            self.leave_group(id, sink);
            return;
        }
        let members = &self.groups[&g].users;
        let mut party = vec![id];
        party.extend(members.iter().copied().filter(|u| *u != id && self.follows.follows(*u, id)));
        if members.len() == 3
            && party.len() == 2
            && let Some(other) = members.iter().copied().find(|u| !party.contains(u))
        {
            self.leave_group(other, sink);
            return;
        }
        for &member in &party {
            self.leave_group(member, sink);
        }
        if party.len() > 1 {
            self.create_group(party, sink);
        }
    }

    pub(super) fn group_center(&self, g: GroupId) -> (f64, f64) {
        let (sx, sy, n) = self.group_heads(g).fold((0.0, 0.0, 0.0), |(sx, sy, n), u| {
            let (x, y) = self.users[&u].xy();
            (sx + x, sy + y, n + 1.0)
        });
        (sx / n, sy / n)
    }

    /// When only a leader and distant followers remain, keep their audio space but hide the bubble.
    fn group_zone(&self, g: GroupId, center: (f64, f64)) -> Option<ZoneKey> {
        let members = &self.groups[&g].users;
        if members.len() > 1
            && self
                .group_leader(g)
                .is_some_and(|leader| members.iter().all(|&u| u == leader || self.follows.follows(u, leader)))
            && members.iter().any(|u| distance(self.users[u].xy(), center) > self.config.group_radius)
        {
            return None;
        }
        Some(zone_of(center.0, center.1))
    }

    pub(super) fn create_group(&mut self, members: Vec<UserId>, sink: &mut impl Sink) {
        self.next_group_id += 1;
        self.groups_created += 1;
        let id = self.next_group_id;
        let space_name = format!("{}#{}#{}", self.url, id, self.clock.now_ms());
        self.groups.insert(
            id,
            Group {
                id,
                users: Vec::new(),
                x: 0.0,
                y: 0.0,
                locked: false,
                space_name,
                zone: None,
                announced: GroupDescriptor { group_size: 0, locked: false, user_ids: Vec::new() },
            },
        );
        // The group has no position yet: unlike a later join, nobody is told about its members now (the back's
        // groupUsersUpdate went to a NaN zone). GroupUpdated below carries them.
        for u in members {
            self.groups.get_mut(&id).expect("just inserted").users.push(u);
            self.users.get_mut(&u).expect("member exists").group = Some(id);
            emit(sink, &[u], Event::JoinGroupSpace(&self.groups[&id]));
        }
        self.group_update_position(id, sink);
    }

    pub(super) fn group_join(&mut self, g: GroupId, id: UserId, sink: &mut impl Sink) {
        let group = self.groups.get_mut(&g).expect("group exists");
        group.users.push(id);
        group.announced.user_ids = group.users.clone();
        self.users.get_mut(&id).expect("user exists").group = Some(g);
        let group = &self.groups[&g];
        emit(sink, &[id], Event::JoinGroupSpace(group));
        let Some(zone) = group.zone else { return };
        let to: Vec<UserId> = self.watchers(zone).collect();
        emit(sink, &to, Event::GroupUsersUpdated(group));
    }

    /// Group.leave: `destroying` is set while the group empties itself.
    pub(super) fn group_leave(&mut self, g: GroupId, id: UserId, destroying: bool, sink: &mut impl Sink) {
        self.groups.get_mut(&g).expect("group exists").users.retain(|u| *u != id);
        self.users.get_mut(&id).expect("user exists").group = None;
        if self.groups[&g].users.len() > 1 || (!self.groups[&g].users.is_empty() && self.groups[&g].zone.is_some()) {
            self.group_update_position(g, sink);
        }
        emit(sink, &[id], Event::LeaveGroupSpace(&self.groups[&g].space_name));
        if !destroying {
            let group = self.groups.get_mut(&g).expect("group exists");
            group.announced.user_ids = group.users.clone();
            let Some(zone) = group.zone else { return };
            let to: Vec<UserId> = self.watchers(zone).collect();
            emit(sink, &to, Event::GroupUsersUpdated(&self.groups[&g]));
        }
    }

    /// GameRoom.leaveGroup: a bubble of one is destroyed.
    pub(super) fn leave_group(&mut self, id: UserId, sink: &mut impl Sink) {
        let Some(g) = self.users[&id].group else { return };
        self.group_leave(g, id, false, sink);
        if self.groups[&g].users.len() <= 1 {
            if let Some(zone) = self.groups[&g].zone {
                self.remove_from_zone(g, zone, None, sink);
            }
            for u in self.groups[&g].users.clone() {
                self.group_leave(g, u, true, sink);
            }
            self.groups.remove(&g);
            self.group_grid.remove(g);
        } else {
            self.group_update_position(g, sink);
        }
    }

    fn remove_from_zone(&mut self, g: GroupId, zone: ZoneKey, next: Option<ZoneKey>, sink: &mut impl Sink) {
        if let Some(z) = self.zones.get_mut(&zone) {
            z.groups.remove(&g);
        }
        let gone: Vec<UserId> = self.watchers(zone).filter(|w| next.is_none_or(|z| !self.is_watching(*w, z))).collect();
        emit(sink, &gone, Event::GroupDeleted(g));
        self.release_zone(zone);
    }

    pub(super) fn group_update_position(&mut self, g: GroupId, sink: &mut impl Sink) {
        let (x, y) = self.group_center(g);
        let new_zone = self.group_zone(g, (x, y));
        let group = self.groups.get_mut(&g).expect("group exists");
        let old_zone = group.zone;
        let old_center = group.pixel_center();
        (group.x, group.y, group.zone) = (x, y, new_zone);
        let moved = group.pixel_center() != old_center;
        self.group_grid.set(g, x, y);
        let descriptor_changed = self.refresh_group_descriptor(g);
        if new_zone != old_zone {
            if let Some(zone) = old_zone {
                self.remove_from_zone(g, zone, new_zone, sink);
            }
            if let Some(zone) = new_zone {
                self.zones.entry(zone).or_default().groups.insert(g);
            }
        }
        if let Some(zone) = new_zone
            && (new_zone != old_zone || moved || descriptor_changed)
        {
            let to: Vec<UserId> = self.watchers(zone).collect();
            emit(sink, &to, Event::GroupUpdated(&self.groups[&g]));
        }
    }

    /// Group.searchForNearbyUsers. The back searched the 3x3 zones around zone (i/320, j/320), i.e. always
    /// around the top-left corner of the map (a unit mix-up); this searches the players actually around the
    /// bubble.
    pub(super) fn search_for_nearby_users(&mut self, g: GroupId, sink: &mut impl Sink) {
        // A distant follower hides the bubble, but its leader can still approach another player.
        if self.groups[&g].locked {
            return;
        }
        let radius = self.config.group_radius;
        while self.groups[&g].users.len() < self.config.max_per_group {
            let start = (self.groups[&g].x, self.groups[&g].y);
            let initial_size = self.groups[&g].users.len();
            for u in self.user_grid.query_circle(start.0, start.1, radius) {
                let user = &self.users[&u];
                let center = (self.groups[&g].x, self.groups[&g].y);
                if user.available_for_group() && distance(user.xy(), center) < radius {
                    self.group_join(g, u, sink);
                    self.group_update_position(g, sink);
                    if self.groups[&g].users.len() >= self.config.max_per_group {
                        return;
                    }
                }
            }
            // Each shift admits at least one player and may bring a stationary neighbor into range.
            if self.groups[&g].users.len() == initial_size || start == (self.groups[&g].x, self.groups[&g].y) {
                break;
            }
        }
    }
}

enum Closest {
    User(UserId),
    Group(GroupId),
}

#[cfg(test)]
mod group_descriptor_tests {
    use super::*;

    #[test]
    fn group_descriptor_checks_size_lock_and_ordered_user_ids() {
        let original = GroupDescriptor { group_size: 2, locked: false, user_ids: vec![4, 7] };
        assert!(!original.differs_beyond_position(&original));
        assert!(original.differs_beyond_position(&GroupDescriptor { group_size: 3, ..original.clone() }));
        assert!(original.differs_beyond_position(&GroupDescriptor { locked: true, ..original.clone() }));
        assert!(original.differs_beyond_position(&GroupDescriptor { user_ids: vec![7, 4], ..original }));
    }
}
