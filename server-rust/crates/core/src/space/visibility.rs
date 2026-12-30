use super::types::{FilterType, SpaceEvent, SpaceSink, SpaceUser, emit};
use super::{Comm, Space, SpaceUserId};

impl Space {
    pub(super) fn sees(&self, observer: &SpaceUser, target: &SpaceUser) -> bool {
        match self.filter {
            FilterType::AllUsers => true,
            FilterType::LiveStreamingUsers => target.megaphone_state,
            FilterType::LiveStreamingUsersWithFeedback => {
                target.megaphone_state || (observer.megaphone_state && target.attendees_state)
            }
        }
    }

    /// The watchers that see `target`, as observers are now.
    pub(super) fn watchers_seeing(&self, target: &SpaceUser) -> Vec<&str> {
        if self.watchers.is_empty() {
            return Vec::new();
        }
        self.members
            .values()
            .filter(|m| self.watchers.contains(&m.space_user_id) && self.sees(m, target))
            .map(|m| m.space_user_id.as_str())
            .collect()
    }

    pub(super) fn active(&self, u: &SpaceUser) -> bool {
        match self.filter {
            FilterType::AllUsers => true,
            FilterType::LiveStreamingUsers => u.megaphone_state,
            FilterType::LiveStreamingUsersWithFeedback => u.megaphone_state || u.attendees_state,
        }
    }

    /// WebRTCCommunicationStrategy: a watcher is connected to every member that publishes.
    pub(super) fn wants_connection(&self, a: &SpaceUser, b: &SpaceUser) -> bool {
        (self.watchers.contains(&a.space_user_id) && self.active(b))
            || (self.watchers.contains(&b.space_user_id) && self.active(a))
    }

    /// Opens and closes `id`'s connections after it started watching or changed role: a speaker who leaves the
    /// stage is disconnected from the audience, and connected again when back on it.
    pub(super) fn reconcile(&mut self, id: &str, sink: &mut impl SpaceSink) {
        let Some(me) = self.member(id).filter(|_| self.comm == Comm::WebRtc) else { return };
        let plan: Vec<(SpaceUserId, bool)> = self
            .members
            .values()
            .filter(|m| m.space_user_id != id)
            .map(|m| (m.space_user_id.clone(), self.wants_connection(me, m)))
            .collect();
        for (other, want) in plan {
            let have = self.connected(id, &other) || self.connected(&other, id);
            if want && !have {
                self.establish(id, &other, sink);
            } else if !want && have {
                self.disconnect(id, &other, sink);
                self.disconnect(&other, id, sink);
            }
        }
    }

    pub(super) fn connected(&self, a: &str, b: &str) -> bool {
        self.connections.as_ref().is_some_and(|c| c.contains_key(&(a.to_owned(), b.to_owned())))
    }

    /// `u1` is the initiator side's peer: `u2` receives `initiator: true` with sender `u1`.
    pub(super) fn establish(&mut self, u1: &str, u2: &str, sink: &mut impl SpaceSink) {
        self.next_connection += 1;
        let cid = format!("{}-{}", self.id_prefix, self.next_connection);
        let conns = self.connections.as_mut().expect("media space");
        conns.insert((u1.to_owned(), u2.to_owned()), cid.clone());
        conns.insert((u2.to_owned(), u1.to_owned()), cid.clone());
        let (Some(a), Some(b)) = (self.member(u1), self.member(u2)) else { return };
        emit(sink, &[u2], SpaceEvent::WebRtcStart { sender: a, initiator: true, connection_id: &cid });
        emit(sink, &[u1], SpaceEvent::WebRtcStart { sender: b, initiator: false, connection_id: &cid });
    }

    pub(super) fn disconnect_peers(
        &mut self,
        id: &str,
        sink: &mut impl SpaceSink,
        select: impl Fn(&Self, &SpaceUser) -> bool,
    ) {
        // During a switch the old peer-to-peer links are left to the clients, which drop them on finalize.
        if self.comm != Comm::WebRtc {
            return;
        }
        let others: Vec<SpaceUserId> = self
            .members
            .values()
            .filter(|peer| peer.space_user_id != id && select(self, peer))
            .map(|peer| peer.space_user_id.clone())
            .collect();
        for other in others {
            self.disconnect(id, &other, sink);
            self.disconnect(&other, id, sink);
        }
    }

    /// Tells `r` that `s` is gone, if they were connected.
    pub(super) fn disconnect(&mut self, s: &str, r: &str, sink: &mut impl SpaceSink) {
        let conns = self.connections.as_mut().expect("media space");
        if conns.remove(&(s.to_owned(), r.to_owned())).is_none() {
            return;
        }
        if let Some(sender) = self.member(s) {
            emit(sink, &[r], SpaceEvent::WebRtcDisconnect(sender));
        }
    }
}
