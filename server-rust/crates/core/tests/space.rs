//! Space state rules (raise hand, floor, polls, questions) and who sees whom in a space with feedback.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use wa_core::room::Clock;
use wa_core::space::{
    ClientField, ClientPatch, Comm, DetailsUpdate, FilterType, MediaConfig, Space, SpaceEvent, SpaceSink, SpaceUser,
    SpaceUserField,
};
use wa_core::space_state::{SpaceState, StateQuery};
use wa_core::user::{Availability, AvatarTextures, Texture};

#[derive(Default)]
struct Rec {
    /// (recipients, event) in order.
    events: Vec<(Vec<String>, String)>,
    /// The two most recent state patches, in delivery order.
    previous_state: Option<SpaceState>,
    state: Option<SpaceState>,
    user_updates: Vec<(Vec<String>, SpaceUser)>,
}

impl SpaceSink for Rec {
    fn emit(&mut self, to: &[&str], event: SpaceEvent<'_>) {
        let mut to: Vec<String> = to.iter().map(|s| s.to_string()).collect();
        to.sort();
        let what = match event {
            SpaceEvent::UserAdded(u) => format!("add {}", u.space_user_id),
            SpaceEvent::UserUpdated(u, fields) => {
                self.user_updates.push((fields.iter().map(|field| field.path().to_owned()).collect(), u.clone()));
                format!("update {}", u.space_user_id)
            }
            SpaceEvent::UserRemoved(id) => format!("remove {id}"),
            SpaceEvent::InitUsers(users, _) => {
                let ids: Vec<&str> = users.iter().map(|u| u.space_user_id.as_str()).collect();
                format!("init {}", ids.join(","))
            }
            SpaceEvent::StatePatch { after, .. } => {
                self.previous_state = self.state.replace(after.clone());
                "patch".to_owned()
            }
            SpaceEvent::Switch(_, c) => format!("switch {}", c.name()),
            SpaceEvent::FinalizeSwitch(_, c) => format!("finalize {}", c.name()),
            SpaceEvent::LivekitRoom(open) => format!("room {}", if open { "open" } else { "close" }),
            other => format!("{other:?}").split(['(', ' ']).next().unwrap_or_default().to_owned(),
        };
        self.events.push((to, what));
    }
}

impl Rec {
    fn take(&mut self) -> Vec<(Vec<String>, String)> {
        std::mem::take(&mut self.events)
    }

    fn take_user_updates(&mut self) -> Vec<(Vec<String>, SpaceUser)> {
        std::mem::take(&mut self.user_updates)
    }
}

fn user(id: &str) -> SpaceUser {
    SpaceUser {
        space_user_id: id.into(),
        name: format!("name of {id}"),
        uuid: format!("uuid-{id}"),
        ..SpaceUser::default()
    }
}

fn texture(id: &str, url: &str) -> Texture {
    Texture { id: id.into(), url: url.into() }
}

fn client_patch(entries: &[(ClientField, bool)]) -> ClientPatch {
    ClientPatch::new(entries.iter().copied())
}

fn space(filter: FilterType) -> Space {
    Space::new("s".into(), filter, vec![], "i".into())
}

fn query(space: &mut Space, sink: &mut Rec, sender: &str, q: StateQuery) -> Result<(), String> {
    let mut n = 0;
    space.state_query(
        sender,
        q,
        1_000,
        &mut || {
            n += 1;
            format!("id{n}")
        },
        sink,
    )
}

fn to(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_hand_queue_keeps_its_order_and_forgets_who_leaves() {
    let mut s = space(FilterType::AllUsers);
    let mut r = Rec::default();
    for id in ["a", "b", "c"] {
        s.join(FilterType::AllUsers, user(id), &mut r).unwrap();
    }
    for id in ["b", "a", "b"] {
        query(&mut s, &mut r, id, StateQuery::RaiseHand(true)).unwrap();
    }
    let hands: Vec<&str> = s.state().raised_hands.iter().map(|e| e.space_user_id.as_str()).collect();
    assert_eq!(hands, ["b", "a"]);
    // Raising twice changed nothing, so it sent nothing; every member got the two real changes.
    let patches: Vec<_> = r.take().into_iter().filter(|(_, e)| e == "patch").collect();
    assert_eq!(patches, vec![(to(&["a", "b", "c"]), "patch".to_owned()); 2]);

    s.leave("b", &mut r);
    assert_eq!(r.take().last().unwrap(), &(to(&["a", "c"]), "patch".to_owned()));
    assert_eq!(s.state().raised_hands.len(), 1);
}

#[test]
fn only_speakers_and_admins_manage_the_floor_of_a_broadcast() {
    let f = FilterType::LiveStreamingUsers;
    let mut s = space(f);
    let mut r = Rec::default();
    let mut speaker = user("speaker");
    speaker.megaphone_state = true;
    let mut admin = user("admin");
    admin.tags = vec!["admin".into()];
    for u in [speaker, admin, user("guest"), user("other")] {
        s.join(f, u, &mut r).unwrap();
    }
    query(&mut s, &mut r, "guest", StateQuery::RaiseHand(true)).unwrap();
    let refused = query(&mut s, &mut r, "other", StateQuery::LowerHand("guest".into()));
    assert_eq!(refused.unwrap_err(), "Only a speaker or an admin can manage the floor");

    query(&mut s, &mut r, "speaker", StateQuery::GiveFloor("guest".into())).unwrap();
    assert!(s.state().raised_hands.is_empty());
    assert_eq!(s.state().floor_holders[0].space_user_id.as_str(), "guest");
    assert_eq!(s.state().floor_holders[0].name, "name of guest");

    // On stage, the promoted guest still cannot hand the floor around, but may give it back.
    let mut on_air = user("guest");
    on_air.megaphone_state = true;
    s.update_from_client("guest", &client_patch(&[(ClientField::MegaphoneState, on_air.megaphone_state)]), &mut r);
    assert!(query(&mut s, &mut r, "guest", StateQuery::GiveFloor("other".into())).is_err());
    assert!(query(&mut s, &mut r, "admin", StateQuery::GiveFloor("nobody".into())).is_err());

    // Leaving the stage ends the floor.
    s.update_from_client("guest", &client_patch(&[(ClientField::MegaphoneState, false)]), &mut r);
    assert!(s.state().floor_holders.is_empty());
}

#[test]
fn a_speaker_without_a_floor_grant_can_stop_and_leave_without_patching_questions() {
    let filter = FilterType::LiveStreamingUsers;
    let mut room = space(filter);
    let mut sink = Rec::default();
    let host = SpaceUser { megaphone_state: true, ..user("host") };
    room.join(filter, host, &mut sink).unwrap();
    room.join(filter, user("guest"), &mut sink).unwrap();
    query(&mut room, &mut sink, "guest", StateQuery::AskQuestion("When?".into())).unwrap();
    let before = room.state().clone();
    sink.take();

    room.update_from_client("host", &client_patch(&[(ClientField::MegaphoneState, false)]), &mut sink);
    room.leave("host", &mut sink);
    assert_eq!(room.state(), &before);
    assert!(kinds(&mut sink, "patch").is_empty());
}

#[test]
fn broadcast_cleanup_patches_reach_every_member_before_watchers_lose_the_speaker() {
    for leave in [false, true] {
        let filter = FilterType::LiveStreamingUsers;
        let mut s = space(filter);
        let mut r = Rec::default();
        let host = SpaceUser { megaphone_state: true, ..user("host") };
        let guest = SpaceUser { megaphone_state: true, screen_sharing_state: true, ..user("guest") };
        for member in [host, guest, user("audience")] {
            s.join(filter, member, &mut r).unwrap();
        }
        s.watch("host", &mut r);
        query(&mut s, &mut r, "host", StateQuery::GiveFloor("guest".into())).unwrap();
        query(&mut s, &mut r, "guest", StateQuery::SetScreenAnnotationOthersAllowed(true)).unwrap();
        r.take();

        let recipients = if leave {
            s.leave("guest", &mut r);
            to(&["audience", "host"])
        } else {
            let patch = client_patch(&[(ClientField::MegaphoneState, false), (ClientField::ScreenSharingState, false)]);
            s.update_from_client("guest", &patch, &mut r);
            to(&["audience", "guest", "host"])
        };
        assert_eq!(
            r.take(),
            vec![
                (recipients.clone(), "patch".to_owned()),
                (recipients, "patch".to_owned()),
                (to(&["host"]), "remove guest".to_owned()),
            ]
        );
        let first = r.previous_state.unwrap();
        assert!(first.floor_holders.is_empty());
        assert!(first.annotations.contains_key("guest"));
        let state = r.state.unwrap();
        assert!(state.floor_holders.is_empty());
        assert!(state.annotations.is_empty());
    }
}

#[test]
fn in_a_proximity_space_anyone_moderates_and_nobody_holds_the_floor() {
    let mut s = space(FilterType::AllUsers);
    let mut r = Rec::default();
    s.join(FilterType::AllUsers, user("a"), &mut r).unwrap();
    s.join(FilterType::AllUsers, user("b"), &mut r).unwrap();
    query(&mut s, &mut r, "b", StateQuery::RaiseHand(true)).unwrap();
    query(&mut s, &mut r, "a", StateQuery::GiveFloor("b".into())).unwrap();
    assert!(s.state().raised_hands.is_empty() && s.state().floor_holders.is_empty());
}

#[test]
fn shared_text_limits_count_utf16_units_and_do_not_split_emoji() {
    let mut s = space(FilterType::AllUsers);
    let mut r = Rec::default();
    let mut author = user("a");
    author.name = format!("{}😀", "a".repeat(255));
    s.join(FilterType::AllUsers, author, &mut r).unwrap();
    let poll = |question, answer| StateQuery::CreatePoll {
        question: "😀".repeat(question),
        kind: "open".into(),
        answers: vec!["😀".repeat(answer), "no".into()],
        max_selections: 1,
    };
    r.take();
    for invalid in [poll(171, 1), poll(1, 121), StateQuery::AskQuestion("😀".repeat(251))] {
        assert!(query(&mut s, &mut r, "a", invalid).is_err());
    }
    assert!(s.state().polls.is_empty() && s.state().questions.is_empty());
    assert!(r.take().is_empty());
    query(&mut s, &mut r, "a", poll(170, 120)).unwrap();
    let created = s.state().polls.values().next().unwrap();
    assert_eq!(created.sender_name.as_ref().unwrap().as_str(), "a".repeat(255));
    let id = created.id.to_string();
    let close = |length| StateQuery::ClosePoll { poll_id: id.clone(), closing_message: Some("😀".repeat(length)) };
    assert!(query(&mut s, &mut r, "a", close(251)).is_err());
    assert!(s.state().polls[&id].end.is_none());
    query(&mut s, &mut r, "a", close(250)).unwrap();
    query(&mut s, &mut r, "a", StateQuery::AskQuestion("😀".repeat(250))).unwrap();
    let question = s.state().questions.values().next().unwrap();
    assert_eq!(question.sender_name.as_ref().unwrap().as_str(), "a".repeat(255));
}

#[test]
fn polls_belong_to_their_creator_and_close_once() {
    let mut s = space(FilterType::AllUsers);
    let mut r = Rec::default();
    s.join(FilterType::AllUsers, user("a"), &mut r).unwrap();
    s.join(FilterType::AllUsers, user("b"), &mut r).unwrap();
    let poll = |max| StateQuery::CreatePoll {
        question: "Lunch?".into(),
        kind: "open".into(),
        answers: vec!["yes".into(), "no".into()],
        max_selections: max,
    };
    assert!(query(&mut s, &mut r, "a", poll(3)).is_err());
    assert!(query(&mut s, &mut r, "a", poll(0)).is_err());
    r.take();
    query(&mut s, &mut r, "a", poll(1)).unwrap();
    let p = s.state().polls.values().next().unwrap().clone();
    assert_eq!(p.sender_id.as_str(), "uuid-a");
    let (id, yes) = (p.id.to_string(), p.answers[0].id.to_string());

    let vote = |ids: Vec<String>| StateQuery::VotePoll { poll_id: id.clone(), answer_ids: ids };
    assert!(query(&mut s, &mut r, "b", vote(vec!["nope".into()])).is_err());
    assert!(query(&mut s, &mut r, "b", vote(vec![yes.clone(), yes.clone()])).is_err());
    query(&mut s, &mut r, "b", vote(vec![yes.clone()])).unwrap();
    assert_eq!(s.state().polls[&id].votes["uuid-b"].answer_ids[0].as_str(), yes);
    query(&mut s, &mut r, "b", vote(vec![])).unwrap();
    assert!(s.state().polls[&id].votes.is_empty());

    let close = |who: &str, s: &mut Space, r: &mut Rec| {
        let q = StateQuery::ClosePoll { poll_id: id.clone(), closing_message: Some("thanks".into()) };
        query(s, r, who, q)
    };
    assert_eq!(close("b", &mut s, &mut r).unwrap_err(), "Only poll creators can close a poll");
    close("a", &mut s, &mut r).unwrap();
    let closed_at = s.state().polls[&id].end.clone();
    close("a", &mut s, &mut r).unwrap();
    assert_eq!(s.state().polls[&id].end, closed_at);
    assert_eq!(query(&mut s, &mut r, "b", vote(vec![yes])).unwrap_err(), "This poll is closed");

    assert!(query(&mut s, &mut r, "b", StateQuery::DeletePoll(id.clone())).is_err());
    query(&mut s, &mut r, "a", StateQuery::DeletePoll(id)).unwrap();
    assert!(s.state().polls.is_empty());
    // Refused and idle queries sent nothing: create, vote, unvote, close, delete.
    assert_eq!(r.take().len(), 5);
}

#[test]
fn questions_are_upvoted_by_others_and_answered_by_moderators() {
    let mut s = space(FilterType::AllUsers);
    let mut r = Rec::default();
    let mut admin = user("admin");
    admin.tags = vec!["admin".into()];
    for u in [user("a"), user("b"), admin] {
        s.join(FilterType::AllUsers, u, &mut r).unwrap();
    }
    assert!(query(&mut s, &mut r, "a", StateQuery::AskQuestion(String::new())).is_err());
    assert!(query(&mut s, &mut r, "a", StateQuery::AskQuestion("x".repeat(501))).is_err());
    query(&mut s, &mut r, "a", StateQuery::AskQuestion("Why?".into())).unwrap();
    let id = s.state().questions.keys().next().unwrap().clone();
    let upvote = |up| StateQuery::UpvoteQuestion { question_id: id.clone(), upvoted: up };
    assert!(query(&mut s, &mut r, "a", upvote(true)).is_err());
    query(&mut s, &mut r, "b", upvote(true)).unwrap();
    assert_eq!(s.state().questions[&id].upvotes["uuid-b"], 1_000);

    assert!(query(&mut s, &mut r, "b", StateQuery::AnswerQuestion(id.clone())).is_err());
    query(&mut s, &mut r, "admin", StateQuery::AnswerQuestion(id.clone())).unwrap();
    assert_eq!(s.state().questions[&id].answer.as_ref().unwrap().moderator_id.as_str(), "uuid-admin");
    assert!(query(&mut s, &mut r, "b", upvote(false)).is_err());

    assert!(query(&mut s, &mut r, "b", StateQuery::DeleteQuestion(id.clone())).is_err());
    query(&mut s, &mut r, "admin", StateQuery::DeleteQuestion(id)).unwrap();
    assert!(s.state().questions.is_empty());
}

#[test]
fn the_kind_is_checked_against_the_schema() {
    let mut s = space(FilterType::AllUsers);
    let mut r = Rec::default();
    s.join(FilterType::AllUsers, user("a"), &mut r).unwrap();
    assert!(query(&mut s, &mut r, "a", StateQuery::SetKind("party".into())).is_err());
    query(&mut s, &mut r, "a", StateQuery::SetKind("area".into())).unwrap();
    assert_eq!(s.state().kind.map(|k| k.to_string()).as_deref(), Some("area"));
    assert!(query(&mut s, &mut r, "ghost", StateQuery::RaiseHand(true)).is_err());
}

#[test]
fn with_feedback_the_audience_only_sees_the_speakers() {
    let f = FilterType::LiveStreamingUsersWithFeedback;
    let mut s = space(f);
    let mut r = Rec::default();
    let mut speaker = user("s");
    speaker.megaphone_state = true;
    let mut l1 = user("l1");
    l1.attendees_state = true;
    let mut l2 = user("l2");
    l2.attendees_state = true;
    for u in [speaker, l1, l2.clone(), user("off")] {
        s.join(f, u, &mut r).unwrap();
    }
    for id in ["s", "l1", "l2", "off"] {
        s.watch(id, &mut r);
    }
    let inits: Vec<_> = r.take().into_iter().filter(|(_, e)| e.starts_with("init")).collect();
    assert_eq!(
        inits,
        vec![
            (to(&["s"]), "init s,l1,l2".to_owned()),
            (to(&["l1"]), "init s".to_owned()),
            (to(&["l2"]), "init s".to_owned()),
            (to(&["off"]), "init s".to_owned()),
        ]
    );

    // Only the speaker already had l2 in its list. Everyone else, including l2, needs a full add.
    l2.megaphone_state = true;
    s.update_from_client("l2", &client_patch(&[(ClientField::MegaphoneState, l2.megaphone_state)]), &mut r);
    assert_eq!(
        r.take(),
        vec![
            (to(&["s"]), "update l2".to_owned()),
            (to(&["l1", "l2", "off"]), "add l2".to_owned()),
            (to(&["l2"]), "add l1".to_owned()),
        ]
    );

    // A demoted speaker loses itself and the other attendee exactly once.
    s.update_from_client("l2", &client_patch(&[(ClientField::MegaphoneState, false)]), &mut r);
    assert_eq!(
        r.take(),
        vec![
            (to(&["s"]), "update l2".to_owned()),
            (to(&["l1", "l2", "off"]), "remove l2".to_owned()),
            (to(&["l2"]), "remove l1".to_owned()),
        ]
    );
    s.update_from_client("l2", &client_patch(&[(ClientField::MegaphoneState, true)]), &mut r);
    r.take();

    // A listener leaving is only news to the speakers.
    s.leave("l1", &mut r);
    assert_eq!(r.take(), vec![(to(&["l2", "s"]), "remove l1".to_owned())]);
}

#[test]
fn the_audience_is_connected_to_a_speaker_only_while_on_stage() {
    let f = FilterType::LiveStreamingUsers;
    let mut s = Space::new("s".into(), f, vec!["cameraState".into(), "screenSharingState".into()], "i".into());
    let mut r = Rec::default();
    let mut speaker = user("a");
    speaker.megaphone_state = true;
    let mut other_speaker = user("c");
    other_speaker.megaphone_state = true;
    for u in [speaker.clone(), other_speaker, user("d")] {
        s.join(f, u, &mut r).unwrap();
    }
    for id in ["a", "c", "d"] {
        s.watch(id, &mut r);
    }
    let p2p = |r: &mut Rec| -> Vec<(Vec<String>, String)> {
        r.take().into_iter().filter(|(_, e)| e.starts_with("WebRtc")).collect()
    };
    // Every watcher is linked to each speaker: a-c, d-a, d-c, each announced to both ends.
    assert_eq!(p2p(&mut r).len(), 6);

    // a leaves the stage: its link to the listener closes, the one to the other speaker stays.
    speaker.megaphone_state = false;
    s.update_from_client("a", &client_patch(&[(ClientField::MegaphoneState, speaker.megaphone_state)]), &mut r);
    assert_eq!(
        p2p(&mut r),
        vec![(to(&["d"]), "WebRtcDisconnect".to_owned()), (to(&["a"]), "WebRtcDisconnect".to_owned())]
    );
    // Back on stage: a new link to the listener, and the one the other speaker dropped (a had left its list)
    // is restarted.
    speaker.megaphone_state = true;
    s.update_from_client("a", &client_patch(&[(ClientField::MegaphoneState, speaker.megaphone_state)]), &mut r);
    assert_eq!(
        p2p(&mut r),
        vec![
            (to(&["a"]), "WebRtcDisconnect".to_owned()),
            (to(&["c"]), "WebRtcDisconnect".to_owned()),
            (to(&["a"]), "WebRtcStart".to_owned()),
            (to(&["c"]), "WebRtcStart".to_owned()),
            (to(&["a"]), "WebRtcStart".to_owned()),
            (to(&["d"]), "WebRtcStart".to_owned()),
        ]
    );
}

#[test]
fn a_member_back_in_a_list_gets_a_new_link_since_the_front_closed_the_old_one() {
    let f = FilterType::LiveStreamingUsersWithFeedback;
    let mut s = Space::new("s".into(), f, vec!["cameraState".into(), "screenSharingState".into()], "i".into());
    let mut r = Rec::default();
    let mut a = user("a");
    a.megaphone_state = true;
    a.attendees_state = true;
    let mut bob = user("bob");
    bob.attendees_state = true;
    for u in [a.clone(), bob] {
        s.join(f, u, &mut r).unwrap();
    }
    s.watch("a", &mut r);
    s.watch("bob", &mut r);
    r.take();

    // a leaves the stage but stays in the audience: bob no longer lists it and its front drops the link,
    // so nothing is sent about the connection...
    a.megaphone_state = false;
    s.update_from_client("a", &client_patch(&[(ClientField::MegaphoneState, a.megaphone_state)]), &mut r);
    let events = r.take();
    assert!(events.iter().any(|(to, e)| e == "remove a" && to.contains(&"bob".to_owned())), "{events:?}");
    assert!(!events.iter().any(|(_, e)| e.starts_with("WebRtc")), "{events:?}");
    // ...and back on stage, the link is restarted on both sides, once.
    a.megaphone_state = true;
    s.update_from_client("a", &client_patch(&[(ClientField::MegaphoneState, a.megaphone_state)]), &mut r);
    let p2p: Vec<_> = r.take().into_iter().filter(|(_, e)| e.starts_with("WebRtc")).collect();
    assert_eq!(
        p2p,
        vec![
            (to(&["a"]), "WebRtcDisconnect".to_owned()),
            (to(&["bob"]), "WebRtcDisconnect".to_owned()),
            (to(&["a"]), "WebRtcStart".to_owned()),
            (to(&["bob"]), "WebRtcStart".to_owned()),
        ]
    );
}

#[derive(Clone, Default)]
struct TestClock(Arc<AtomicU64>);
impl Clock for TestClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// A bubble with LiveKit available above 4 users, its clock, and its members joined and watching.
fn bubble(ids: &[&str]) -> (Space, Rec, TestClock) {
    let f = FilterType::AllUsers;
    let mut s = Space::new("s".into(), f, vec!["cameraState".into(), "microphoneState".into()], "i".into());
    let clock = TestClock::default();
    s.configure_media(MediaConfig { livekit: true, ..MediaConfig::default() }, Box::new(clock.clone()));
    let mut r = Rec::default();
    for id in ids {
        enter(&mut s, &mut r, id);
    }
    (s, r, clock)
}

fn enter(s: &mut Space, r: &mut Rec, id: &str) {
    s.join(FilterType::AllUsers, user(id), r).unwrap();
    s.after_join(id, r);
    s.watch(id, r);
}

fn kinds(r: &mut Rec, prefix: &str) -> Vec<(Vec<String>, String)> {
    r.take().into_iter().filter(|(_, e)| e.starts_with(prefix)).collect()
}

#[test]
fn a_fifth_user_moves_the_bubble_to_livekit_and_it_comes_back_after_a_quiet_delay() {
    let (mut s, mut r, clock) = bubble(&["a", "b", "c", "d"]);
    assert_eq!(s.comm(), Comm::WebRtc);
    r.take();

    // The fifth: everyone is told, the room opens, everyone is invited.
    enter(&mut s, &mut r, "e");
    let events = r.take();
    let switches: Vec<_> = events.iter().filter(|(_, e)| e == "switch LIVEKIT").collect();
    assert_eq!(switches.len(), 5);
    assert!(events.iter().any(|(_, e)| e == "room open"));
    assert_eq!(events.iter().filter(|(_, e)| e == "LivekitInvite").count(), 5);
    assert!(events.iter().all(|(_, e)| e != "switch WEBRTC"), "the joiner is told once");
    // 5 s later the clients drop their peer-to-peer links.
    clock.0.store(5_000, Ordering::SeqCst);
    s.tick(&mut r);
    assert_eq!(kinds(&mut r, "finalize").len(), 5);

    // Two leave: still LiveKit for 20 s, and each change restarts the delay.
    s.leave("e", &mut r);
    clock.0.store(15_000, Ordering::SeqCst);
    s.leave("d", &mut r);
    assert_eq!(s.next_deadline(), Some(35_000));
    clock.0.store(34_999, Ordering::SeqCst);
    s.tick(&mut r);
    assert_eq!(s.comm(), Comm::Livekit);
    clock.0.store(35_000, Ordering::SeqCst);
    s.tick(&mut r);
    assert_eq!(s.comm(), Comm::WebRtc);
    let events = r.take();
    assert_eq!(events.iter().filter(|(_, e)| e == "switch WEBRTC").count(), 3);
    // a-b, a-c, b-c, each announced to both ends.
    assert_eq!(events.iter().filter(|(_, e)| e == "WebRtcStart").count(), 6);
    clock.0.store(40_000, Ordering::SeqCst);
    s.tick(&mut r);
    let events = r.take();
    assert_eq!(events.iter().filter(|(_, e)| e == "finalize LIVEKIT").count(), 3);
    assert!(!events.iter().any(|(_, e)| e == "room close"));
    assert_eq!(s.next_deadline(), Some(41_000));
    clock.0.store(41_000, Ordering::SeqCst);
    s.tick(&mut r);
    assert_eq!(kinds(&mut r, "room close").len(), 1);
    assert_eq!(s.next_deadline(), None);
}

#[test]
fn going_on_or_off_air_restarts_the_webrtc_fallback_delay() {
    for on_air in [true, false] {
        let filter = FilterType::LiveStreamingUsers;
        let clock = TestClock::default();
        let mut s = Space::new("stage".into(), filter, vec!["cameraState".into()], "i".into());
        s.configure_media(
            MediaConfig { max_webrtc: 2, livekit: true, ..MediaConfig::default() },
            Box::new(clock.clone()),
        );
        let mut r = Rec::default();
        for id in ["host", "guest", "viewer"] {
            let mut member = user(id);
            member.megaphone_state = id == "host" || (id == "guest" && !on_air);
            s.join(filter, member, &mut r).unwrap();
            s.after_join(id, &mut r);
            s.watch(id, &mut r);
        }
        assert_eq!(s.comm(), Comm::Livekit);
        s.leave("viewer", &mut r);
        clock.0.store(5_000, Ordering::SeqCst);
        s.tick(&mut r);
        assert_eq!(s.next_deadline(), Some(20_000));

        clock.0.store(19_000, Ordering::SeqCst);
        s.update_from_client("guest", &client_patch(&[(ClientField::MegaphoneState, on_air)]), &mut r);
        clock.0.store(20_000, Ordering::SeqCst);
        s.tick(&mut r);
        assert_eq!(s.comm(), Comm::Livekit);
        assert_eq!(s.next_deadline(), Some(39_000));
        clock.0.store(39_000, Ordering::SeqCst);
        s.tick(&mut r);
        assert_eq!(s.comm(), Comm::WebRtc);
    }
}

#[test]
fn the_last_departure_during_fallback_closes_livekit_without_waiting_for_another_tick() {
    let (mut space, mut events, clock) = bubble(&["a", "b", "c", "d", "e"]);
    space.leave("e", &mut events);
    clock.0.store(20_000, Ordering::SeqCst);
    space.tick(&mut events);
    assert_eq!(space.comm(), Comm::WebRtc);
    events.take();

    for id in ["a", "b", "c"] {
        space.leave(id, &mut events);
    }
    assert!(!events.take().iter().any(|(_, event)| event == "room close"));
    space.leave("d", &mut events);
    assert_eq!(events.take().iter().filter(|(_, event)| event == "room close").count(), 1);
    assert_eq!(space.next_deadline(), None);

    enter(&mut space, &mut events, "f");
    clock.0.store(25_000, Ordering::SeqCst);
    space.tick(&mut events);
    assert_eq!(space.comm(), Comm::WebRtc);
    assert!(!events.take().iter().any(|(_, event)| event.starts_with("room ")));
}

#[test]
fn a_room_waiting_for_clients_to_disconnect_is_reusable_or_closed_on_last_departure() {
    for rejoin in [true, false] {
        let (mut space, mut events, clock) = bubble(&["a", "b", "c", "d", "e"]);
        space.leave("e", &mut events);
        for now in [20_000, 25_000] {
            clock.0.store(now, Ordering::SeqCst);
            space.tick(&mut events);
        }
        assert!(kinds(&mut events, "room close").is_empty());
        if rejoin {
            enter(&mut space, &mut events, "e");
            assert_eq!(space.comm(), Comm::Livekit);
            let signals = events.take();
            assert_eq!(signals.iter().filter(|(_, e)| e == "LivekitInvite").count(), 5);
            assert!(!signals.iter().any(|(_, e)| e.starts_with("room ")));
        } else {
            for id in ["a", "b", "c", "d"] {
                space.leave(id, &mut events);
            }
            assert_eq!(kinds(&mut events, "room close").len(), 1);
            assert_eq!(space.next_deadline(), None);
        }
        clock.0.store(30_000, Ordering::SeqCst);
        space.tick(&mut events);
        assert!(kinds(&mut events, "room close").is_empty());
    }
}

#[test]
fn a_rejoin_during_fallback_reuses_the_livekit_room() {
    let (mut space, mut events, clock) = bubble(&["a", "b", "c", "d", "e"]);
    space.leave("e", &mut events);
    clock.0.store(20_000, Ordering::SeqCst);
    space.tick(&mut events);
    assert_eq!(space.comm(), Comm::WebRtc);
    events.take();
    clock.0.store(22_000, Ordering::SeqCst);
    enter(&mut space, &mut events, "e");
    assert_eq!(space.comm(), Comm::Livekit);
    clock.0.store(27_000, Ordering::SeqCst);
    space.tick(&mut events);
    let messages = events.take();
    assert_eq!(messages.iter().filter(|(_, e)| e == "LivekitInvite").count(), 5);
    assert!(!messages.iter().any(|(_, e)| e.starts_with("room ")), "{messages:?}");
}

#[test]
fn slice_b_avatar_textures_are_bounded_and_serialize_in_order() {
    assert!(AvatarTextures::new(Vec::new()).is_none());

    let textures = vec![texture("eyes", "/eyes.png"), texture("body", "/body.png")];
    let avatar = AvatarTextures::new(textures.clone()).unwrap();
    assert_eq!(avatar.as_slice(), textures);
    assert_eq!(avatar.to_vec(), textures);
    assert_eq!(avatar.to_json(), r#"[{"id":"eyes","url":"/eyes.png"},{"id":"body","url":"/body.png"}]"#);

    let seven = (0..7).map(|n| texture(&format!("id{n}"), &format!("/{n}.png"))).collect();
    assert_eq!(AvatarTextures::new(seven).unwrap().as_slice().len(), 7);
    let eight = (0..8).map(|n| texture(&format!("id{n}"), &format!("/{n}.png"))).collect();
    assert!(AvatarTextures::new(eight).is_none());
}

#[test]
fn slice_b_space_avatar_replaces_textures_and_emits_typed_fields() {
    let mut s = Space::new("s".into(), FilterType::AllUsers, vec!["showVoiceIndicator".into()], "i".into());
    let mut r = Rec::default();
    let mut a = user("a");
    a.textures = vec![texture("old", "/old.png")];
    s.join(FilterType::AllUsers, a, &mut r).unwrap();
    s.join(FilterType::AllUsers, user("b"), &mut r).unwrap();
    s.watch("b", &mut r);
    r.take();
    r.take_user_updates();

    let textures = vec![texture("eyes", "/eyes.png"), texture("body", "/body.png")];
    let update = DetailsUpdate {
        availability: Availability::ONLINE,
        chat_id: Some("chat-1".into()),
        show_voice_indicator: Some(true),
        textures: Some(AvatarTextures::new(textures.clone()).unwrap()),
    };
    s.update_from_details("a", &update, &mut r);

    let member = s.member("a").unwrap();
    assert_eq!(member.textures, textures);
    assert_eq!(member.availability, Availability::ONLINE);
    assert_eq!(member.chat_id.as_deref(), Some("chat-1"));
    assert!(member.show_voice_indicator);
    assert_eq!(r.take(), vec![(to(&["b"]), "update a".to_owned())]);
    let updates = r.take_user_updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].0, ["availabilityStatus", "chatID", "showVoiceIndicator", "characterTextures"]);
    assert_eq!(updates[0].1.textures, textures);

    let next_textures = vec![texture("hat", "/hat.png")];
    s.update_from_details(
        "a",
        &DetailsUpdate {
            textures: Some(AvatarTextures::new(next_textures.clone()).unwrap()),
            ..DetailsUpdate::default()
        },
        &mut r,
    );
    assert_eq!(s.member("a").unwrap().textures, next_textures);
    assert_eq!(r.take_user_updates()[0].0, ["characterTextures"]);
    r.take();

    s.update_from_details(
        "a",
        &DetailsUpdate { textures: Some(AvatarTextures::new(next_textures).unwrap()), ..DetailsUpdate::default() },
        &mut r,
    );
    assert!(r.take().is_empty());
    assert!(r.take_user_updates().is_empty());
}

#[test]
fn slice_b_space_masks_map_all_fields_and_client_patches_reject_read_only_paths() {
    for field in SpaceUserField::ALL {
        assert_eq!(SpaceUserField::from_path(field.path()), Some(field));
    }
    for field in [
        ClientField::MicrophoneState,
        ClientField::CameraState,
        ClientField::ScreenSharingState,
        ClientField::MegaphoneState,
        ClientField::AttendeesState,
        ClientField::CpuLimited,
        ClientField::CameraHeld,
        ClientField::MicrophoneHeld,
    ] {
        assert_eq!(ClientField::from_path(field.path()), Some(field));
        assert_eq!(SpaceUserField::from_path(field.path()), Some(SpaceUserField::Client(field)));
    }
    for path in ["availabilityStatus", "chatID", "showVoiceIndicator", "characterTextures", "name", "uuid"] {
        assert_eq!(ClientField::from_path(path), None, "{path} is not client-writable");
    }

    let (mut s, mut r, _clock) = bubble(&["a", "b"]);
    r.take();
    let patch = client_patch(&[
        (ClientField::CameraState, false),
        (ClientField::CameraState, true),
        (ClientField::MicrophoneState, true),
    ]);
    s.update_from_client("a", &patch, &mut r);

    let member = s.member("a").unwrap();
    assert!(member.camera_state);
    assert!(member.microphone_state);
    let updates = r.take_user_updates();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].0, ["cameraState", "microphoneState"]);
}

#[test]
fn slice_b_voice_indicator_updates_only_video_spaces() {
    let media_properties = ["showVoiceIndicator", "cameraState", "microphoneState", "screenSharingState"];
    for property in media_properties {
        let mut s = Space::new("s".into(), FilterType::AllUsers, vec![property.into()], "i".into());
        let mut r = Rec::default();
        s.join(FilterType::AllUsers, user("a"), &mut r).unwrap();
        s.watch("a", &mut r);
        r.take();

        s.update_from_details(
            "a",
            &DetailsUpdate { show_voice_indicator: Some(true), ..DetailsUpdate::default() },
            &mut r,
        );

        assert!(s.member("a").unwrap().show_voice_indicator, "property {property}");
        assert_eq!(r.take(), vec![(to(&["a"]), "update a".to_owned())]);
    }

    for properties in [Vec::new(), vec!["megaphoneState".to_owned()]] {
        let mut s = Space::new("s".into(), FilterType::AllUsers, properties, "i".into());
        let mut r = Rec::default();
        s.join(FilterType::AllUsers, user("a"), &mut r).unwrap();
        s.watch("a", &mut r);
        r.take();

        s.update_from_details(
            "a",
            &DetailsUpdate { show_voice_indicator: Some(true), ..DetailsUpdate::default() },
            &mut r,
        );

        assert!(!s.member("a").unwrap().show_voice_indicator);
        assert!(r.take().is_empty());
    }
}

#[test]
fn a_member_tells_the_others_which_devices_their_status_holds_off() {
    let (mut s, mut r, _clock) = bubble(&["a", "b"]);
    r.take();
    // Away mode: the camera a wants on is held, the microphone a turned off is not.
    let mut a = user("a");
    a.camera_held = true;
    s.update_from_client(
        "a",
        &client_patch(&[(ClientField::CameraHeld, a.camera_held), (ClientField::MicrophoneHeld, a.microphone_held)]),
        &mut r,
    );
    assert!(r.take().iter().any(|(to, e)| e == "update a" && to.contains(&"b".to_owned())));
    // Back: the hold is lifted, and b is told again.
    s.update_from_client("a", &client_patch(&[(ClientField::CameraHeld, false)]), &mut r);
    assert!(r.take().iter().any(|(to, e)| e == "update a" && to.contains(&"b".to_owned())));
}

#[test]
fn a_recording_or_a_slow_computer_keeps_livekit() {
    let (mut s, mut r, clock) = bubble(&["a", "b", "c"]);
    // A CPU-limited member in a bubble of 3: LiveKit.
    let mut a = user("a");
    a.cpu_limited = true;
    s.update_from_client("a", &client_patch(&[(ClientField::CpuLimited, a.cpu_limited)]), &mut r);
    assert_eq!(s.comm(), Comm::Livekit);
    // Recording: the space stays on LiveKit whatever happens.
    s.recording = true;
    a.cpu_limited = false;
    s.update_from_client("a", &client_patch(&[(ClientField::CpuLimited, a.cpu_limited)]), &mut r);
    assert_eq!(s.next_deadline(), Some(5_000), "only the finalize timer");
    clock.0.store(60_000, Ordering::SeqCst);
    s.tick(&mut r);
    assert_eq!(s.comm(), Comm::Livekit);
}

#[test]
fn a_livekit_room_opens_with_its_first_publisher_and_closes_with_its_last() {
    let f = FilterType::LiveStreamingUsers;
    let mut s = Space::new("s".into(), f, vec!["cameraState".into()], "i".into());
    s.configure_media(
        MediaConfig { max_webrtc: 1, livekit: true, ..MediaConfig::default() },
        Box::new(TestClock::default()),
    );
    let mut r = Rec::default();
    for id in ["l1", "l2"] {
        s.join(f, user(id), &mut r).unwrap();
        s.after_join(id, &mut r);
        s.watch(id, &mut r);
    }
    assert_eq!(s.comm(), Comm::Livekit);
    // Only listeners: no room, nobody invited.
    assert!(r.take().iter().all(|(_, e)| e != "room open" && e != "LivekitInvite"));
    let mut speaker = user("sp");
    speaker.megaphone_state = true;
    s.join(f, speaker, &mut r).unwrap();
    s.after_join("sp", &mut r);
    let events = r.take();
    assert!(events.iter().any(|(_, e)| e == "room open"));
    assert_eq!(events.iter().filter(|(_, e)| e == "LivekitInvite").count(), 3);
    // The speaker leaves: the listeners are disconnected and the room closes.
    s.leave("sp", &mut r);
    let events = r.take();
    assert_eq!(events.iter().filter(|(_, e)| e == "LivekitDisconnect").count(), 2);
    assert!(events.iter().any(|(_, e)| e == "room close"));
}

#[test]
fn a_recording_moves_to_livekit_follows_its_egress_and_only_its_recorder_stops_it() {
    let (mut s, mut r, _clock) = bubble(&["a", "b"]);
    let status = |s: &Space| s.state().recording.status;
    use wa_core::space_state::RecordingStatus as St;

    // Starting: LiveKit at once (the room opens with the publishers), state "starting".
    let plan = s.start_recording("a", "rec-1".into(), &mut r).unwrap().unwrap();
    assert_eq!(plan.recorder_uuid, "uuid-a");
    assert_eq!(s.comm(), Comm::Livekit);
    assert_eq!(status(&s), St::Starting);
    assert_eq!(s.start_recording("b", "rec-2".into(), &mut r).unwrap_err(), "Recording is already starting");
    s.egress_started("rec-1", Ok("EG_1".into()), &mut r);
    assert_eq!(s.start_recording("a", "dup".into(), &mut r).unwrap_err(), "Recording is already starting");
    // LiveKit says it started: "recording".
    assert_eq!(s.webhook_started("rec-1", "EG_1", &mut r), None);
    assert_eq!(status(&s), St::Recording);
    assert!(s.state().recording.recording);
    // Only the recorder stops it; the end comes with the webhook.
    assert_eq!(s.stop_recording("b", &mut r).unwrap_err(), "User is not the one recording");
    assert_eq!(s.stop_recording("a", &mut r).unwrap(), Some("EG_1".to_owned()));
    assert_eq!(status(&s), St::Stopping);
    assert_eq!(s.start_recording("a", "dup".into(), &mut r).unwrap_err(), "Recording is already stopping");
    s.egress_stop_failed("stale", &mut r);
    assert_eq!(status(&s), St::Stopping);
    s.egress_stop_failed("EG_1", &mut r);
    assert_eq!(status(&s), St::Recording);
    assert_eq!(s.stop_recording("a", &mut r).unwrap().as_deref(), Some("EG_1"));
    r.take();
    s.webhook_ended("rec-1", false, &mut r);
    s.egress_stop_failed("EG_1", &mut r);
    assert_eq!(status(&s), St::Idle);
    assert!(r.take().iter().all(|(_, e)| e != "RecordingUnexpectedlyStopped"), "it was asked");

    // A recording that ends by itself warns its recorder; one whose recorder leaves is stopped by the server.
    s.start_recording("a", "rec-3".into(), &mut r).unwrap();
    s.webhook_started("rec-3", "EG_3", &mut r);
    s.egress_started("rec-3", Err(()), &mut r);
    assert_eq!(status(&s), St::Recording);
    r.take();
    s.webhook_ended("rec-3", false, &mut r);
    assert!(r.take().contains(&(vec!["a".to_owned()], "RecordingUnexpectedlyStopped".to_owned())));
    s.start_recording("b", "rec-4".into(), &mut r).unwrap();
    s.webhook_started("rec-4", "EG_4", &mut r);
    r.take();
    s.leave("b", &mut r);
    assert!(r.take().iter().any(|(_, e)| e == "StopEgress"));
    assert_eq!(status(&s), St::Stopping);
}

#[test]
fn failed_capture_warns_the_recorder_once_before_idle_even_after_a_stop_request() {
    for requested in [true, false] {
        let (mut s, mut r, _) = bubble(&["a", "b"]);
        s.start_recording("a", "session".into(), &mut r).unwrap().unwrap();
        s.webhook_started("session", "EG_1", &mut r);
        if requested {
            s.stop_recording("a", &mut r).unwrap();
        }
        r.take();
        s.webhook_ended("session", true, &mut r).unwrap();
        assert!(s.webhook_ended("session", true, &mut r).is_none());
        let events = r.take();
        assert_eq!(events[0], (vec!["a".to_owned()], "RecordingUnexpectedlyStopped".to_owned()));
        assert_eq!(events[1].1, "patch");
        assert_eq!(events.iter().filter(|(_, e)| e == "RecordingUnexpectedlyStopped").count(), 1);
        assert_eq!(s.state().recording.status, wa_core::space_state::RecordingStatus::Idle);
    }
}

#[test]
fn a_recording_ending_before_start_confirmation_warns_only_without_a_stop_request() {
    let (mut s, mut r, _clock) = bubble(&["a", "b"]);
    for (session, cancelled) in [("cancelled", true), ("interrupted", false)] {
        s.start_recording("a", session.into(), &mut r).unwrap().unwrap();
        if cancelled {
            assert_eq!(s.stop_recording("a", &mut r).unwrap(), None);
        }
        r.take();
        s.webhook_ended(session, false, &mut r).unwrap();
        assert_eq!(s.state().recording.status, wa_core::space_state::RecordingStatus::Idle);
        let warned = r.take().contains(&(vec!["a".to_owned()], "RecordingUnexpectedlyStopped".to_owned()));
        assert_eq!(warned, !cancelled, "{session}");
    }
}

#[test]
fn a_recording_cannot_start_where_nobody_publishes() {
    let f = FilterType::LiveStreamingUsers;
    let mut s = Space::new("s".into(), f, vec!["cameraState".into()], "i".into());
    s.configure_media(MediaConfig { livekit: true, ..MediaConfig::default() }, Box::new(TestClock::default()));
    let mut r = Rec::default();
    s.join(f, user("l"), &mut r).unwrap();
    assert_eq!(s.start_recording("l", "x".into(), &mut r).unwrap_err(), "Failed to start recording");
    assert_eq!(s.state().recording.status, wa_core::space_state::RecordingStatus::Idle);
}

#[test]
fn a_watch_that_arrives_after_its_user_left_registers_nobody() {
    // The space actor handles a user's commands in the order the session sent them, so a watch can only be
    // late relative to a leave if the leave came first: it must then be a no-op (29ca208789).
    let (mut s, mut r) = (space(FilterType::AllUsers), Rec::default());
    for id in ["a", "b"] {
        s.join(FilterType::AllUsers, user(id), &mut r).unwrap();
    }
    assert!(s.watch("a", &mut r));
    s.leave("b", &mut r);
    r.take();

    assert!(!s.watch("b", &mut r));
    assert!(r.take().is_empty(), "no init for a user who is gone");
    // Nobody is notified on its behalf afterwards.
    s.join(FilterType::AllUsers, user("c"), &mut r).unwrap();
    assert!(r.take().iter().all(|(to, _)| !to.contains(&"b".to_owned())));
}

#[test]
fn a_worlds_own_threshold_replaces_the_servers() {
    let f = FilterType::AllUsers;
    let server = MediaConfig { livekit: true, ..MediaConfig::default() };
    let pair = |media: MediaConfig| {
        let mut s = Space::new("s".into(), f, vec!["cameraState".into(), "microphoneState".into()], "i".into());
        s.configure_media(media, Box::new(TestClock::default()));
        let mut r = Rec::default();
        enter(&mut s, &mut r, "a");
        enter(&mut s, &mut r, "b");
        s.comm()
    };
    // 1: every conversation of the world runs on LiveKit, from its second member.
    assert_eq!(pair(server.with_world_threshold(std::num::NonZeroU64::new(1))), Comm::Livekit);
    // No threshold of its own: MAX_USERS_FOR_WEBRTC.
    assert_eq!(pair(server.with_world_threshold(None)), Comm::WebRtc);
}

#[test]
fn automatic_recording_keeps_livekit_from_first_arrival_without_starting_a_manual_recording() {
    let (mut s, mut r, clock) = bubble(&[]);
    let media = MediaConfig { livekit: true, ..MediaConfig::default() }.with_auto_recording(true);
    s.configure_media(media.with_world_threshold(std::num::NonZeroU64::new(10)), Box::new(clock.clone()));
    assert!(!s.evaluate(&mut r));
    assert_eq!(s.comm(), Comm::WebRtc);
    enter(&mut s, &mut r, "a");
    assert_eq!(s.comm(), Comm::Livekit);
    assert!(!s.state().recording.recording);
    assert!(s.recording_session().is_none());
    s.leave("a", &mut r);
    clock.0.store(60_000, Ordering::SeqCst);
    s.tick(&mut r);
    assert_eq!(s.comm(), Comm::Livekit);
    assert_eq!(s.next_deadline(), None);
}

#[test]
fn automatic_recording_does_not_enable_unavailable_livekit_or_add_media_to_void_spaces() {
    let (mut s, mut r, clock) = bubble(&[]);
    s.configure_media(MediaConfig::default().with_auto_recording(true), Box::new(clock.clone()));
    enter(&mut s, &mut r, "a");
    assert_eq!(s.comm(), Comm::WebRtc);
    let mut silent = space(FilterType::AllUsers);
    let media = MediaConfig { livekit: true, ..MediaConfig::default() }.with_auto_recording(true);
    silent.configure_media(media, Box::new(clock));
    enter(&mut silent, &mut r, "b");
    assert_eq!(silent.comm(), Comm::None);
}

mod annotations {
    use super::*;
    use wa_core::space_state::{ScreenAnnotationElement, ScreenAnnotationPoint};

    fn setup() -> (Space, Rec) {
        let mut s = space(FilterType::AllUsers);
        let mut r = Rec::default();
        let mut host = user("host");
        host.screen_sharing_state = true;
        for u in [host, user("guest"), user("other")] {
            s.join(FilterType::AllUsers, u, &mut r).unwrap();
        }
        (s, r)
    }

    fn stroke(id: &str) -> ScreenAnnotationElement {
        ScreenAnnotationElement {
            id: id.into(),
            tool: "pen".into(),
            color: "#fff".into(),
            width: 0.01,
            points: vec![ScreenAnnotationPoint { x: 0.5, y: 0.25 }],
        }
    }

    fn draw(element: ScreenAnnotationElement) -> StateQuery {
        StateQuery::UpsertScreenAnnotation { target_user_id: "host".into(), element }
    }

    #[test]
    fn guest_drawing_requires_permission_and_only_the_author_can_edit() {
        let (mut s, mut r) = setup();
        assert!(query(&mut s, &mut r, "guest", draw(stroke("a"))).is_err());
        assert!(s.state().annotations.is_empty());
        query(&mut s, &mut r, "host", StateQuery::SetScreenAnnotationOthersAllowed(true)).unwrap();
        query(&mut s, &mut r, "guest", draw(stroke("a"))).unwrap();
        let mut revised = stroke("a");
        revised.tool = "line".into();
        assert!(query(&mut s, &mut r, "host", draw(revised.clone())).is_err());
        s.state_query("guest", draw(revised), 2000, &mut String::new, &mut r).unwrap();
        let patch = serde_json::to_value(r.state.as_ref().unwrap()).unwrap();
        assert_eq!(
            patch["annotations"]["host"],
            serde_json::json!({
                "othersAllowed":true, "elements":{"a":{
                    "id":"a","authorUserId":"guest","at":1000,"tool":"line","color":"#fff",
                    "width":0.01_f32,"points":[{"x":0.5,"y":0.25}]
                }}
            })
        );
        let erase = StateQuery::RemoveScreenAnnotation { target_user_id: "host".into(), element_id: "a".into() };
        assert!(query(&mut s, &mut r, "other", erase.clone()).is_err());
        query(&mut s, &mut r, "host", erase).unwrap();
        assert!(s.state().annotations["host"].elements.is_empty());
    }

    #[test]
    fn clearing_preserves_permission_but_stopping_or_leaving_forgets_the_share() {
        let (mut s, mut r) = setup();
        query(&mut s, &mut r, "host", StateQuery::SetScreenAnnotationOthersAllowed(true)).unwrap();
        query(&mut s, &mut r, "guest", draw(stroke("a"))).unwrap();
        query(&mut s, &mut r, "host", StateQuery::ClearScreenAnnotations).unwrap();
        assert!(s.state().annotations["host"].elements.is_empty());
        assert!(s.state().annotations["host"].others_allowed);
        s.update_from_client("host", &client_patch(&[(ClientField::ScreenSharingState, false)]), &mut r);
        assert!(s.state().annotations.is_empty());
        assert!(query(&mut s, &mut r, "host", draw(stroke("b"))).is_err());
        s.update_from_client("host", &client_patch(&[(ClientField::ScreenSharingState, true)]), &mut r);
        query(&mut s, &mut r, "host", draw(stroke("c"))).unwrap();
        s.leave("host", &mut r);
        assert!(r.state.unwrap().annotations.is_empty());
    }

    #[test]
    fn drafts_and_out_of_schema_strokes_never_enter_the_state() {
        let (mut s, mut r) = setup();
        let rounded = ScreenAnnotationElement { width: 0.05, ..stroke("x") };
        assert!(serde_json::to_value(&rounded).unwrap()["width"].as_f64().unwrap() > 0.05);
        for invalid in [
            rounded,
            ScreenAnnotationElement { tool: "pointer".into(), ..stroke("x") },
            ScreenAnnotationElement { tool: "highlight".into(), ..stroke("x") },
            ScreenAnnotationElement { tool: "text".into(), ..stroke("x") },
            ScreenAnnotationElement { width: f32::NAN, ..stroke("x") },
            ScreenAnnotationElement { width: 0.051, ..stroke("x") },
            ScreenAnnotationElement { color: "".into(), ..stroke("x") },
            ScreenAnnotationElement { points: vec![], ..stroke("x") },
            ScreenAnnotationElement { points: vec![ScreenAnnotationPoint { x: 0., y: f32::INFINITY }], ..stroke("x") },
            ScreenAnnotationElement { points: vec![ScreenAnnotationPoint { x: 0., y: 1. }; 5001], ..stroke("x") },
            stroke(&"😀".repeat(101)),
        ] {
            assert!(query(&mut s, &mut r, "host", draw(invalid)).is_err());
        }
        assert!(s.state().annotations.is_empty());
    }

    #[test]
    fn the_oldest_stroke_is_evicted_even_on_timestamp_ties() {
        let (mut s, mut r) = setup();
        query(&mut s, &mut r, "host", draw(stroke("z"))).unwrap();
        for i in 0..500 {
            query(&mut s, &mut r, "host", draw(stroke(&format!("a{i}")))).unwrap();
        }
        let elements = &s.state().annotations["host"].elements;
        assert_eq!(elements.len(), 500);
        assert!(!elements.contains_key("z"));
        assert!(elements.contains_key("a0"));
    }
}

#[test]
fn media_counts_follow_the_filter_and_count_all_members_only_while_publishing() {
    use ClientField::*;
    use FilterType::*;
    for (filter, screen_only, megaphone_only, microphone_only) in [
        (AllUsers, true, false, true),
        (LiveStreamingUsers, false, false, false),
        (LiveStreamingUsersWithFeedback, false, true, true),
    ] {
        let mut s = space(filter);
        let mut sink = Rec::default();
        let mut alice = user("alice");
        alice.screen_sharing_state = true;
        s.join(filter, alice.clone(), &mut sink).unwrap();
        assert!(s.join(filter, alice, &mut sink).is_err());
        s.join(filter, user("bob"), &mut sink).unwrap();
        assert_eq!(s.media_counts(), if screen_only { (1, 2) } else { (0, 0) });
        s.update_from_client("alice", &client_patch(&[(MegaphoneState, true)]), &mut sink);
        assert_eq!(s.media_counts(), (1, 2));
        s.update_from_client("alice", &client_patch(&[(ScreenSharingState, false)]), &mut sink);
        assert_eq!(s.media_counts(), if megaphone_only { (1, 2) } else { (0, 0) });
        s.update_from_client("alice", &client_patch(&[(MegaphoneState, false), (MicrophoneState, true)]), &mut sink);
        assert_eq!(s.media_counts(), if microphone_only { (1, 2) } else { (0, 0) });
        s.leave("alice", &mut sink);
        s.leave("alice", &mut sink);
        assert_eq!(s.media_counts(), (0, 0));
    }
}

#[test]
fn slow_livekit_setup_grants_five_seconds_after_invitations_and_failure_restores_peers() {
    let (mut space, mut events, clock) = bubble(&["a", "b", "c", "d", "e"]);
    clock.0.store(8_000, Ordering::SeqCst);
    space.livekit_room_result(true, &mut events);
    assert_eq!(space.next_deadline(), Some(13_000));
    space.tick(&mut events);
    assert!(kinds(&mut events, "finalize").is_empty());
    clock.0.store(13_000, Ordering::SeqCst);
    space.tick(&mut events);
    assert_eq!(kinds(&mut events, "finalize WEBRTC").len(), 5);

    let users = ["a", "b", "c", "d", "e"];
    let (mut space, mut events, clock) = bubble(&users);
    events.take();
    space.livekit_room_result(false, &mut events);
    assert_eq!(space.comm(), Comm::WebRtc);
    let messages = events.take();
    for user in users {
        let mut received =
            messages.iter().filter(|(to, _)| to.iter().any(|id| id == user)).map(|(_, event)| event.as_str());
        assert_eq!(received.next(), Some("finalize WEBRTC"));
        assert_eq!(received.next(), Some("switch WEBRTC"));
        assert_eq!(received.filter(|event| *event == "WebRtcStart").count(), users.len() - 1);
    }
    assert_eq!(space.next_deadline(), Some(5000));
    clock.0.store(5000, Ordering::SeqCst);
    space.tick(&mut events);
    assert_eq!(kinds(&mut events, "finalize LIVEKIT").len(), users.len());
    assert_eq!(space.next_deadline(), None);
}

#[test]
fn a_late_restart_cannot_resubscribe_a_viewer() {
    let f = FilterType::LiveStreamingUsers;
    let mut s = Space::new("stage".into(), f, vec!["cameraState".into()], "i".into());
    let mut r = Rec::default();
    let mut speaker = user("speaker");
    speaker.megaphone_state = true;
    s.join(f, speaker, &mut r).unwrap();
    s.join(f, user("viewer"), &mut r).unwrap();
    s.after_join("viewer", &mut r);
    assert!(kinds(&mut r, "switch").is_empty());
    for _ in 0..2 {
        s.watch("viewer", &mut r);
        s.watch("viewer", &mut r);
        let events = r.take();
        let signaling: Vec<_> = events.iter().filter(|(_, e)| e.starts_with("switch") || e == "WebRtcStart").collect();
        assert_eq!(signaling.len(), 3);
        assert_eq!(signaling[0], &(vec!["viewer".to_string()], "switch WEBRTC".to_string()));
        assert!(signaling[1..].iter().all(|(_, e)| e == "WebRtcStart"));
        s.unwatch("viewer", &mut r);
        r.take();
        s.restart_connection("viewer", Some("speaker"), Some("old"), &mut r);
        assert!(kinds(&mut r, "WebRtcStart").is_empty());
    }
}

#[test]
fn removing_a_speakers_filter_keeps_their_stream_for_listeners() {
    let filter = FilterType::LiveStreamingUsers;
    let mut s = Space::new("s".into(), filter, vec!["cameraState".into()], "i".into());
    let mut r = Rec::default();
    let mut speaker = user("speaker");
    speaker.megaphone_state = true;
    s.join(filter, speaker, &mut r).unwrap();
    s.join(filter, user("viewer"), &mut r).unwrap();
    s.watch("speaker", &mut r);
    s.watch("viewer", &mut r);
    assert_eq!(r.take().iter().filter(|(_, e)| e == "WebRtcStart").count(), 2);
    s.unwatch("speaker", &mut r);
    assert!(r.take().iter().all(|(_, e)| !e.starts_with("WebRtc")));
    s.unwatch("viewer", &mut r);
    assert_eq!(r.take().iter().filter(|(_, e)| e == "WebRtcDisconnect").count(), 2);
}

#[test]
fn an_inactive_viewer_defers_the_media_switch_until_subscribing_or_taking_the_stage() {
    check_broadcast_switch(false);
    check_broadcast_switch(true);
}

fn check_broadcast_switch(take_stage: bool) {
    let filter = FilterType::LiveStreamingUsers;
    let mut s = Space::new("stage".into(), filter, vec!["cameraState".into()], "i".into());
    s.configure_media(
        MediaConfig { max_webrtc: 2, livekit: true, ..MediaConfig::default() },
        Box::new(TestClock::default()),
    );
    let mut r = Rec::default();
    for id in ["speaker", "listener", "viewer"] {
        let mut member = user(id);
        member.megaphone_state = id == "speaker";
        s.join(filter, member, &mut r).unwrap();
        s.after_join(id, &mut r);
        if id != "viewer" {
            s.watch(id, &mut r);
        }
    }
    s.update_from_client("viewer", &client_patch(&[(ClientField::CpuLimited, true)]), &mut r);
    assert_eq!(s.comm(), Comm::WebRtc);
    s.join(filter, user("passerby"), &mut r).unwrap();
    s.after_join("passerby", &mut r);
    r.take();
    s.leave("passerby", &mut r);
    assert_eq!(s.comm(), Comm::WebRtc);
    assert!(r.take().iter().all(|(_, event)| !event.starts_with("switch") && event != "LivekitInvite"));
    if take_stage {
        s.update_from_client("viewer", &client_patch(&[(ClientField::MegaphoneState, true)]), &mut r);
    } else {
        s.watch("viewer", &mut r);
    }
    let events = r.take();
    assert!(events.iter().all(|(_, e)| !e.starts_with("WebRtc")), "{events:?}");
    let signals: Vec<_> = events
        .iter()
        .filter(|(to, e)| to == &["viewer"] && (e.starts_with("switch") || e == "LivekitInvite"))
        .map(|(_, e)| e.as_str())
        .collect();
    assert_eq!(signals, ["switch LIVEKIT", "LivekitInvite"]);
}

#[test]
fn returning_to_the_stage_on_livekit_does_not_start_peer_connections() {
    let filter = FilterType::LiveStreamingUsers;
    let mut s = Space::new("s".into(), filter, vec!["cameraState".into()], "i".into());
    s.configure_media(
        MediaConfig { max_webrtc: 1, livekit: true, ..MediaConfig::default() },
        Box::new(TestClock::default()),
    );
    let mut r = Rec::default();
    for id in ["a", "b", "viewer"] {
        let mut member = user(id);
        member.megaphone_state = id != "viewer";
        s.join(filter, member, &mut r).unwrap();
        s.after_join(id, &mut r);
        s.watch(id, &mut r);
    }
    assert_eq!(s.comm(), Comm::Livekit);
    s.unwatch("viewer", &mut r);
    r.take();
    s.watch("viewer", &mut r);
    let events = r.take();
    let signals: Vec<_> = events
        .iter()
        .filter(|(_, e)| e.starts_with("switch") || e == "LivekitInvite")
        .map(|(_, e)| e.as_str())
        .collect();
    assert_eq!(signals, ["switch LIVEKIT", "LivekitInvite"]);
    r.take();
    for on_air in [false, true] {
        s.update_from_client("a", &client_patch(&[(ClientField::MegaphoneState, on_air)]), &mut r);
        assert_eq!(s.comm(), Comm::Livekit);
    }
    let events = r.take();
    assert!(events.iter().all(|(_, e)| !e.starts_with("WebRtc")), "{events:?}");
}

#[test]
fn active_peers_get_fresh_links_when_a_filter_is_restored() {
    for filter in [FilterType::AllUsers, FilterType::LiveStreamingUsers] {
        let mut space = Space::new("stage".into(), filter, vec!["cameraState".into()], "i".into());
        let mut r = Rec::default();
        for id in ["a", "b"] {
            let mut member = user(id);
            member.megaphone_state = true;
            space.join(filter, member, &mut r).unwrap();
            space.watch(id, &mut r);
        }
        assert_eq!(kinds(&mut r, "WebRtcStart").len(), 2);
        space.unwatch("a", &mut r);
        assert_eq!(kinds(&mut r, "WebRtcDisconnect").len(), 2);
        space.watch("a", &mut r);
        assert_eq!(kinds(&mut r, "WebRtcStart").len(), 2);
    }
}

#[test]
fn a_rejoin_preserves_survivor_order_and_puts_the_returning_member_last() {
    let mut room = space(FilterType::AllUsers);
    let mut sink = Rec::default();
    let filter = FilterType::AllUsers;
    for id in ["d", "b", "a", "c"] {
        room.join(filter, user(id), &mut sink).unwrap();
    }
    room.leave("b", &mut sink);
    assert!(room.member("b").is_none());
    room.join(filter, user("b"), &mut sink).unwrap();
    assert_eq!(room.join(filter, user("a"), &mut sink), Err(wa_core::space::JoinError::AlreadyMember));
    assert!(room.watch("d", &mut sink));
    assert_eq!(sink.take(), [(to(&["d"]), "init d,a,c,b".to_owned())]);
}

#[test]
#[ignore = "release measurement for 10,000 members"]
fn measure_space_membership() {
    use std::time::Instant;

    let ids: Vec<_> = (0..10_000).map(|i| format!("member-{i:05}")).collect();
    for sample in 1..=3 {
        let mut room = space(FilterType::AllUsers);
        let mut sink = Rec::default();
        let start = Instant::now();
        for id in &ids {
            room.join(FilterType::AllUsers, user(id), &mut sink).unwrap();
        }
        let join = start.elapsed();
        assert!(room.member_ids().eq(ids.iter().map(String::as_str)));

        let start = Instant::now();
        for i in 0..ids.len() {
            let id = &ids[(i * 7919) % ids.len()];
            assert_eq!(room.member(id).unwrap().space_user_id, *id);
        }
        let lookup = start.elapsed();

        let start = Instant::now();
        for id in ids.iter().skip(1).step_by(2) {
            room.leave(id, &mut sink);
        }
        let leave = start.elapsed();
        assert!(room.member_ids().eq(ids.iter().step_by(2).map(String::as_str)));
        eprintln!("sample={sample} join={join:?} lookup={lookup:?} leave={leave:?}");
    }
}
