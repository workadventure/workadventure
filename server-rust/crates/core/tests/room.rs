//! Behaviour of a room, ported from back/tests (GameRoom, PositionNotifier) and the pusher's Zone rules.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use wa_core::geometry::{Position, Viewport};
use wa_core::room::{Clock, Event, GroupId, JoinRequest, Room, RoomConfig, Sink, UserId};
use wa_core::user::{AVATAR_VARIABLE, Availability, AvatarTextures, DetailsChange, PlayerVariable, Profile, Texture};
use wa_core::viewer_budget::ViewerLimits;

struct FixedClock;
impl Clock for FixedClock {
    fn now_ms(&self) -> u64 {
        1000
    }
}

struct MutableClock(Arc<AtomicU64>);
impl Clock for MutableClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    fn monotonic_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Records every notification as "recipients: event".
#[derive(Default)]
struct Log(Vec<(Vec<UserId>, String)>);

impl Sink for Log {
    fn emit(&mut self, recipients: &[UserId], event: Event<'_>) {
        let text = match event {
            Event::RoomJoined(u) => format!("roomJoined {}", u.id),
            Event::UserJoined(u) => format!("userJoined {}", u.id),
            Event::UserMoved(u) => format!("userMoved {} {},{}", u.id, u.position.x, u.position.y),
            Event::UserLeft(id) => format!("userLeft {id}"),
            Event::GroupUpdated(g) => format!("groupUpdated {} {:?}", g.id, g.users),
            Event::GroupDeleted(id) => format!("groupDeleted {id}"),
            Event::GroupUsersUpdated(g) => format!("groupUsers {} {:?}", g.id, g.users),
            Event::DetailsUpdated(id, _) => format!("details {id}"),
            Event::JoinGroupSpace(g) => format!("joinSpace {}", g.space_name),
            Event::LeaveGroupSpace(name) => format!("leaveSpace {name}"),
            Event::FollowAbort { leader, follower } => format!("abort {leader} {follower}"),
            Event::Emote(id, emote) => format!("emote {id} {emote}"),
        };
        let mut r = recipients.to_vec();
        r.sort_unstable();
        self.0.push((r, text));
    }
}

impl Log {
    fn take(&mut self) -> Vec<(Vec<UserId>, String)> {
        std::mem::take(&mut self.0)
    }
    fn for_user(&self, id: UserId) -> Vec<&str> {
        self.0.iter().filter(|(r, _)| r.contains(&id)).map(|(_, t)| t.as_str()).collect()
    }
}

struct AvatarJoined {
    recipients: Vec<UserId>,
    user_id: UserId,
    textures: Vec<Texture>,
    variables: std::collections::BTreeMap<String, String>,
}

#[derive(Default)]
struct AvatarLog {
    details: Vec<(Vec<UserId>, UserId, Option<PlayerVariable>)>,
    joined: Vec<AvatarJoined>,
}

impl Sink for AvatarLog {
    fn emit(&mut self, recipients: &[UserId], event: Event<'_>) {
        let mut recipients = recipients.to_vec();
        recipients.sort_unstable();
        match event {
            Event::DetailsUpdated(id, change) => self.details.push((recipients, id, change.variable.clone())),
            Event::UserJoined(user) => self.joined.push(AvatarJoined {
                recipients,
                user_id: user.id,
                textures: user.profile.textures.clone(),
                variables: user.appearance.variables.visible().map(|(k, v)| (k.clone(), v.clone())).collect(),
            }),
            _ => {}
        }
    }
}

#[derive(Debug, PartialEq)]
struct GroupUpdateRecord {
    id: GroupId,
    users: Vec<UserId>,
    x: f64,
    y: f64,
    locked: bool,
}

#[derive(Default)]
struct GroupUpdateLog(Vec<(Vec<UserId>, GroupUpdateRecord)>);

impl Sink for GroupUpdateLog {
    fn emit(&mut self, recipients: &[UserId], event: Event<'_>) {
        let Event::GroupUpdated(group) = event else { return };
        let mut recipients = recipients.to_vec();
        recipients.sort_unstable();
        self.0.push((
            recipients,
            GroupUpdateRecord {
                id: group.id,
                users: group.users.clone(),
                x: group.x,
                y: group.y,
                locked: group.locked,
            },
        ));
    }
}

fn join_request(uuid: &str, position: Position, availability: Availability, viewport: Viewport) -> JoinRequest {
    JoinRequest {
        profile: Profile { uuid: uuid.into(), name: uuid.into(), ..Profile::default() },
        position,
        availability,
        viewport,
        chat_id: None,
        variables: Default::default(),
    }
}

fn room() -> Room {
    Room::new("http://play/_/global/maps/map.json", RoomConfig::default(), Box::new(FixedClock))
}

fn room_with_budget(full: u64, scene: u64) -> (Room, Arc<AtomicU64>) {
    let now = Arc::new(AtomicU64::new(5000));
    let config = RoomConfig { viewer_budget: Some(ViewerLimits::new(full, scene)), ..RoomConfig::default() };
    let room = Room::new("http://play/_/global/maps/map.json", config, Box::new(MutableClock(now.clone())));
    (room, now)
}

fn at(x: i32, y: i32) -> Position {
    Position { x, y, ..Position::default() }
}

fn moving_at(x: i32, y: i32, moving: bool) -> Position {
    Position { x, y, moving, ..Position::default() }
}

fn screen() -> Viewport {
    Viewport { left: 0, top: 0, right: 1000, bottom: 1000 }
}

fn join(room: &mut Room, log: &mut Log, uuid: &str, pos: Position) -> UserId {
    join_with(room, log, uuid, pos, Availability::ONLINE, screen())
}

fn join_with(room: &mut Room, log: &mut Log, uuid: &str, pos: Position, a: Availability, v: Viewport) -> UserId {
    room.join(
        JoinRequest {
            profile: Profile { uuid: uuid.into(), name: uuid.into(), ..Profile::default() },
            position: pos,
            availability: a,
            viewport: v,
            chat_id: None,
            variables: Default::default(),
        },
        log,
    )
    .user_id
}

#[test]
fn viewer_budget_admits_nearest_peers_after_zone_enumeration() {
    let (mut room, _) = room_with_budget(1, 1);
    let mut log = Log::default();
    let viewer = join(&mut room, &mut log, "viewer", at(1000, 500));
    log.take();

    let left = join(&mut room, &mut log, "left", at(350, 500));
    let center = join(&mut room, &mut log, "center", at(500, 500));
    let right = join(&mut room, &mut log, "right", at(650, 500));
    assert!(!log.for_user(viewer).iter().any(|event| event.starts_with("userJoined")));

    log.take();
    room.set_viewer_origin(viewer, (350, 500));
    room.tick_viewer_budgets(&mut log);
    let seen = log.for_user(viewer);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0], format!("userJoined {left}"), "the explicit origin outranks viewport center");
    assert!(!seen.contains(&format!("userJoined {center}").as_str()));

    log.take();
    room.leave(right, &mut log);
    assert!(!log.for_user(viewer).contains(&format!("userLeft {right}").as_str()));
}

#[test]
fn viewer_budget_filters_moves_flushes_the_latest_position_and_sends_stops_and_leaves() {
    let (mut room, now) = room_with_budget(1, 2);
    let mut log = Log::default();
    let viewer = join(&mut room, &mut log, "viewer", at(1000, 500));
    let full = join(&mut room, &mut log, "full", at(500, 500));
    let reduced = join(&mut room, &mut log, "reduced", moving_at(650, 500, true));
    log.take();

    room.tick_viewer_budgets(&mut log);
    assert_eq!(
        log.for_user(viewer),
        vec![format!("userJoined {full}"), format!("userJoined {reduced}"), format!("userMoved {reduced} 650,500")]
    );

    log.take();
    room.move_user(full, moving_at(510, 500, true), &mut log);
    assert_eq!(log.for_user(viewer), vec![format!("userMoved {full} 510,500")]);

    log.take();
    room.move_user(reduced, moving_at(660, 500, true), &mut log);
    room.move_user(reduced, moving_at(670, 500, true), &mut log);
    assert!(!log.for_user(viewer).iter().any(|event| event.starts_with(&format!("userMoved {reduced}"))));

    let latest = format!("userMoved {reduced} 670,500");
    let mut flushed = false;
    for _ in 0..32 {
        let Some(deadline) = room.viewer_budget_deadline_ms() else { break };
        now.store(deadline.max(now.load(Ordering::SeqCst)), Ordering::SeqCst);
        room.tick_viewer_budgets(&mut log);
        if log.for_user(viewer).contains(&latest.as_str()) {
            flushed = true;
            break;
        }
    }
    assert!(flushed, "the second periodic rank tick flushes the latest reduced move");
    assert_eq!(log.for_user(viewer).iter().filter(|event| **event == latest).count(), 1);

    log.take();
    room.move_user(reduced, moving_at(680, 500, true), &mut log);
    room.move_user(reduced, moving_at(680, 500, false), &mut log);
    assert_eq!(log.for_user(viewer), vec![format!("userMoved {reduced} 680,500")]);
    log.take();
    for _ in 0..32 {
        let Some(deadline) = room.viewer_budget_deadline_ms() else { break };
        now.store(deadline.max(now.load(Ordering::SeqCst)), Ordering::SeqCst);
        room.tick_viewer_budgets(&mut log);
    }
    assert!(!log.for_user(viewer).contains(&format!("userMoved {reduced} 680,500").as_str()));

    log.take();
    room.leave(reduced, &mut log);
    assert_eq!(log.for_user(viewer), vec![format!("userLeft {reduced}")]);
}

#[test]
fn avatar_updates_store_the_public_variable_and_refresh_snapshots_at_the_utf16_limit() {
    let mut room = room();
    let mut log = AvatarLog::default();
    let target = join(&mut room, &mut Log::default(), "target", at(100, 100));
    let viewer = join(&mut room, &mut Log::default(), "viewer", at(130, 100));

    let empty = AvatarTextures::new(vec![Texture { id: "x".into(), url: String::new() }]).unwrap();
    let empty_length = empty.to_json().encode_utf16().count();
    let url = "x".repeat(16_384 - empty_length);
    let at_limit = AvatarTextures::new(vec![Texture { id: "x".into(), url }]).unwrap();
    let value = at_limit.to_json();
    assert_eq!(value.encode_utf16().count(), 16_384);
    let expected_textures = at_limit.as_slice().to_vec();

    room.update_avatar(target, at_limit, &mut log);

    assert_eq!(room.user(target).unwrap().appearance.variables.get(AVATAR_VARIABLE).unwrap().as_str(), value);
    assert_eq!(room.user(target).unwrap().profile.textures, expected_textures);
    assert_eq!(log.details.len(), 1);
    assert_eq!(log.details[0].0, [viewer]);
    assert_eq!(log.details[0].1, target);
    let variable = log.details[0].2.as_ref().unwrap();
    assert_eq!(variable.name, AVATAR_VARIABLE);
    assert_eq!(variable.value, value);
    assert!(variable.public);
    assert!(!variable.persist);
    assert_eq!(variable.ttl, None);
    assert_eq!(variable.scope, 0);
    assert_eq!(log.joined.len(), 1);
    assert_eq!(log.joined[0].recipients, [viewer]);
    assert_eq!(log.joined[0].user_id, target);
    assert_eq!(log.joined[0].textures, expected_textures);
    assert_eq!(log.joined[0].variables.get(AVATAR_VARIABLE), Some(&value));

    log = AvatarLog::default();
    let too_long =
        AvatarTextures::new(vec![Texture { id: "x".into(), url: "x".repeat(16_384 - empty_length + 1) }]).unwrap();
    let too_long_value = too_long.to_json();
    assert_eq!(too_long_value.encode_utf16().count(), 16_385);

    room.update_avatar(target, too_long, &mut log);

    assert_eq!(room.user(target).unwrap().appearance.variables.get(AVATAR_VARIABLE).unwrap().as_str(), too_long_value);
    assert_eq!(room.user(target).unwrap().profile.textures, expected_textures);
    assert_eq!(log.details.len(), 1);
    assert_eq!(log.details[0].0, [viewer]);
    assert_eq!(log.details[0].2.as_ref().unwrap().value, too_long_value);
    assert!(log.joined.is_empty());
}

#[test]
fn avatar_updates_only_reach_viewer_budget_peers_who_already_know_the_user() {
    let (mut room, _) = room_with_budget(1, 1);
    let mut log = AvatarLog::default();
    let target = join(&mut room, &mut Log::default(), "target", at(100, 500));
    let nearby = join(&mut room, &mut Log::default(), "nearby", at(120, 500));
    let far = join(&mut room, &mut Log::default(), "far", at(900, 500));
    let far_peer = join(&mut room, &mut Log::default(), "far-peer", at(880, 500));
    room.set_viewer_origin(nearby, (120, 500));
    room.set_viewer_origin(far, (900, 500));
    room.set_viewer_origin(far_peer, (880, 500));
    room.tick_viewer_budgets(&mut Log::default());

    room.update_avatar(
        target,
        AvatarTextures::new(vec![Texture { id: "hat".into(), url: "/hat.png".into() }]).unwrap(),
        &mut log,
    );

    assert_eq!(log.details.len(), 1);
    assert_eq!(log.details[0].0, [nearby]);
    assert_eq!(log.details[0].1, target);
    assert_eq!(log.joined.len(), 1);
    assert_eq!(log.joined[0].recipients, [nearby]);
    assert_eq!(log.joined[0].user_id, target);
    assert!(!log.details[0].0.contains(&far));
}

#[test]
fn details_and_emote_updates_only_reach_viewer_budget_peers_who_already_know_the_user() {
    let (mut room, _) = room_with_budget(1, 1);
    let mut log = Log::default();
    let target = join(&mut room, &mut log, "target", at(100, 500));
    let nearby = join(&mut room, &mut log, "nearby", at(120, 500));
    let far = join(&mut room, &mut log, "far", at(900, 500));
    let _far_peer = join(&mut room, &mut log, "far-peer", at(880, 500));
    room.set_viewer_origin(nearby, (120, 500));
    room.set_viewer_origin(far, (900, 500));
    room.set_viewer_origin(_far_peer, (880, 500));
    room.tick_viewer_budgets(&mut log);
    log.take();

    room.update_details(
        target,
        DetailsChange { availability: Availability::BUSY, ..DetailsChange::default() },
        &mut log,
    );
    assert_eq!(log.take(), vec![(vec![nearby], format!("details {target}"))]);

    room.emote(target, "👋", &mut log);
    assert_eq!(log.take(), vec![(vec![nearby], format!("emote {target} 👋"))]);
}

#[test]
fn a_newcomer_gets_room_joined_first_then_who_is_around() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    log.take();
    let b = join(&mut room, &mut log, "b", at(500, 500));
    let events = log.take();
    assert_eq!(events[0], (vec![b], format!("roomJoined {b}")));
    assert!(events.contains(&(vec![a], format!("userJoined {b}"))));
    assert!(events.contains(&(vec![b], format!("userJoined {a}"))));
    assert!(!events.iter().any(|(r, t)| r.contains(&b) && *t == format!("userJoined {b}")), "never told about itself");
}

#[test]
fn two_players_close_to_each_other_form_a_bubble() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    log.take();
    let b = join(&mut room, &mut log, "b", at(130, 100));
    let space = "http://play/_/global/maps/map.json#1#1000";
    assert!(log.0.contains(&(vec![a], format!("joinSpace {space}"))));
    assert!(log.0.contains(&(vec![b], format!("joinSpace {space}"))));
    assert!(log.0.contains(&(vec![a, b], format!("groupUpdated 1 [{b}, {a}]"))));
    assert_eq!(room.group_count(), 1);
}

#[test]
fn equidistant_players_join_the_same_proximity_chat_as_the_typescript_room() {
    let mut room = room();
    let mut log = Log::default();
    let alice = join(&mut room, &mut log, "alice", at(180, 100));
    let bob = join(&mut room, &mut log, "bob", at(100, 100));
    let carol = join(&mut room, &mut log, "carol", at(140, 100));
    let group = room.user(carol).unwrap().group.unwrap();
    assert_eq!(room.user(alice).unwrap().group, Some(group));
    assert_eq!(room.user(bob).unwrap().group, None);
    for user in [alice, carol] {
        assert!(log.for_user(user).iter().any(|event| event.starts_with("joinSpace ")));
    }
    assert!(!log.for_user(bob).iter().any(|event| event.starts_with("joinSpace ")));
}

#[test]
fn current_and_late_watchers_receive_the_same_group_center() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    let b = join(&mut room, &mut log, "b", at(130, 100));
    let group_id = room.user(a).unwrap().group.unwrap();
    let mut updates = GroupUpdateLog::default();

    room.move_user(b, at(131, 100), &mut updates);
    assert_eq!(room.group(group_id).unwrap().x, 115.5);
    assert!(updates.0.is_empty(), "the center is still in the same pixel");

    room.move_user(b, at(140, 100), &mut updates);
    assert_eq!(updates.0.len(), 1);
    let (recipients, moved) = updates.0.pop().unwrap();
    assert_eq!(recipients, vec![a, b]);
    assert_eq!((moved.x, moved.y), (120.0, 100.0));

    let late = room.join(join_request("late", at(900, 900), Availability::ONLINE, screen()), &mut updates).user_id;
    assert_eq!(updates.0.len(), 1);
    assert_eq!(updates.0[0].0, vec![late]);
    assert_eq!(updates.0[0].1, moved);
    assert_eq!(
        updates.0[0].1,
        GroupUpdateRecord { id: group_id, users: vec![b, a], x: 120.0, y: 100.0, locked: false }
    );
}

#[test]
fn group_size_and_lock_changes_notify_but_repeated_lock_is_suppressed() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    let b = join(&mut room, &mut log, "b", at(130, 100));
    let group_id = room.user(a).unwrap().group.unwrap();
    let mut updates = GroupUpdateLog::default();

    room.lock_group(b, true, &mut updates);
    assert_eq!(updates.0.len(), 1);
    assert!(updates.0[0].1.locked);

    updates.0.clear();
    room.lock_group(b, true, &mut updates);
    assert!(updates.0.is_empty(), "re-locking an already locked group is a no-op");

    room.lock_group(a, false, &mut updates);
    assert_eq!(updates.0.len(), 1);
    assert!(!updates.0[0].1.locked);
    updates.0.clear();

    let c = room.join(join_request("c", at(115, 120), Availability::ONLINE, screen()), &mut updates).user_id;
    assert_eq!(room.user(c).unwrap().group, Some(group_id));
    assert_eq!(updates.0.iter().map(|(_, group)| group.users.len()).collect::<Vec<_>>(), vec![2, 3]);
    assert_eq!(updates.0[1].1.users, vec![b, a, c]);
}

#[test]
fn a_group_zone_change_still_emits_an_update_to_new_zone_watchers() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(300, 100));
    let b = join(&mut room, &mut log, "b", at(310, 100));
    let group_id = room.user(a).unwrap().group.unwrap();
    let right_watcher = room
        .join(
            join_request(
                "right",
                at(1000, 1000),
                Availability::ONLINE,
                Viewport { left: 320, top: 0, right: 639, bottom: 319 },
            ),
            &mut log,
        )
        .user_id;
    log.take();

    let mut updates = GroupUpdateLog::default();
    room.move_user(b, at(340, 100), &mut updates);

    assert_eq!(updates.0.len(), 1);
    assert!(updates.0[0].0.contains(&right_watcher));
    assert_eq!(updates.0[0].1.id, group_id);
    assert_eq!((updates.0[0].1.x, updates.0[0].1.y), (320.0, 100.0));
}

#[test]
fn moving_players_do_not_start_a_bubble_until_they_stop() {
    let mut room = room();
    let mut log = Log::default();
    join(&mut room, &mut log, "a", at(100, 100));
    let b = join(&mut room, &mut log, "b", at(400, 100));
    room.move_user(b, Position { moving: true, ..at(120, 100) }, &mut log);
    assert_eq!(room.group_count(), 0);
    room.move_user(b, at(120, 100), &mut log);
    assert_eq!(room.group_count(), 1);
}

#[test]
fn stopping_next_to_a_passing_player_waits_for_both_to_stop_before_opening_audio() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(400, 100));
    let b = join(&mut room, &mut log, "b", at(700, 100));
    room.move_user(a, Position { moving: true, ..at(120, 100) }, &mut log);
    room.move_user(b, at(100, 100), &mut log);
    assert_eq!(room.group_count(), 0);
    assert!(!log.0.iter().any(|(_, event)| event.starts_with("joinSpace ")));

    room.move_user(a, at(120, 100), &mut log);
    assert_eq!(room.group_count(), 1);
    for id in [a, b] {
        assert_eq!(log.for_user(id).iter().filter(|event| event.starts_with("joinSpace ")).count(), 1);
    }
}

#[test]
fn walking_away_destroys_a_bubble_of_two() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    let b = join(&mut room, &mut log, "b", at(130, 100));
    log.take();
    room.move_user(b, at(300, 100), &mut log);
    assert_eq!(room.group_count(), 0);
    assert!(log.for_user(a).contains(&"groupDeleted 1"));
    assert!(log.for_user(a).iter().any(|t| t.starts_with("leaveSpace")));
    assert!(log.for_user(b).iter().any(|t| t.starts_with("leaveSpace")));
}

#[test]
fn a_third_player_joins_the_existing_bubble() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    let b = join(&mut room, &mut log, "b", at(130, 100));
    log.take();
    let c = join(&mut room, &mut log, "c", at(115, 120));
    assert_eq!(room.group_count(), 1);
    assert_eq!(room.group(1).unwrap().users, vec![b, a, c]);
    assert!(log.0.contains(&(vec![a, b, c], format!("groupUsers 1 [{b}, {a}, {c}]"))));
}

#[test]
fn the_first_pair_obeys_the_bubble_capacity() {
    for max_per_group in [0, 1, 2] {
        let mut room = Room::new("r", RoomConfig { max_per_group, ..RoomConfig::default() }, Box::new(FixedClock));
        let mut log = Log::default();
        let a = join(&mut room, &mut log, "a", at(100, 100));
        let b = join(&mut room, &mut log, "b", at(101, 100));
        let expected = usize::from(max_per_group == 2);
        assert_eq!(room.group_count(), expected, "capacity {max_per_group}");
        assert_eq!(room.user(a).unwrap().group, room.user(b).unwrap().group);
        assert_eq!(log.0.iter().filter(|(_, event)| event.starts_with("joinSpace ")).count(), 2 * expected);
    }
}

#[test]
fn a_full_bubble_lets_nobody_in() {
    let mut room = Room::new("r", RoomConfig { max_per_group: 2, ..RoomConfig::default() }, Box::new(FixedClock));
    let mut log = Log::default();
    join(&mut room, &mut log, "a", at(100, 100));
    join(&mut room, &mut log, "b", at(130, 100));
    let c = join(&mut room, &mut log, "c", at(115, 120));
    assert_eq!(room.user(c).unwrap().group, None);
}

#[test]
fn returning_online_reaches_neighbors_of_the_new_bubble_center_without_another_move() {
    let config = RoomConfig { minimum_distance: 32.0, group_radius: 48.0, max_per_group: 4, ..RoomConfig::default() };
    let mut room = Room::new("r", config, Box::new(FixedClock));
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(99, 100));
    let b = join_with(&mut room, &mut log, "b", at(101, 100), Availability::DO_NOT_DISTURB, screen());
    let c = join(&mut room, &mut log, "c", at(144, 100));
    let d = join(&mut room, &mut log, "d", at(139, 133));
    assert_eq!(room.group_count(), 0);

    // D is outside the initial radius, but within reach once C shifts the center.
    room.update_details(b, DetailsChange { availability: Availability::ONLINE, ..DetailsChange::default() }, &mut log);
    let group = room.user(a).unwrap().group.unwrap();
    for id in [b, c, d] {
        assert_eq!(room.user(id).unwrap().group, Some(group));
    }
    assert_eq!(log.0.iter().filter(|(_, event)| event.starts_with("joinSpace ")).count(), 4);
}

#[test]
fn a_silent_player_stays_out_and_leaves_when_going_silent() {
    let mut room = room();
    let mut log = Log::default();
    join(&mut room, &mut log, "a", at(100, 100));
    let b = join_with(&mut room, &mut log, "b", at(130, 100), Availability::DO_NOT_DISTURB, screen());
    assert_eq!(room.group_count(), 0);

    // Back online: joins without moving.
    room.update_details(b, DetailsChange { availability: Availability::ONLINE, ..DetailsChange::default() }, &mut log);
    assert_eq!(room.group_count(), 1);

    room.update_details(b, DetailsChange { availability: Availability::BUSY, ..DetailsChange::default() }, &mut log);
    assert_eq!(room.group_count(), 1, "busy is not silent");
    room.update_details(b, DetailsChange { availability: Availability::IDLE, ..DetailsChange::default() }, &mut log);
    assert_eq!(room.group_count(), 1, "idle is not silent");
    room.update_details(
        b,
        DetailsChange { availability: Availability::BACK_IN_A_MOMENT, ..DetailsChange::default() },
        &mut log,
    );
    assert_eq!(room.group_count(), 0);
}

#[test]
fn crossing_a_zone_border_is_a_move_for_who_sees_both_zones() {
    let mut room = room();
    let mut log = Log::default();
    // Watches zones (0,0) and (1,0).
    let both = join(&mut room, &mut log, "both", at(5000, 5000));
    room.set_viewport(both, Viewport { left: 0, top: 0, right: 639, bottom: 10 }, &mut log);
    // Watches zone (0,0) only.
    let left_only = join_with(
        &mut room,
        &mut log,
        "left",
        at(6000, 6000),
        Availability::ONLINE,
        Viewport { left: 0, top: 0, right: 10, bottom: 10 },
    );
    // Watches zone (1,0) only.
    let right_only = join_with(
        &mut room,
        &mut log,
        "right",
        at(7000, 7000),
        Availability::ONLINE,
        Viewport { left: 330, top: 0, right: 340, bottom: 10 },
    );
    let mover = join_with(
        &mut room,
        &mut log,
        "mover",
        at(300, 5),
        Availability::ONLINE,
        Viewport { left: 9000, top: 9000, right: 9001, bottom: 9001 },
    );
    log.take();
    room.move_user(mover, at(330, 5), &mut log);
    assert_eq!(log.for_user(both), vec![format!("userMoved {mover} 330,5")]);
    assert_eq!(log.for_user(left_only), vec![format!("userLeft {mover}")]);
    assert_eq!(log.for_user(right_only), vec![format!("userJoined {mover}")]);
    assert!(log.for_user(mover).is_empty());
}

#[test]
fn a_viewport_change_sends_what_appears_and_what_disappears() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    let far = join(&mut room, &mut log, "far", at(2000, 2000));
    log.take();
    room.set_viewport(a, Viewport { left: 1900, top: 1900, right: 2100, bottom: 2100 }, &mut log);
    assert_eq!(log.for_user(a), vec![format!("userJoined {far}")]);
    log.take();
    room.set_viewport(a, screen(), &mut log);
    assert_eq!(log.for_user(a), vec![format!("userLeft {far}")]);
    log.take();
    room.set_viewport(a, screen(), &mut log);
    assert!(log.0.is_empty(), "same viewport: nothing to do");
}

#[test]
fn leaving_tells_the_watchers_and_frees_the_zones() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    let b = join(&mut room, &mut log, "b", at(500, 500));
    log.take();
    room.leave(b, &mut log);
    assert_eq!(log.0, vec![(vec![a], format!("userLeft {b}"))]);
    room.leave(a, &mut log);
    assert!(room.is_empty());
}

#[test]
fn a_new_connection_from_the_same_tab_replaces_the_old_one() {
    let mut room = room();
    let mut log = Log::default();
    let req = |tab: &str| JoinRequest {
        profile: Profile { uuid: "same".into(), tab_id: Some(tab.into()), ..Profile::default() },
        position: at(0, 0),
        availability: Availability::ONLINE,
        viewport: screen(),
        chat_id: None,
        variables: Default::default(),
    };
    let first = room.join(req("t1"), &mut log);
    assert!(!first.duplicate);
    let other_tab = room.join(req("t2"), &mut log);
    assert!(other_tab.duplicate);
    log.take();
    assert!(room.try_join(req("t1"), &mut log, |_, _| false).is_none());
    assert!(log.take().is_empty());
    assert!(room.user(first.user_id).is_some());
    assert_eq!(room.user_count(), 2);

    let again = room.join(req("t1"), &mut log);
    assert_eq!(again.replaced, Some(first.user_id));
    assert_eq!(room.user_count(), 2);
}

#[test]
fn a_player_is_found_by_uuid_and_by_connection() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "alice", at(10, 20));
    assert_eq!(room.find("alice", None).map(|u| u.id), Some(a));
    assert_eq!(room.find("alice", Some(999)).map(|u| u.position.y), Some(20), "unknown id: any connection");
    assert!(room.find("bob", None).is_none());
}

#[test]
fn hundreds_of_players_in_one_room_stay_consistent() {
    let mut room = room();
    let mut log = Log::default();
    let ids: Vec<UserId> =
        (0..500).map(|n| join(&mut room, &mut log, &format!("u{n}"), at((n % 25) * 40, (n / 25) * 40))).collect();
    for (step, id) in ids.iter().enumerate().cycle().take(5000) {
        let n = step as i32;
        room.move_user(*id, at((n * 37) % 1000, (n * 53) % 1000), &mut log);
    }
    for g in 1..=room.groups_created() as i32 {
        if let Some(group) = room.group(g) {
            assert!(group.users.len() >= 2 && group.users.len() <= 4, "{:?}", group.users);
            for u in &group.users {
                assert_eq!(room.user(*u).unwrap().group, Some(g));
            }
        }
    }
    for id in ids {
        room.leave(id, &mut log);
    }
    assert!(room.is_empty());
    assert_eq!(room.group_count(), 0);
}

#[test]
fn an_emote_reaches_who_sees_the_player_but_not_the_player() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    let b = join(&mut room, &mut log, "b", at(400, 100));
    log.take();
    room.emote(a, "👋", &mut log);
    assert_eq!(log.take(), [(vec![b], format!("emote {a} 👋"))]);
}

#[test]
fn a_locked_bubble_lets_nobody_in_until_it_is_unlocked() {
    let mut room = room();
    let mut log = Log::default();
    let a = join(&mut room, &mut log, "a", at(100, 100));
    let b = join(&mut room, &mut log, "b", at(130, 100));
    log.take();
    room.lock_group(b, true, &mut log);
    assert!(log.take().iter().any(|(to, t)| to.contains(&a) && to.contains(&b) && t.starts_with("groupUpdated")));
    assert_eq!(room.group_members(a), room.group_members(b));
    let c = join(&mut room, &mut log, "c", at(115, 120));
    assert_eq!(room.user(c).unwrap().group, None);
    room.lock_group(a, false, &mut log);
    room.move_user(c, at(116, 120), &mut log);
    assert!(room.user(c).unwrap().group.is_some());
    // Outside a bubble, there is nothing to lock.
    let d = join(&mut room, &mut log, "d", at(3000, 3000));
    log.take();
    room.lock_group(d, true, &mut log);
    assert!(log.take().is_empty());
}

#[test]
fn a_follow_leader_can_pick_up_a_stationary_player_unless_the_group_is_locked() {
    for locked in [false, true] {
        let mut room = room();
        let mut log = Log::default();
        let leader = join(&mut room, &mut log, "leader", at(100, 100));
        let follower = join(&mut room, &mut log, "follower", at(130, 100));
        let nearby = join(&mut room, &mut log, "nearby", at(300, 100));
        let group = room.user(leader).unwrap().group.unwrap();
        room.confirm_follow(follower, leader, &mut log);
        room.lock_group(leader, locked, &mut log);
        log.take();
        room.move_user(leader, at(280, 100), &mut log);
        assert_eq!(room.user(nearby).unwrap().group, (!locked).then_some(group));
        assert_eq!(room.user(leader).unwrap().group, Some(group));
        assert_eq!(room.user(follower).unwrap().group, Some(group));
        assert_eq!(log.for_user(nearby).iter().any(|e| e.starts_with("groupUpdated")), !locked);
    }
}

#[test]
fn a_silent_leaders_follower_does_not_pull_the_bubble_away_from_a_late_arrival() {
    for disconnect in [false, true] {
        let mut room = room();
        let mut log = Log::default();
        let leader = join(&mut room, &mut log, "leader", at(100, 100));
        let follower = join(&mut room, &mut log, "follower", at(130, 100));
        let other = join(&mut room, &mut log, "other", at(100, 100));
        let group = room.user(other).unwrap().group.unwrap();
        room.confirm_follow(follower, leader, &mut log);
        room.update_details(
            leader,
            DetailsChange { availability: Availability::DO_NOT_DISTURB, ..Default::default() },
            &mut log,
        );
        assert_eq!(room.group(group).unwrap().x, 100.0);
        // Within 48 pixels of the remaining head but not the midpoint of both members.
        let late = join(&mut room, &mut log, "late", at(60, 100));
        assert_eq!(room.user(late).unwrap().group, Some(group));
        assert_eq!(room.group(group).unwrap().x, 80.0);
        if disconnect {
            room.leave(leader, &mut log);
        } else {
            room.abort_follow(follower, leader, &mut log);
        }
        assert_eq!(room.group(group).unwrap().x, 290.0 / 3.0);
    }
}

#[test]
fn a_silent_leader_leaving_ends_audio_for_a_distant_follower() {
    let mut room = room();
    let mut log = Log::default();
    let leader = join(&mut room, &mut log, "leader", at(100, 100));
    let follower = join(&mut room, &mut log, "follower", at(130, 100));
    let other = join(&mut room, &mut log, "other", at(100, 100));
    room.confirm_follow(follower, leader, &mut log);
    room.update_details(
        leader,
        DetailsChange { availability: Availability::DO_NOT_DISTURB, ..Default::default() },
        &mut log,
    );
    room.move_user(follower, at(300, 100), &mut log);
    assert!(room.group_members(other).contains(&follower));
    room.leave(leader, &mut log);
    assert!(room.group_members(other).is_empty());
    assert!(room.group_members(follower).is_empty());
}

#[test]
fn a_bubble_of_only_followers_uses_their_midpoint_when_the_leader_goes_silent() {
    let mut room = room();
    let mut log = Log::default();
    let leader = join(&mut room, &mut log, "leader", at(100, 100));
    let first = join(&mut room, &mut log, "first", at(130, 100));
    let second = join(&mut room, &mut log, "second", at(110, 100));
    let group = room.user(leader).unwrap().group.unwrap();
    room.confirm_follow(first, leader, &mut log);
    room.confirm_follow(second, leader, &mut log);
    room.update_details(
        leader,
        DetailsChange { availability: Availability::DO_NOT_DISTURB, ..Default::default() },
        &mut log,
    );
    assert_eq!(room.group(group).unwrap().x, 120.0);
}

#[test]
fn a_distant_follower_keeps_audio_and_the_bubble_reappears_at_the_leader() {
    let mut room = room();
    let mut log = Log::default();
    let leader = join(&mut room, &mut log, "leader", at(100, 100));
    let follower = join(&mut room, &mut log, "follower", at(130, 100));
    room.confirm_follow(follower, leader, &mut log);
    log.take();

    room.move_user(follower, at(300, 100), &mut log);
    assert_eq!(room.group_members(leader), [follower, leader]);
    assert_eq!(room.group(1).unwrap().x, 100.0);
    assert!(log.for_user(leader).contains(&"groupDeleted 1"));
    assert!(!log.0.iter().any(|(_, event)| event.starts_with("leaveSpace")));
    log.take();

    room.move_user(leader, at(270, 100), &mut log);
    assert_eq!(room.group(1).unwrap().x, 270.0);
    assert!(log.for_user(follower).iter().any(|event| event.starts_with("groupUpdated 1")));
    assert_eq!(room.groups_created(), 1);

    room.abort_follow(follower, leader, &mut log);
    assert_eq!(room.group_count(), 1);
    room.move_user(follower, at(100, 100), &mut log);
    assert_eq!(room.group_count(), 0);
}

#[test]
fn either_player_can_end_distant_audio_without_moving_again() {
    for leader_cancels in [false, true] {
        let mut room = room();
        let mut log = Log::default();
        let leader = join(&mut room, &mut log, "leader", at(100, 100));
        let follower = join(&mut room, &mut log, "follower", at(130, 100));
        room.confirm_follow(follower, leader, &mut log);
        room.move_user(follower, at(300, 100), &mut log);
        assert_eq!(room.group_count(), 1);
        log.take();

        let sender = if leader_cancels { leader } else { follower };
        room.abort_follow(sender, leader, &mut log);
        assert_eq!(room.group_count(), 0);
        for user in [leader, follower] {
            assert!(log.for_user(user).iter().any(|event| event.starts_with("leaveSpace")));
        }
    }
}

#[test]
fn leaving_a_follow_chain_rechecks_the_remaining_bubble_without_another_move() {
    for (x, stays) in [(130, true), (500, false)] {
        let mut room = room();
        let mut log = Log::default();
        let leader = join(&mut room, &mut log, "leader", at(100, 100));
        let follower = join(&mut room, &mut log, "follower", at(130, 100));
        let other = join(&mut room, &mut log, "other", at(120, 100));
        room.confirm_follow(follower, leader, &mut log);
        room.move_user(follower, at(x, 100), &mut log);
        assert_eq!(room.group_members(leader).len(), 3);
        log.take();
        room.leave(leader, &mut log);
        assert_eq!(room.group_count(), usize::from(stays));
        for user in [other, follower] {
            assert_eq!(
                log.for_user(user).iter().filter(|event| event.starts_with("leaveSpace")).count(),
                usize::from(!stays)
            );
        }
    }
}

#[test]
fn switching_leaders_releases_followers_of_the_previous_leader() {
    let mut room = room();
    let mut log = Log::default();
    let leader = join(&mut room, &mut log, "leader", at(100, 100));
    let follower = join(&mut room, &mut log, "follower", at(130, 100));
    let other = join(&mut room, &mut log, "other", at(120, 100));
    room.confirm_follow(follower, leader, &mut log);
    room.move_user(follower, at(500, 100), &mut log);
    log.take();
    use wa_core::social::FollowMsg::{Abort, Confirmation};
    assert_eq!(
        room.confirm_follow(leader, other, &mut log),
        [
            Abort { to: leader, leader, follower },
            Abort { to: follower, leader, follower },
            Confirmation { to: other, leader: other, follower: leader },
        ]
    );
    assert!(room.confirm_follow(leader, other, &mut log).is_empty());
    assert!(room.group_members(follower).is_empty());
    assert_eq!(room.group_members(other), [leader, other]);
    assert!(log.for_user(follower).iter().any(|event| event.starts_with("leaveSpace")));
}

#[test]
fn a_leader_walking_away_from_a_third_player_keeps_the_original_space() {
    let mut room = room();
    let mut log = Log::default();
    let leader = join(&mut room, &mut log, "leader", at(100, 100));
    let follower = join(&mut room, &mut log, "follower", at(130, 100));
    let other = join(&mut room, &mut log, "other", at(120, 100));
    room.confirm_follow(follower, leader, &mut log);
    room.move_user(leader, at(300, 100), &mut log);
    assert_eq!(room.group(1).unwrap().users, [follower, leader]);
    assert!(room.group_members(other).is_empty());

    log.take();
    room.leave(leader, &mut log);
    assert!(log.0.contains(&(vec![follower], format!("abort {leader} {follower}"))));
    assert_eq!(room.group_count(), 0);
}

#[test]
fn a_leader_splits_a_full_bubble_into_two_parties() {
    let mut room = room();
    let mut log = Log::default();
    let leader = join(&mut room, &mut log, "leader", at(100, 100));
    let follower = join(&mut room, &mut log, "follower", at(130, 100));
    let a = join(&mut room, &mut log, "a", at(120, 100));
    let b = join(&mut room, &mut log, "b", at(110, 100));
    room.confirm_follow(follower, leader, &mut log);
    room.move_user(leader, at(300, 100), &mut log);
    assert_eq!(room.group(1).unwrap().users, [a, b]);
    assert_eq!(room.group(2).unwrap().users, [leader, follower]);
}

#[test]
fn room_overrides_and_private_changes_control_what_other_players_see() {
    let mut room = room();
    let mut log = AvatarLog::default();
    let mut request = join_request("target", at(100, 100), Availability::ONLINE, screen());
    request.variables = wa_core::user::VisibleVariables::new(Default::default(), Some(Default::default()));
    let id = room.join(request, &mut log).user_id;
    let _viewer = join(&mut room, &mut Log::default(), "viewer", at(130, 100));
    let update = |scope, public, value: &str| DetailsChange {
        variable: Some(PlayerVariable {
            name: "theme".into(),
            scope,
            public,
            value: value.into(),
            persist: true,
            ttl: None,
        }),
        ..Default::default()
    };
    room.update_details(id, update(1, true, "world"), &mut log);
    room.update_details(id, update(0, true, "room"), &mut log);
    room.update_details(id, update(1, true, "new world"), &mut log);
    assert_eq!(log.details.len(), 2);
    assert_eq!(room.user(id).unwrap().appearance.variables.get("theme").unwrap(), "room");
    room.update_details(id, update(0, false, "private"), &mut log);
    assert_eq!(log.details.last().unwrap().2.as_ref().unwrap().value, "");
    assert!(room.user(id).unwrap().appearance.variables.visible().next().is_none());
    room.update_details(id, update(0, false, ""), &mut log);
    let restored = log.details.last().unwrap().2.as_ref().unwrap();
    assert_eq!(restored.value, "new world");
    assert_eq!(restored.scope, 1);
    assert!(!restored.persist);
    assert_eq!(restored.ttl, None);
    room.update_details(id, update(1, false, "private"), &mut log);
    assert!(room.user(id).unwrap().appearance.variables.get("theme").is_none());
    assert_eq!(log.details.last().unwrap().2.as_ref().unwrap().value, "");
    assert!(log.details.iter().all(|(_, _, v)| v.as_ref().is_none_or(|v| v.public && v.value != "private")));
}
