use std::collections::BTreeSet;

use super::Space;
use super::types::{SpaceEvent, SpaceSink, SpaceUserId, emit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comm {
    None,
    WebRtc,
    Livekit,
}

impl Comm {
    pub fn name(self) -> &'static str {
        match self {
            Comm::None => "NONE",
            Comm::WebRtc => "WEBRTC",
            Comm::Livekit => "LIVEKIT",
        }
    }
}

/// TransitionPolicy's inputs.
#[derive(Debug, Clone, Copy)]
pub struct MediaConfig {
    /// MAX_USERS_FOR_WEBRTC: above, LiveKit.
    pub max_webrtc: usize,
    /// LiveKit credentials are configured.
    pub livekit: bool,
    /// LIVEKIT_SWITCH_ON_CPU_LIMITATION: a CPU-limited user in a bubble of 3 or more moves it to LiveKit.
    pub switch_on_cpu: bool,
    /// Both the world and the recording backend opted into microphone recording.
    pub auto_recording: bool,
}

impl MediaConfig {
    #[must_use]
    pub fn with_auto_recording(self, enabled: bool) -> Self {
        Self { auto_recording: enabled, ..self }
    }

    /// The world's own threshold (the admin's `maxUsersForWebrtc`) replaces MAX_USERS_FOR_WEBRTC when it has one:
    /// 1 puts every conversation of the world on LiveKit.
    #[must_use]
    pub fn with_world_threshold(self, world: Option<std::num::NonZeroU64>) -> Self {
        match world {
            Some(max) => Self { max_webrtc: usize::try_from(max.get()).unwrap_or(usize::MAX), ..self },
            None => self,
        }
    }
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self { max_webrtc: 4, livekit: false, switch_on_cpu: true, auto_recording: false }
    }
}

/// Back to peer-to-peer this long after the space became small enough (restarted by each change).
pub const LIVEKIT_TO_WEBRTC_MS: u64 = 20_000;
/// The previous strategy is dropped this long after a switch.
pub const FINALIZE_SWITCH_MS: u64 = 5_000;
/// The finalization message travels on a different connection from the LiveKit admin RPC.
const LIVEKIT_DISCONNECT_GRACE_MS: u64 = 1_000;

pub(super) struct NoClock;
impl crate::room::Clock for NoClock {
    fn now_ms(&self) -> u64 {
        0
    }
}

impl Space {
    /// A WebRTC space can reach the switching threshold before credentials are available.
    pub fn needs_livekit(&self) -> bool {
        let n = self.members.len();
        self.comm == Comm::WebRtc
            && ((self.media.auto_recording && n > 0) || n > self.media.max_webrtc || (n > 2 && self.cpu_limited()))
    }

    fn cpu_limited(&self) -> bool {
        self.media.switch_on_cpu && self.members.values().any(|m| m.cpu_limited)
    }

    pub(super) fn wanted(&self) -> Option<Comm> {
        match self.comm {
            Comm::WebRtc if self.media.livekit && self.needs_livekit() => Some(Comm::Livekit),
            Comm::Livekit
                if self.members.len() <= self.media.max_webrtc
                    && !self.recording
                    && !self.cpu_limited()
                    && !self.media.auto_recording =>
            {
                Some(Comm::WebRtc)
            }
            _ => None,
        }
    }

    /// After any change of who is there: to LiveKit at once, back to peer-to-peer after a quiet delay (each
    /// change restarts it). Returns whether the space switched now.
    pub fn evaluate(&mut self, sink: &mut impl SpaceSink) -> bool {
        match self.wanted() {
            Some(Comm::Livekit) => {
                self.back_to_webrtc_at = None;
                self.switch_to(Comm::Livekit, sink);
                true
            }
            Some(Comm::WebRtc) => {
                self.back_to_webrtc_at = Some(self.clock.now_ms() + LIVEKIT_TO_WEBRTC_MS);
                false
            }
            _ => {
                self.back_to_webrtc_at = None;
                false
            }
        }
    }

    /// Forces LiveKit (a recording starts in a peer-to-peer space).
    pub fn ensure_livekit(&mut self, sink: &mut impl SpaceSink) -> bool {
        match self.comm {
            Comm::Livekit => true,
            Comm::WebRtc if self.media.livekit => {
                self.back_to_webrtc_at = None;
                self.switch_to(Comm::Livekit, sink);
                true
            }
            _ => false,
        }
    }

    /// StateLifecycleManager.transitionTo.
    pub(super) fn switch_to(&mut self, next: Comm, sink: &mut impl SpaceSink) {
        self.finish_switch(next, sink);
        let old = self.comm;
        for m in self.meeting_members() {
            emit(sink, &[m.space_user_id.as_str()], SpaceEvent::Switch(m, next));
        }
        self.comm = next;
        match next {
            Comm::Livekit => {
                self.close_livekit_at = None;
                self.invited.clear();
                self.livekit_reconcile(sink);
            }
            Comm::WebRtc => {
                if let Some(c) = &mut self.connections {
                    c.clear();
                }
                self.dropped.clear();
                let ids: Vec<SpaceUserId> = self.watchers.iter().cloned().collect();
                for id in ids {
                    self.reconcile(&id, sink);
                }
            }
            Comm::None => {}
        }
        self.finalize = Some((old, self.clock.now_ms() + FINALIZE_SWITCH_MS));
    }

    /// finalizeSwitchMessage to current media participants: the previous strategy is gone.
    fn finish_switch(&mut self, next: Comm, sink: &mut impl SpaceSink) {
        let Some((old, _)) = self.finalize.take() else { return };
        for m in self.meeting_members() {
            emit(sink, &[m.space_user_id.as_str()], SpaceEvent::FinalizeSwitch(m, old));
        }
        match old {
            Comm::WebRtc => {
                if let Some(c) = &mut self.connections {
                    c.clear();
                }
            }
            Comm::Livekit => {
                self.invited.clear();
                if next != Comm::Livekit && self.room_open {
                    self.close_livekit_at = Some(self.clock.now_ms() + LIVEKIT_DISCONNECT_GRACE_MS);
                }
            }
            Comm::None => {}
        }
    }

    fn close_livekit_room(&mut self, sink: &mut impl SpaceSink) {
        self.close_livekit_at = None;
        if std::mem::take(&mut self.room_open) {
            sink.emit(&[], SpaceEvent::LivekitRoom(false));
        }
    }

    /// The next time `tick` has something to do.
    pub fn next_deadline(&self) -> Option<u64> {
        [self.finalize.map(|(_, at)| at), self.back_to_webrtc_at, self.close_livekit_at].into_iter().flatten().min()
    }

    /// Runs the timers that are due.
    pub fn tick(&mut self, sink: &mut impl SpaceSink) {
        let now = self.clock.now_ms();
        if self.finalize.is_some_and(|(_, at)| at <= now) {
            self.finish_switch(self.comm, sink);
        }
        if self.close_livekit_at.is_some_and(|at| at <= now) {
            self.close_livekit_room(sink);
        }
        if self.back_to_webrtc_at.is_some_and(|at| at <= now) {
            self.back_to_webrtc_at = None;
            if self.wanted() == Some(Comm::WebRtc) {
                self.switch_to(Comm::WebRtc, sink);
            }
        }
    }

    /// The adapter holds the switch timer while room creation is in flight.
    /// Count the grace period from delivery of the invitations.
    pub fn livekit_room_result(&mut self, success: bool, sink: &mut impl SpaceSink) {
        if self.comm != Comm::Livekit || !self.room_open {
            return;
        }
        if success {
            if let Some((Comm::WebRtc, deadline)) = &mut self.finalize {
                *deadline = self.clock.now_ms() + FINALIZE_SWITCH_MS;
            }
        } else {
            // switch_to must finalize the old peer graph before the client installs its replacement.
            self.back_to_webrtc_at = None;
            self.room_open = false;
            self.invited.clear();
            self.switch_to(Comm::WebRtc, sink);
        }
    }

    /// Only current publishers and watchers receive tokens when room creation completes.
    pub fn livekit_invitees(&self) -> impl Iterator<Item = &super::SpaceUser> {
        self.members.values().filter(|m| self.comm == Comm::Livekit && self.invited.contains(&m.space_user_id))
    }

    /// LivekitCommunicationStrategy: once a publisher is there the room opens, and every publisher and watcher
    /// holds an invitation; when the last publisher goes, everyone is disconnected and the room closes.
    pub(super) fn livekit_reconcile(&mut self, sink: &mut impl SpaceSink) {
        // The last member can leave during fallback. The actor then exits before the grace timer fires.
        if self.members.is_empty() && self.comm == Comm::WebRtc {
            self.finish_switch(self.comm, sink);
            self.close_livekit_room(sink);
            return;
        }
        if self.comm != Comm::Livekit {
            return;
        }
        let publishing = self.members.values().any(|m| self.active(m));
        if publishing && !self.room_open {
            self.room_open = true;
            sink.emit(&[], SpaceEvent::LivekitRoom(true));
        }
        let should: BTreeSet<SpaceUserId> = if publishing {
            self.members
                .values()
                .filter(|m| self.active(m) || self.watchers.contains(&m.space_user_id))
                .map(|m| m.space_user_id.clone())
                .collect()
        } else {
            BTreeSet::new()
        };
        let gone: Vec<SpaceUserId> = self.invited.difference(&should).cloned().collect();
        for id in gone {
            self.invited.remove(&id);
            if let Some(m) = self.member(&id) {
                emit(sink, &[id.as_str()], SpaceEvent::LivekitDisconnect(m));
            }
        }
        let new: Vec<SpaceUserId> = should.difference(&self.invited).cloned().collect();
        for id in new {
            if let Some(m) = self.member(&id) {
                emit(sink, &[id.as_str()], SpaceEvent::LivekitInvite(m));
            }
            self.invited.insert(id);
        }
        if !publishing && self.room_open {
            self.server_stops_recording(sink);
            self.close_livekit_room(sink);
        }
    }
}
