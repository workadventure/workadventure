use std::collections::HashSet;

use super::{Event, GroupId, Room, Sink, UserId, emit};
use crate::geometry::ZoneKey;
use crate::viewer_budget::{MoveDelivery, Seat};

#[derive(Debug, Default)]
pub(super) struct Zone {
    pub(super) users: HashSet<UserId>,
    pub(super) groups: HashSet<GroupId>,
    pub(super) watchers: HashSet<UserId>,
}

impl Zone {
    pub(super) fn is_unused(&self) -> bool {
        self.users.is_empty() && self.groups.is_empty() && self.watchers.is_empty()
    }
}

impl Room {
    pub(super) fn emit_peer_joined(&self, viewer: UserId, peer: UserId, sink: &mut impl Sink) {
        let Some(user) = self.users.get(&peer) else { return };
        emit(sink, &[viewer], Event::UserJoined(user));
        if self.viewer_budgets.as_ref().and_then(|budgets| budgets.seat(viewer, peer)) == Some(Seat::Reduced)
            && user.position.moving
        {
            emit(sink, &[viewer], Event::UserMoved(user));
        }
    }

    pub(super) fn notify_peer_joined(&mut self, viewer: UserId, peer: UserId, sink: &mut impl Sink) {
        if let Some(budgets) = &mut self.viewer_budgets {
            let change = budgets.enter_peer(viewer, peer, self.clock.monotonic_ms());
            if change.is_some_and(|change| change.to.in_scene()) {
                self.emit_peer_joined(viewer, peer, sink);
            }
        } else {
            self.emit_peer_joined(viewer, peer, sink);
        }
    }

    pub(super) fn notify_peer_left(&mut self, viewer: UserId, peer: UserId, sink: &mut impl Sink) {
        let known = if let Some(budgets) = &mut self.viewer_budgets {
            budgets.leave_peer(viewer, peer, self.clock.monotonic_ms()).is_some()
        } else {
            true
        };
        if known {
            emit(sink, &[viewer], Event::UserLeft(peer));
        }
    }

    pub(super) fn notify_peer_moved(&mut self, viewer: UserId, peer: UserId, sink: &mut impl Sink) {
        let Some(user) = self.users.get(&peer) else { return };
        let (version, moving) = (user.move_version, user.position.moving);
        let delivery = self.viewer_budgets.as_mut().map(|budgets| budgets.move_peer(viewer, peer, version, moving));
        if delivery.is_none() || delivery == Some(MoveDelivery::Immediate) {
            emit(sink, &[viewer], Event::UserMoved(&self.users[&peer]));
        }
    }

    pub(super) fn watchers(&self, z: ZoneKey) -> impl Iterator<Item = UserId> + '_ {
        self.zones.get(&z).into_iter().flat_map(|zone| zone.watchers.iter().copied())
    }

    pub(super) fn is_watching(&self, watcher: UserId, z: ZoneKey) -> bool {
        self.zones.get(&z).is_some_and(|zone| zone.watchers.contains(&watcher))
    }

    pub(super) fn release_zone(&mut self, z: ZoneKey) {
        if self.zones.get(&z).is_some_and(Zone::is_unused) {
            self.zones.remove(&z);
        }
    }

    /// The user is now in its zone (coming from `from`): watchers who also saw the old zone see a move, the
    /// others a newcomer.
    pub(super) fn notify_user_entered(&mut self, id: UserId, from: Option<ZoneKey>, sink: &mut impl Sink) {
        let (moved, joined): (Vec<UserId>, Vec<UserId>) = {
            let user = &self.users[&id];
            self.watchers(user.zone)
                .filter(|watcher| *watcher != id)
                .partition(|watcher| from.is_some_and(|zone| self.is_watching(*watcher, zone)))
        };
        if self.viewer_budgets.is_none() {
            let user = &self.users[&id];
            emit(sink, &moved, Event::UserMoved(user));
            emit(sink, &joined, Event::UserJoined(user));
            return;
        }
        for viewer in moved {
            self.notify_peer_moved(viewer, id, sink);
        }
        for viewer in joined {
            self.notify_peer_joined(viewer, id, sink);
        }
    }

    pub(super) fn notify_user_left_zone(&mut self, id: UserId, from: ZoneKey, to: ZoneKey, sink: &mut impl Sink) {
        let left: Vec<UserId> = self.watchers(from).filter(|w| *w != id && !self.is_watching(*w, to)).collect();
        if self.viewer_budgets.is_none() {
            emit(sink, &left, Event::UserLeft(id));
            return;
        }
        for viewer in left {
            self.notify_peer_left(viewer, id, sink);
        }
    }
}
