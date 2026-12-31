//! A space: a set of players sharing presence, events and, for media spaces, peer-to-peer audio/video.

mod media;
mod recording;
mod types;
mod visibility;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use indexmap::IndexMap;
use media::NoClock;
pub use media::{Comm, FINALIZE_SWITCH_MS, LIVEKIT_TO_WEBRTC_MS, MediaConfig};
use recording::MEDIA_PROPERTIES;
pub use recording::{Recording, StartEgress};
use types::emit;
pub use types::{
    ClientField, ClientPatch, DetailsUpdate, FilterType, JoinError, SpaceEvent, SpaceSink, SpaceUser, SpaceUserField,
    SpaceUserId,
};

use crate::space_state::{self, Ctx, SpaceState, StateQuery};
use crate::user::Availability;

pub struct Space {
    pub local_name: String,
    pub filter: FilterType,
    pub properties_to_sync: Vec<String>,
    /// In joining order.
    members: IndexMap<SpaceUserId, SpaceUser>,
    publishers: usize,
    watchers: HashSet<SpaceUserId>,
    metadata: BTreeMap<String, String>,
    state: SpaceState,
    /// Peer-to-peer connections, stored both ways: (a, b) -> connection id. None for a non-media space.
    connections: Option<HashMap<(SpaceUserId, SpaceUserId), String>>,
    /// (watcher, member) links the watcher's front dropped when the member left its list (see follow_lists).
    dropped: HashSet<(SpaceUserId, SpaceUserId)>,
    /// Prefix of the connection ids, unique per space instance.
    id_prefix: String,
    next_connection: u64,
    comm: Comm,
    media: MediaConfig,
    clock: Box<dyn crate::room::Clock>,
    /// LiveKit: who holds an invitation, and whether the room is open (it opens with the first publisher).
    invited: BTreeSet<SpaceUserId>,
    room_open: bool,
    /// After fallback, let clients leave LiveKit before deleting the room.
    close_livekit_at: Option<u64>,
    /// When the space goes back to peer-to-peer, if nothing changes until then.
    back_to_webrtc_at: Option<u64>,
    /// The strategy left behind by the last switch, and when its users drop it.
    finalize: Option<(Comm, u64)>,
    /// A recording is under way: the space stays on LiveKit.
    pub recording: bool,
    session: Option<Recording>,
}

impl Space {
    pub fn has_media_properties(properties: &[String]) -> bool {
        properties.iter().any(|p| MEDIA_PROPERTIES.contains(&p.as_str()))
    }

    /// `id_prefix` must be unique per space instance (connection ids are derived from it).
    pub fn new(local_name: String, filter: FilterType, properties_to_sync: Vec<String>, id_prefix: String) -> Self {
        let media = Self::has_media_properties(&properties_to_sync);
        Self {
            local_name,
            filter,
            properties_to_sync,
            members: IndexMap::new(),
            publishers: 0,
            watchers: HashSet::new(),
            metadata: BTreeMap::new(),
            state: space_state::empty(),
            connections: media.then(HashMap::new),
            dropped: HashSet::new(),
            id_prefix,
            next_connection: 0,
            comm: if media { Comm::WebRtc } else { Comm::None },
            media: MediaConfig::default(),
            clock: Box::new(NoClock),
            invited: BTreeSet::new(),
            room_open: false,
            close_livekit_at: None,
            back_to_webrtc_at: None,
            finalize: None,
            recording: false,
            session: None,
        }
    }

    /// The switch rules and the clock of the timers (the defaults never leave peer-to-peer).
    pub fn configure_media(&mut self, media: MediaConfig, clock: Box<dyn crate::room::Clock>) {
        self.media = media;
        self.clock = clock;
    }

    fn carries_voice_indicator(&self) -> bool {
        self.properties_to_sync
            .iter()
            .any(|property| property == "showVoiceIndicator" || MEDIA_PROPERTIES.contains(&property.as_str()))
    }

    pub fn comm(&self) -> Comm {
        self.comm
    }

    /// Back's Space.isPublishing measures media, independently of who is eligible to connect.
    fn publishing(&self, user: &SpaceUser) -> bool {
        let audio_or_video = user.camera_state || user.microphone_state;
        match self.filter {
            FilterType::AllUsers => audio_or_video || user.screen_sharing_state,
            FilterType::LiveStreamingUsers => user.megaphone_state && (audio_or_video || user.screen_sharing_state),
            FilterType::LiveStreamingUsersWithFeedback => audio_or_video || user.megaphone_state,
        }
    }

    /// Every member counts as a watcher while at least one user publishes.
    pub fn media_counts(&self) -> (usize, usize) {
        (self.publishers, if self.publishers == 0 { 0 } else { self.members.len() })
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    pub fn member(&self, id: &str) -> Option<&SpaceUser> {
        self.members.get(id)
    }

    fn member_mut(&mut self, id: &str) -> Option<&mut SpaceUser> {
        self.members.get_mut(id)
    }

    pub fn is_member(&self, id: &str) -> bool {
        self.member(id).is_some()
    }

    pub fn is_media_participant(&self, id: &str) -> bool {
        self.watchers.contains(id) || self.member(id).is_some_and(|user| self.active(user))
    }

    pub fn member_ids(&self) -> impl Iterator<Item = &str> {
        self.members.keys().map(String::as_str)
    }

    /// CommunicationManager counts filtered members and subscribed listeners once each.
    pub(crate) fn meeting_members(&self) -> impl Iterator<Item = &SpaceUser> {
        self.members.values().filter(|user| self.active(user) || self.watchers.contains(&user.space_user_id))
    }

    pub fn state(&self) -> &SpaceState {
        &self.state
    }

    pub fn join(
        &mut self,
        filter: FilterType,
        mut user: SpaceUser,
        sink: &mut impl SpaceSink,
    ) -> Result<(), JoinError> {
        if filter != self.filter {
            return Err(JoinError::FilterMismatch);
        }
        if self.is_member(&user.space_user_id) {
            return Err(JoinError::AlreadyMember);
        }
        user.show_voice_indicator &= self.carries_voice_indicator();
        self.publishers += usize::from(self.publishing(&user));
        self.members.insert(user.space_user_id.clone(), user);
        let (_, user) = self.members.last().expect("just inserted");
        emit(sink, &self.watchers_seeing(user), SpaceEvent::UserAdded(user));
        Ok(())
    }

    /// Speakers and subscribed listeners need the strategy before their first media signal.
    fn announce_strategy(&self, user: &SpaceUser, sink: &mut impl SpaceSink) {
        if self.comm != Comm::None {
            emit(sink, &[&user.space_user_id], SpaceEvent::Switch(user, self.comm));
        }
    }

    /// Inactive broadcast viewers receive state now and the strategy when they subscribe.
    pub fn after_join(&mut self, id: &str, sink: &mut impl SpaceSink) {
        let Some(user) = self.member(id) else { return };
        emit(sink, &[id], SpaceEvent::StateReplace(&self.state));
        if !self.active(user) {
            return;
        }
        // A policy switch already announces the new strategy to all media participants.
        if self.evaluate(sink) {
            return;
        }
        let Some(user) = self.member(id) else { return };
        if !self.watchers.contains(id) {
            self.announce_strategy(user, sink);
        }
        self.livekit_reconcile(sink);
    }

    /// The member starts watching the space (addSpaceFilterMessage). Returns false if it is not a member.
    pub fn watch(&mut self, id: &str, sink: &mut impl SpaceSink) -> bool {
        if !self.is_member(id) {
            return false;
        }
        if !self.watchers.insert(id.to_owned()) {
            return true;
        }
        let me = self.member(id).expect("checked above");
        let users: Vec<&SpaceUser> = self.members.values().filter(|u| self.sees(me, u)).collect();
        emit(sink, &[id], SpaceEvent::InitUsers(users, &self.metadata));
        if self.evaluate(sink) {
            return true;
        }
        let me = self.member(id).expect("checked above");
        if !self.active(me) {
            self.announce_strategy(me, sink);
        }
        self.reconcile(id, sink);
        self.livekit_reconcile(sink);
        true
    }

    pub fn unwatch(&mut self, id: &str, sink: &mut impl SpaceSink) {
        self.dropped.retain(|(a, b)| a != id && b != id);
        if self.watchers.remove(id) {
            // Drop the peers this filter subscribed to. Viewer-only peers still need our stream.
            self.disconnect_peers(id, sink, Self::active);
            self.livekit_reconcile(sink);
            self.evaluate(sink);
        }
    }

    /// Always succeeds: leaving a space one is not in is not an error for the front.
    pub fn leave(&mut self, id: &str, sink: &mut impl SpaceSink) {
        let was_watching = self.watchers.remove(id);
        self.dropped.retain(|(a, b)| a != id && b != id);
        // Watching or not, its peers are told before it disappears from the members.
        self.disconnect_peers(id, sink, |_, _| true);
        let Some(user) = self.members.shift_remove(id) else { return };
        self.publishers -= usize::from(self.publishing(&user));
        // The back's userRemoved subscribers run before the filtered user list changes.
        if !self.state.raised_hands.is_empty() || !self.state.floor_holders.is_empty() {
            self.update_state(sink, |s| space_state::forget_hand_and_floor(s, id));
        }
        self.forget_annotations(id, sink);
        emit(sink, &self.watchers_seeing(&user), SpaceEvent::UserRemoved(id));
        if let Some(c) = &mut self.connections {
            c.retain(|(a, b), _| a != id && b != id);
        }
        self.invited.remove(id);
        if self.session.as_ref().is_some_and(|r| r.recorder == id) {
            self.server_stops_recording(sink);
        }
        self.livekit_reconcile(sink);
        // Inactive viewers defer promotion on entry and exit. Leaving can still allow a fallback.
        if self.comm == Comm::Livekit || was_watching || self.active(&user) {
            self.evaluate(sink);
        }
    }

    fn forget_annotations(&mut self, id: &str, sink: &mut impl SpaceSink) {
        if self.state.annotations.contains_key(id) {
            self.update_state(sink, |s| {
                s.annotations.remove(id);
            });
        }
    }

    pub fn update_from_client(&mut self, id: &str, patch: &ClientPatch, sink: &mut impl SpaceSink) {
        let Some(index) = self.members.get_index_of(id) else { return };
        let before = self.members[index].clone();
        let applied = self.members[index].apply_client_update(patch);
        if applied.is_empty() {
            return;
        }
        let after = &self.members[index];
        self.publishers = self.publishers - usize::from(self.publishing(&before)) + usize::from(self.publishing(after));
        let active_changed = self.active(after) != self.active(&before);
        let stopped_streaming = before.megaphone_state && !after.megaphone_state;
        let stopped_sharing = before.screen_sharing_state && !after.screen_sharing_state;
        // RaiseHandManager and ScreenAnnotationManager publish their patches synchronously,
        // in that order, before a watcher sees a role change or removal.
        if stopped_streaming && !self.state.floor_holders.is_empty() {
            self.update_state(sink, |s| space_state::stopped_streaming(s, id));
        }
        if stopped_sharing {
            self.forget_annotations(id, sink);
        }
        let changes = self.notify_updated(&before, &applied, sink);
        let promoted = active_changed && !self.active(&before);
        if promoted {
            if self.evaluate(sink) {
                return;
            }
            if !self.watchers.contains(id) {
                self.announce_strategy(&self.members[index], sink);
            }
        }
        self.follow_lists(changes, sink);
        if active_changed {
            self.reconcile(id, sink);
            self.livekit_reconcile(sink);
        }
        let cpu_changed = applied.contains(&SpaceUserField::Client(ClientField::CpuLimited));
        if !promoted && (active_changed || (cpu_changed && self.is_media_participant(id))) {
            self.evaluate(sink);
        }
    }

    pub fn update_from_details(&mut self, id: &str, update: &DetailsUpdate, sink: &mut impl SpaceSink) {
        let Some(before) = self.member(id).cloned() else { return };
        let carries_voice_indicator = self.carries_voice_indicator();
        let user = self.member_mut(id).expect("checked above");
        let mut fields = Vec::new();
        if update.availability != Availability::UNCHANGED && update.availability != user.availability {
            user.availability = update.availability;
            fields.push(SpaceUserField::Availability);
        }
        if let Some(chat_id) = update.chat_id.as_deref()
            && user.chat_id.as_deref() != Some(chat_id)
        {
            user.chat_id = Some(chat_id.to_owned());
            fields.push(SpaceUserField::ChatId);
        }
        if carries_voice_indicator
            && let Some(show) = update.show_voice_indicator
            && user.show_voice_indicator != show
        {
            user.show_voice_indicator = show;
            fields.push(SpaceUserField::ShowVoiceIndicator);
        }
        if let Some(textures) = &update.textures
            && user.textures != textures.as_slice()
        {
            user.textures = textures.to_vec();
            fields.push(SpaceUserField::CharacterTextures);
        }
        if !fields.is_empty() {
            let changes = self.notify_updated(&before, &fields, sink);
            self.follow_lists(changes, sink);
        }
    }

    /// Tells each watcher what the change of `before` means for its user list: an update, an arrival or a
    /// departure. When the watcher is also the target, both roles change together.
    /// A watcher whose own role changed also gains or loses the users it now sees or no longer sees.
    /// Returns who started or stopped seeing whom: (watcher, member, sees now).
    fn notify_updated(
        &self,
        before: &SpaceUser,
        fields: &[SpaceUserField],
        sink: &mut impl SpaceSink,
    ) -> Vec<(SpaceUserId, SpaceUserId, bool)> {
        let id = before.space_user_id.as_str();
        let user = self.member(id).expect("checked by the caller");
        let (mut updated, mut added, mut removed) = (Vec::new(), Vec::new(), Vec::new());
        let mut seen = Vec::new();
        for w in self.members.values().filter(|m| self.watchers.contains(&m.space_user_id)) {
            let observer_before = if w.space_user_id == id { before } else { w };
            match (self.sees(observer_before, before), self.sees(w, user)) {
                (true, true) => updated.push(w.space_user_id.as_str()),
                (false, true) => added.push(w.space_user_id.as_str()),
                (true, false) => removed.push(w.space_user_id.as_str()),
                (false, false) => {}
            }
        }
        emit(sink, &updated, SpaceEvent::UserUpdated(user, fields));
        emit(sink, &added, SpaceEvent::UserAdded(user));
        emit(sink, &removed, SpaceEvent::UserRemoved(id));
        seen.extend(added.iter().map(|w| (w.to_string(), id.to_owned(), true)));
        seen.extend(removed.iter().map(|w| (w.to_string(), id.to_owned(), false)));
        if self.filter == FilterType::LiveStreamingUsersWithFeedback
            && before.megaphone_state != user.megaphone_state
            && self.watchers.contains(id)
        {
            for other in self.members.values().filter(|m| m.space_user_id != id) {
                let o = other.space_user_id.as_str();
                match (self.sees(before, other), self.sees(user, other)) {
                    (false, true) => emit(sink, &[id], SpaceEvent::UserAdded(other)),
                    (true, false) => emit(sink, &[id], SpaceEvent::UserRemoved(o)),
                    _ => continue,
                }
                seen.push((id.to_owned(), o.to_owned(), self.sees(user, other)));
            }
        }
        seen
    }

    /// A front closes its connection to a member that leaves its list, without a word to the server
    /// (SimplePeer, observeUserLeft). When the member comes back into that list, the link is restarted: a
    /// disconnect to both ends (the other end may still hold its side, and a front ignores a start for a peer it
    /// has), then a new connection if one is wanted.
    fn follow_lists(&mut self, changes: Vec<(SpaceUserId, SpaceUserId, bool)>, sink: &mut impl SpaceSink) {
        if self.comm != Comm::WebRtc {
            return;
        }
        for (watcher, member, sees) in changes {
            if watcher == member {
                continue;
            }
            if !sees {
                self.dropped.insert((watcher, member));
                continue;
            }
            if !self.dropped.remove(&(watcher.clone(), member.clone())) {
                continue;
            }
            self.dropped.remove(&(member.clone(), watcher.clone()));
            self.disconnect(&watcher, &member, sink);
            self.disconnect(&member, &watcher, sink);
            let wanted = match (self.member(&watcher), self.member(&member)) {
                (Some(w), Some(m)) => self.wants_connection(w, m),
                _ => false,
            };
            if wanted {
                self.establish(&watcher, &member, sink);
            }
        }
    }

    pub fn update_metadata(&mut self, id: &str, delta: Vec<(String, String)>, sink: &mut impl SpaceSink) {
        if delta.is_empty() || !self.is_member(id) {
            return;
        }
        for (k, v) in &delta {
            self.metadata.insert(k.clone(), v.clone());
        }
        let to: Vec<&str> = self.member_ids().collect();
        emit(sink, &to, SpaceEvent::Metadata(&delta));
    }

    /// A SpaceStateQuery from a member. `new_id` makes the ids of polls, answers and questions.
    pub fn state_query(
        &mut self,
        sender: &str,
        query: StateQuery,
        now: i64,
        new_id: &mut dyn FnMut() -> String,
        sink: &mut impl SpaceSink,
    ) -> Result<(), String> {
        let Some(user) = self.member(sender) else {
            return Err(format!("Could not find user {sender} in space {}", self.local_name));
        };
        let mut next = self.state.clone();
        space_state::apply(
            &mut next,
            &mut Ctx { sender: user, filter: self.filter, members: &self.members, now, new_id },
            query,
        )?;
        self.set_state(next, sink);
        Ok(())
    }

    /// The only way the state changes: every member, watching or not, gets the difference.
    // ponytail: a whole copy per change, like the TypeScript server; patch ops built by each rule if polls grow big.
    fn update_state(&mut self, sink: &mut impl SpaceSink, change: impl FnOnce(&mut SpaceState)) {
        let mut next = self.state.clone();
        change(&mut next);
        self.set_state(next, sink);
    }

    fn set_state(&mut self, next: SpaceState, sink: &mut impl SpaceSink) {
        if next == self.state {
            return;
        }
        let before = std::mem::replace(&mut self.state, next);
        let to: Vec<&str> = self.member_ids().collect();
        emit(sink, &to, SpaceEvent::StatePatch { before: &before, after: &self.state });
    }

    /// meetingConnectionRestartMessage. Peer-to-peer: the requester becomes the initiator of a new connection
    /// with `peer`. LiveKit (no peer needed): a fresh invitation.
    pub fn restart_connection(
        &mut self,
        requester: &str,
        peer: Option<&str>,
        connection_id: Option<&str>,
        sink: &mut impl SpaceSink,
    ) {
        if self.comm == Comm::Livekit {
            // A fresh invitation (new token) for the one whose connection broke.
            if let Some(user) = self.member(requester).filter(|_| self.invited.contains(requester)) {
                emit(sink, &[requester], SpaceEvent::LivekitInvite(user));
            }
            return;
        }
        let (Some(conns), Some(peer)) = (&self.connections, peer) else { return };
        let (Some(user), Some(other)) = (self.member(requester), self.member(peer)) else { return };
        if requester == peer || !self.wants_connection(user, other) {
            return;
        }
        let existing = conns
            .get(&(requester.to_owned(), peer.to_owned()))
            .or_else(|| conns.get(&(peer.to_owned(), requester.to_owned())));
        match existing {
            Some(existing) if connection_id.is_some_and(|c| c != existing) => {}
            _ => self.establish(peer, requester, sink),
        }
    }
}
