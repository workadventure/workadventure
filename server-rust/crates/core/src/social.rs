//! What players do to each other in a room besides moving: following (User.addFollower / delFollower /
//! stopLeading) and meeting invitations with their anti-spam limit (GameRoom.isMeetingInvitationRequestTooHigh).

use std::collections::{BTreeSet, HashMap, VecDeque};

use crate::room::UserId;

/// A follow message for one recipient: (to, leader, follower).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowMsg {
    Confirmation { to: UserId, leader: UserId, follower: UserId },
    Abort { to: UserId, leader: UserId, follower: UserId },
}

#[derive(Debug, Default)]
pub struct Follows {
    /// leader -> followers.
    followers: HashMap<UserId, BTreeSet<UserId>>,
    /// One leader per follower. Bubble positions consult this on every movement.
    following: HashMap<UserId, UserId>,
}

impl Follows {
    pub(crate) fn follows(&self, follower: UserId, leader: UserId) -> bool {
        self.followers.get(&leader).is_some_and(|members| members.contains(&follower))
    }

    pub(crate) fn is_following(&self, user: UserId) -> bool {
        self.following.contains_key(&user)
    }

    pub fn has_followers(&self, leader: UserId) -> bool {
        self.followers.get(&leader).is_some_and(|f| !f.is_empty())
    }

    /// delFollower: both are told.
    fn remove(&mut self, leader: UserId, follower: UserId, out: &mut Vec<FollowMsg>) {
        if self.following.get(&follower).is_some_and(|active| *active != leader) {
            return;
        }
        self.following.remove(&follower);
        if let Some(f) = self.followers.get_mut(&leader) {
            f.remove(&follower);
            if f.is_empty() {
                self.followers.remove(&leader);
            }
        }
        out.push(FollowMsg::Abort { to: leader, leader, follower });
        out.push(FollowMsg::Abort { to: follower, leader, follower });
    }

    fn stop_leading(&mut self, leader: UserId, out: &mut Vec<FollowMsg>) {
        for follower in self.followers.remove(&leader).unwrap_or_default() {
            self.following.remove(&follower);
            out.push(FollowMsg::Abort { to: leader, leader, follower });
            out.push(FollowMsg::Abort { to: follower, leader, follower });
        }
    }

    /// followConfirmationMessage from `follower`. `group` is the follower's group: a member of it already
    /// leading someone else stops (one leader per group). Only the leader is told.
    pub fn confirm(&mut self, follower: UserId, leader: UserId, group: &[UserId]) -> Vec<FollowMsg> {
        if self.follows(follower, leader) {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(current) = group.iter().copied().find(|u| self.has_followers(*u))
            && current != leader
        {
            self.stop_leading(current, &mut out);
        }
        if let Some(previous) = self.following.get(&follower).copied()
            && previous != leader
        {
            self.remove(previous, follower, &mut out);
        }
        // Suppress the switching follower's cancellation, but keep notifications
        // about anyone they used to lead.
        out.retain(
            |m| !matches!(m, FollowMsg::Abort { to, follower: former, .. } if *to == follower && *former == follower),
        );
        self.following.insert(follower, leader);
        self.followers.entry(leader).or_default().insert(follower);
        out.push(FollowMsg::Confirmation { to: leader, leader, follower });
        out
    }

    /// followAbortMessage from `sender` naming `leader`. The leader stops leading (the caller also relays the
    /// abort to the rest of its group, for those who did not accept yet); a follower stops following.
    pub fn abort(&mut self, sender: UserId, leader: UserId) -> Vec<FollowMsg> {
        let mut out = Vec::new();
        if sender == leader {
            self.stop_leading(leader, &mut out);
        } else {
            self.remove(leader, sender, &mut out);
        }
        out
    }

    /// The user left the room: it stops leading and following.
    pub fn left(&mut self, user: UserId) -> Vec<FollowMsg> {
        let mut out = Vec::new();
        self.stop_leading(user, &mut out);
        if let Some(leader) = self.following.get(&user).copied() {
            self.remove(leader, user, &mut out);
        }
        out.retain(|m| !matches!(m, FollowMsg::Abort { to, .. } if *to == user));
        out
    }
}

/// EmoteValidator.isValidEmote: 1 to 32 UTF-16 units, emoji only.
pub fn is_valid_emote(emote: &str) -> bool {
    static EMOJI_ONLY: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = EMOJI_ONLY
        .get_or_init(|| regex::Regex::new(r"^(?:\p{Extended_Pictographic}|\p{Emoji_Component})+$").expect("valid"));
    let len = emote.encode_utf16().count();
    (1..=32).contains(&len) && re.is_match(emote)
}

/// MEETING_INVITATION_REQUEST_WINDOW_MS and the limits of GameRoom.
pub const INVITATION_WINDOW_MS: u64 = 10 * 60 * 1000;
const INVITATIONS_TO_ONE: usize = 3;
const INVITATIONS_IN_ALL: usize = 50;

#[derive(Debug)]
pub struct Invitation {
    pub sender: UserId,
    pub id: String,
}

#[derive(Debug, Default)]
pub struct Invitations {
    /// Each tab displays at most one invitation, from a specific room user.
    visible: HashMap<UserId, Invitation>,
    /// sender uuid -> (when, receiver uuid), oldest first.
    sent: HashMap<String, VecDeque<(u64, String)>>,
    last_sweep_ms: u64,
}

impl Invitations {
    pub fn show(&mut self, recipient: UserId, sender: UserId, invitation_id: &str) {
        self.visible.insert(recipient, Invitation { sender, id: invitation_id.to_owned() });
    }

    /// Older clients return only the sender. New clients also identify the exact invitation.
    pub fn dismiss_from(
        &mut self,
        recipient: UserId,
        senders: &[UserId],
        invitation_id: Option<&str>,
    ) -> Option<Invitation> {
        let current = self.visible.get(&recipient)?;
        if !senders.contains(&current.sender) || invitation_id.is_some_and(|id| id != current.id) {
            return None;
        }
        self.visible.remove(&recipient)
    }

    /// Only invitations still visible from this exact sending tab need a close message.
    pub fn left(&mut self, user: UserId) -> Vec<(UserId, String)> {
        self.visible.remove(&user);
        self.visible
            .extract_if(|_, invite| invite.sender == user)
            .map(|(recipient, invite)| (recipient, invite.id))
            .collect()
    }

    /// Count only accepted sends. Match InviteManager's limits across all tabs in the room.
    pub fn try_send(&mut self, now_ms: u64, sender: &str, receiver: &str) -> bool {
        let recent = |at| now_ms.saturating_sub(at) < INVITATION_WINDOW_MS;
        // A sender may never return. Bound room history without scanning every sender on each request.
        if !recent(self.last_sweep_ms) {
            self.sent.retain(|_, log| log.back().is_some_and(|(at, _)| recent(*at)));
            self.last_sweep_ms = now_ms;
        }
        let log = self.sent.entry(sender.to_owned()).or_default();
        while log.front().is_some_and(|(at, _)| !recent(*at)) {
            log.pop_front();
        }
        let to_one = log.iter().filter(|(_, r)| r == receiver).count();
        if to_one >= INVITATIONS_TO_ONE || log.len() >= INVITATIONS_IN_ALL {
            return false;
        }
        log.push_back((now_ms, receiver.to_owned()));
        true
    }

    /// An accepted invitation clears what its sender sent.
    pub fn clear(&mut self, sender: &str) {
        self.sent.remove(sender);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use FollowMsg::*;

    #[test]
    fn following_tells_the_leader_and_aborting_tells_both() {
        let mut f = Follows::default();
        assert_eq!(f.confirm(2, 1, &[1, 2, 3]), [Confirmation { to: 1, leader: 1, follower: 2 }]);
        assert_eq!(f.confirm(3, 1, &[1, 2, 3]), [Confirmation { to: 1, leader: 1, follower: 3 }]);
        // A follower stops: the leader and that follower hear it.
        assert_eq!(f.abort(3, 1), [Abort { to: 1, leader: 1, follower: 3 }, Abort { to: 3, leader: 1, follower: 3 }]);
        // Somebody follows 4 in the same group: 1 stops leading first.
        let out = f.confirm(3, 4, &[1, 2, 3, 4]);
        assert_eq!(out[..2], [Abort { to: 1, leader: 1, follower: 2 }, Abort { to: 2, leader: 1, follower: 2 }]);
        assert_eq!(out[2], Confirmation { to: 4, leader: 4, follower: 3 });
        // The leader stops: each follower is told, and so is the leader.
        assert_eq!(f.abort(4, 4), [Abort { to: 4, leader: 4, follower: 3 }, Abort { to: 3, leader: 4, follower: 3 }]);
        assert!(!f.has_followers(4));
        // Leaving the room ends it all; the one who left is not written to.
        f.confirm(2, 1, &[1, 2]);
        assert_eq!(f.left(2), [Abort { to: 1, leader: 1, follower: 2 }]);
    }

    #[test]
    fn switching_leaders_in_one_bubble_notifies_the_other_follower() {
        let mut f = Follows::default();
        let group = &[1, 2, 3, 4];
        f.confirm(2, 1, group);
        f.confirm(4, 1, group);
        let messages = f.confirm(2, 3, group);
        assert_eq!(messages.len(), 4);
        assert!(messages.contains(&Abort { to: 1, leader: 1, follower: 2 }));
        assert!(messages.contains(&Abort { to: 1, leader: 1, follower: 4 }));
        assert!(messages.contains(&Abort { to: 4, leader: 1, follower: 4 }));
        assert!(messages.contains(&Confirmation { to: 3, leader: 3, follower: 2 }));
        assert!(f.abort(2, 1).is_empty());
        assert!(f.follows(2, 3));
        assert!(!f.is_following(4));
    }

    #[test]
    fn a_follower_switching_to_a_new_group_leaves_the_old_leader() {
        let mut f = Follows::default();
        f.confirm(2, 1, &[1, 2]);
        assert_eq!(
            f.confirm(2, 3, &[2, 3]),
            [Abort { to: 1, leader: 1, follower: 2 }, Confirmation { to: 3, leader: 3, follower: 2 }]
        );
        assert!(f.abort(2, 1).is_empty());
        assert!(!f.has_followers(1));
        assert!(f.is_following(2));
        assert!(f.left(1).is_empty());
        assert!(f.follows(2, 3));
        f.abort(3, 3);
        assert!(!f.is_following(2));
    }

    #[test]
    fn only_short_emoji_make_an_emote() {
        assert!(is_valid_emote("👋"));
        assert!(is_valid_emote("👍🏽"));
        assert!(!is_valid_emote(""));
        assert!(!is_valid_emote("hello"));
        assert!(!is_valid_emote("👋 hi"));
        assert!(!is_valid_emote(&"👋".repeat(17)));
    }

    #[test]
    fn leaving_closes_only_current_invitations_from_that_connection() {
        let mut invites = Invitations::default();
        invites.show(2, 1, "old");
        invites.show(3, 1, "old");
        invites.show(4, 1, "old");
        invites.show(2, 5, "replacement");
        assert!(invites.left(4).is_empty());
        assert_eq!(invites.left(1), [(3, "old".to_string())]);
        assert!(invites.dismiss_from(3, &[1], Some("old")).is_none());
        assert!(invites.dismiss_from(2, &[5], Some("replacement")).is_some());
        assert!(invites.left(1).is_empty());
    }

    #[test]
    fn invitation_quota_reclaims_idle_senders_without_resetting_recent_limits() {
        let mut invitations = Invitations::default();
        for n in 0..100 {
            assert!(invitations.try_send(0, &n.to_string(), "bob"));
        }
        for _ in 0..3 {
            assert!(invitations.try_send(1, "alice", "bob"));
        }
        assert!(invitations.try_send(INVITATION_WINDOW_MS, "carol", "bob"));
        assert_eq!(invitations.sent.len(), 2);
        assert!(!invitations.try_send(INVITATION_WINDOW_MS, "alice", "bob"));
        assert!(invitations.try_send(INVITATION_WINDOW_MS + 1, "alice", "bob"));
        assert!(invitations.try_send(2 * INVITATION_WINDOW_MS + 1, "dave", "bob"));
        assert_eq!(invitations.sent.len(), 1);
    }

    #[test]
    fn invitation_quota_expires_at_exactly_ten_minutes() {
        let mut invitations = Invitations::default();
        for t in 0..3 {
            assert!(invitations.try_send(t, "alice", "bob"));
        }
        assert!(!invitations.try_send(INVITATION_WINDOW_MS - 1, "alice", "bob"));
        assert!(invitations.try_send(INVITATION_WINDOW_MS - 1, "alice", "carol"));
        assert!(invitations.try_send(INVITATION_WINDOW_MS, "alice", "bob"));
        assert!(!invitations.try_send(INVITATION_WINDOW_MS, "alice", "bob"));
        invitations.clear("alice");
        assert!(invitations.try_send(INVITATION_WINDOW_MS, "alice", "bob"));
    }

    #[test]
    fn invitation_quota_counts_fifty_total_across_recipients_per_sender() {
        let mut invitations = Invitations::default();
        for n in 0..50 {
            assert!(invitations.try_send(0, "alice", &n.to_string()));
        }
        assert!(!invitations.try_send(1, "alice", "another"));
        assert!(invitations.try_send(1, "bob", "another"));
        assert!(invitations.try_send(INVITATION_WINDOW_MS, "alice", "another"));
    }
}
