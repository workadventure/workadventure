use crate::harness::*;
use std::collections::HashSet;
use std::time::Duration;
use wa_bot::{Incoming, Sub, Top};
use wa_proto::messages as pb;

#[tokio::test]
async fn short_idle_timeouts_keep_stationary_players_who_answer_websocket_pings() {
    let (server, _) =
        start_with(&[("SECRET_KEY", "test"), ("SOCKET_IDLE_TIMER", "1"), ("CLIENT_DISCONNECTION_RETENTION_MS", "0")])
            .await;
    let room = "http://play.test/_/global/maps.test/idle.json";
    let (active, mut inbox) = bot(&server, room, "Idle", 100, 100).await;
    // Keep the transport open without polling the stream, so no automatic pong is sent.
    let (silent, _unread) = wa_bot::Bot::connect(wa_bot::Options {
        server: server.clone(),
        room_url: room.into(),
        name: "Silent".into(),
        x: 300,
        y: 100,
        viewport: SCREEN,
        availability: 1,
        token: None,
        tab_id: None,
        connection_id: None,
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(2200)).await;
    inbox
        .expect(WAIT, |m| {
            matches!(m, Incoming::Sub(Sub::UserLeftMessage(u)) if u.user_id == silent.user_id).then_some(())
        })
        .await
        .unwrap();
    let (_late, mut observer) = bot(&server, room, "Late", 400, 100).await;
    observer
        .expect(WAIT, |m| {
            matches!(m, Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == active.user_id).then_some(())
        })
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn denied_move_keeps_the_last_forwarded_position_and_applies_its_viewport() {
    let server = start_with(&[("SECRET_KEY", "test")]).await.0;
    let room = "http://play.test/_/global/maps.test/move-limiter.json";
    let (mut alice, mut alice_inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut bob_inbox) = bot(&server, room, "Bob", 400, 100).await;
    let (far, _) = bot(&server, room, "Far", 2500, 2500).await;
    let bob_id = bob.user_id;
    let alice_id = alice.user_id;
    let far_id = far.user_id;

    alice_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == bob_id).then_some(())
        })
        .await
        .unwrap();
    bob_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == alice_id).then_some(())
        })
        .await
        .unwrap();

    for x in 500..600 {
        let viewport = if x == 599 { (2000, 2000, 3000, 3000) } else { SCREEN };
        bob.move_to(x, 100, true, viewport).await.unwrap();
    }
    bob_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == far_id).then_some(())
        })
        .await
        .unwrap();

    alice
        .send(pb::client_to_server_message::Message::ViewportMessage(pb::ViewportMessage {
            left: 4000,
            top: 4000,
            right: 5000,
            bottom: 5000,
        }))
        .await
        .unwrap();
    alice_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserLeftMessage(user)) if user.user_id == bob_id).then_some(())
        })
        .await
        .unwrap();

    let forwarded: Vec<i32> = alice_inbox
        .seen()
        .iter()
        .filter_map(|message| match message {
            Incoming::Sub(Sub::UserMovedMessage(user)) if user.user_id == bob_id => {
                user.position.as_ref().map(|position| position.x)
            }
            _ => None,
        })
        .collect();
    assert!(!forwarded.is_empty(), "the room forwarded admitted moves");
    assert!(forwarded.iter().all(|x| *x < 599), "the denied final move was not forwarded: {forwarded:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn configured_batch_interval_delays_submessages_per_socket() {
    let server = start_with(&[
        ("SECRET_KEY", "test"),
        ("PUSHER_BATCH_INTERVAL_MS", "250"),
        ("PUSHER_BATCH_EARLY_FLUSH_MS", "0"),
    ])
    .await
    .0;
    let room = "http://play.test/_/global/maps.test/batch-interval.json";
    let (_, mut alice_inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, _) = bot(&server, room, "Bob", 400, 100).await;
    alice_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == bob.user_id).then_some(())
        })
        .await
        .unwrap();

    let sent_at = tokio::time::Instant::now();
    bob.move_to(300, 100, true, SCREEN).await.unwrap();
    alice_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserMovedMessage(user)) if user.user_id == bob.user_id).then_some(())
        })
        .await
        .unwrap();
    assert!(
        sent_at.elapsed() >= Duration::from_millis(180),
        "the configured 250 ms batch interval was bypassed: {:?}",
        sent_at.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn viewer_budget_admits_nearest_peers_and_flushes_reduced_moves() {
    let server = start_with(&[
        ("SECRET_KEY", "test"),
        ("PUSHER_VIEWER_BUDGET_ENABLED", "true"),
        ("PUSHER_VIEWER_FULL_RATE_PEERS", "1"),
        ("PUSHER_VIEWER_MAX_PEERS", "2"),
    ])
    .await
    .0;
    let room = "http://play.test/_/global/maps.test/viewer-budget.json";
    let (mut nearest, _nearest_inbox) = bot(&server, room, "Nearest", 500, 500).await;
    let (mut reduced, _reduced_inbox) = bot(&server, room, "Reduced", 700, 500).await;
    let (far, _far_inbox) = bot(&server, room, "Far", 900, 500).await;
    let (_viewer, mut inbox) = bot(&server, room, "Viewer", 1000, 500).await;
    let nearest_id = nearest.user_id;
    let reduced_id = reduced.user_id;
    let far_id = far.user_id;

    inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == nearest_id).then_some(())
        })
        .await
        .unwrap();
    inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == reduced_id).then_some(())
        })
        .await
        .unwrap();
    let joined_ids: HashSet<i32> = inbox
        .seen()
        .iter()
        .filter_map(|message| match message {
            Incoming::Sub(Sub::UserJoinedMessage(user)) => Some(user.user_id),
            _ => None,
        })
        .collect();
    assert_eq!(joined_ids, HashSet::from([nearest_id, reduced_id]));
    assert!(!joined_ids.contains(&far_id), "the third-ranked peer must remain outside the scene budget");

    let sent_at = tokio::time::Instant::now();
    nearest.move_to(510, 500, true, SCREEN).await.unwrap();
    inbox
        .expect(Duration::from_millis(400), |message| {
            matches!(message, Incoming::Sub(Sub::UserMovedMessage(user)) if user.user_id == nearest_id && user.position.as_ref().is_some_and(|position| position.x == 510)).then_some(())
        })
        .await
        .unwrap();
    assert!(sent_at.elapsed() < Duration::from_millis(400), "full-rate moves should not wait for a budget tick");

    reduced.move_to(720, 500, true, SCREEN).await.unwrap();
    inbox
        .expect(Duration::from_secs(3), |message| {
            matches!(message, Incoming::Sub(Sub::UserMovedMessage(user)) if user.user_id == reduced_id && user.position.as_ref().is_some_and(|position| position.x == 720)).then_some(())
        })
        .await
        .unwrap();

    reduced.move_to(730, 500, false, SCREEN).await.unwrap();
    inbox
        .expect(Duration::from_millis(400), |message| {
            matches!(message, Incoming::Sub(Sub::UserMovedMessage(user)) if user.user_id == reduced_id && user.position.as_ref().is_some_and(|position| position.x == 730)).then_some(())
        })
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let stop_updates = inbox
        .seen()
        .iter()
        .filter(|message| {
            matches!(message, Incoming::Sub(Sub::UserMovedMessage(user)) if user.user_id == reduced_id && user.position.as_ref().is_some_and(|position| position.x == 730))
        })
        .count();
    assert_eq!(stop_updates, 1, "the stop must not be replayed by a later reduced-rate flush");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn denied_move_origin_ranks_peers_added_by_its_viewport() {
    let server = start_with(&[
        ("SECRET_KEY", "test"),
        ("PUSHER_VIEWER_BUDGET_ENABLED", "true"),
        ("PUSHER_VIEWER_FULL_RATE_PEERS", "1"),
        ("PUSHER_VIEWER_MAX_PEERS", "1"),
    ])
    .await
    .0;
    let room = "http://play.test/_/global/maps.test/denied-viewer-origin.json";
    let (left, _left_inbox) = bot(&server, room, "Left", 530, 500).await;
    let (right, _right_inbox) = bot(&server, room, "Right", 580, 500).await;
    let (mut viewer, mut inbox) = bot(&server, room, "Viewer", 1000, 800).await;
    let left_id = left.user_id;
    let right_id = right.user_id;

    inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == left_id).then_some(())
        })
        .await
        .unwrap();
    let initially_joined: HashSet<i32> = inbox
        .seen()
        .iter()
        .filter_map(|message| match message {
            Incoming::Sub(Sub::UserJoinedMessage(user)) => Some(user.user_id),
            _ => None,
        })
        .collect();
    assert_eq!(initially_joined, HashSet::from([left_id]));

    let narrow = (2000, 0, 3000, 1000);
    viewer
        .send(pb::client_to_server_message::Message::ViewportMessage(pb::ViewportMessage {
            left: narrow.0,
            top: narrow.1,
            right: narrow.2,
            bottom: narrow.3,
        }))
        .await
        .unwrap();
    inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserLeftMessage(user)) if user.user_id == left_id).then_some(())
        })
        .await
        .unwrap();

    for x in 500..600 {
        let viewport = if x == 599 { SCREEN } else { narrow };
        viewer.move_to(x, 800, true, viewport).await.unwrap();
    }
    inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == right_id).then_some(())
        })
        .await
        .unwrap();

    let joined_ids: HashSet<i32> = inbox
        .seen()
        .iter()
        .filter_map(|message| match message {
            Incoming::Sub(Sub::UserJoinedMessage(user)) => Some(user.user_id),
            _ => None,
        })
        .collect();
    assert!(joined_ids.contains(&right_id), "the denied move's origin must rank the right peer first");
}

#[tokio::test]
async fn moving_a_bubble_updates_existing_observers_before_a_late_join() {
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/center.json";
    let (_watcher, mut live) = bot(&server, room, "Watcher", 400, 100).await;
    let (alice, _) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, _) = bot(&server, room, "Bob", 130, 100).await;
    let center = |m: &Incoming| match m {
        Incoming::Sub(Sub::GroupUpdateMessage(g)) if g.user_ids.contains(&alice.user_id) => {
            let point = g.position.as_ref()?;
            Some((g.group_id, point.x, point.y))
        }
        _ => None,
    };
    let (group, x, y) = live.expect(WAIT, center).await.unwrap();
    assert_eq!((x, y), (115, 100));
    live.clear();
    bob.move_to(141, 105, false, SCREEN).await.unwrap();
    let moved = live.expect(WAIT, center).await.unwrap();
    assert_eq!(moved, (group, 120, 102));
    let (_late, mut late) = bot(&server, room, "Late", 600, 100).await;
    assert_eq!(late.expect(WAIT, center).await.unwrap(), moved);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_players_see_each_other_move_and_form_a_bubble() {
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/e2e.json";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room, "Bob", 400, 100).await;
    assert!(alice.user_id > 0 && bob.user_id > 0 && alice.user_id != bob.user_id);

    // They see each other.
    let b = bob.user_id;
    let a = alice.user_id;
    ia.expect(WAIT, |m| {
        matches!(m, Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == b && u.name == "Bob").then_some(())
    })
    .await
    .unwrap();
    ib.expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == a).then_some(()))
        .await
        .unwrap();

    // An incomplete move must not place Bob beside Alice or start a conversation.
    bob.send(pb::client_to_server_message::Message::UserMovesMessage(pb::UserMovesMessage {
        position: Some(wa_bot::position(120, 100, false)),
        viewport: None,
    }))
    .await
    .unwrap();
    bob.move_to(300, 100, false, SCREEN).await.unwrap();
    ia.expect(WAIT, |m| match m {
        Incoming::Sub(Sub::UserMovedMessage(u)) if u.user_id == b && u.position.as_ref()?.x == 300 => Some(()),
        _ => None,
    })
    .await
    .unwrap();
    assert!(!ia.seen().iter().any(|m| matches!(m, Incoming::Top(Top::JoinSpaceRequestMessage(_)))));
    assert!(!ia.seen().iter().any(|m| {
        matches!(m, Incoming::Sub(Sub::UserMovedMessage(u)) if u.user_id == b && u.position.as_ref().is_some_and(|p| p.x == 120))
    }));

    // Bob walks to Alice: she sees him move, both are put in the same bubble.
    bob.move_to(250, 100, true, SCREEN).await.unwrap();
    bob.move_to(130, 100, false, SCREEN).await.unwrap();
    ia.expect(WAIT, |m| match m {
        Incoming::Sub(Sub::UserMovedMessage(u)) if u.user_id == b && u.position.as_ref()?.x == 130 => Some(()),
        _ => None,
    })
    .await
    .unwrap();
    let space_a = ia
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::JoinSpaceRequestMessage(r)) => Some(r.space_name.clone()),
            _ => None,
        })
        .await
        .unwrap();
    let space_b = ib
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::JoinSpaceRequestMessage(r)) => Some(r.space_name.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(space_a, space_b);
    assert!(space_a.starts_with(&format!("{room}#")));
    ia.expect(WAIT, |m| match m {
        Incoming::Sub(Sub::GroupUpdateMessage(g)) if g.user_ids.contains(&a) && g.user_ids.contains(&b) => Some(()),
        _ => None,
    })
    .await
    .unwrap();

    // The bubble's space: joining gets the answer, then the peer-to-peer switch; watching starts the call.
    let qa = alice.join_space(&space_a, &MEDIA).await.unwrap();
    ia.expect(WAIT, |m| match m {
        Incoming::Top(Top::AnswerMessage(pb::AnswerMessage {
            id,
            answer: Some(pb::answer_message::Answer::JoinSpaceAnswer(j)),
        })) if *id == qa => Some(j.space_user_id.clone()),
        _ => None,
    })
    .await
    .map(|id| assert_eq!(id, alice.space_user_id()))
    .unwrap();
    ia.expect(WAIT, |m| {
        matches!(private_event(m), Some((_, pb::private_space_event::Event::SwitchMessage(s))) if s.strategy == "WEBRTC")
            .then_some(())
    })
    .await
    .unwrap();
    alice.watch_space(&space_a).await.unwrap();
    bob.join_space(&space_b, &MEDIA).await.unwrap();
    bob.watch_space(&space_b).await.unwrap();
    let init = ib
        .expect(WAIT, |m| match m {
            Incoming::Sub(Sub::InitSpaceUsersMessage(i)) => Some(i.users.len()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(init, 2);
    let (bob_id, alice_id) = (bob.space_user_id(), alice.space_user_id());
    let alice_offers = ia
        .expect(WAIT, |m| match private_event(m) {
            Some((sender, pb::private_space_event::Event::WebRtcStartMessage(s))) if sender.space_user_id == bob_id => {
                Some(s.initiator)
            }
            _ => None,
        })
        .await
        .unwrap();
    let bob_offers = ib
        .expect(WAIT, |m| match private_event(m) {
            Some((sender, pb::private_space_event::Event::WebRtcStartMessage(s)))
                if sender.space_user_id == alice_id =>
            {
                Some(s.initiator)
            }
            _ => None,
        })
        .await
        .unwrap();
    // One end offers, the other answers (which one depends on whose watch came first).
    assert_ne!(alice_offers, bob_offers);

    // Bob leaves: Alice sees him go and the bubble disappear.
    bob.close().await;
    ia.expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::UserLeftMessage(u)) if u.user_id == b).then_some(()))
        .await
        .unwrap();
    ia.expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::GroupDeleteMessage(_))).then_some(())).await.unwrap();
}

/// Many rooms active at the same time: every player of every room sees the final position of the others,
/// and nothing leaks between rooms (each room uses its own x offset, so a stray message would show).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_rooms_in_parallel() {
    let server = start().await;
    const ROOMS: i32 = 40;
    const PER_ROOM: i32 = 4;
    let mut tasks = Vec::new();
    for r in 0..ROOMS {
        let server = server.clone();
        tasks.push(tokio::spawn(async move {
            let room = format!("http://play.test/_/global/maps.test/room{r}.json");
            let x = |i: i32| 100 + 200 * i + r;
            let mut bots = Vec::new();
            for i in 0..PER_ROOM {
                bots.push(bot(&server, &room, &format!("r{r}u{i}"), x(i), 500).await);
            }
            let ids: Vec<i32> = bots.iter().map(|(b, _)| b.user_id).collect();
            for step in 0..20 {
                for (i, (b, _)) in bots.iter_mut().enumerate() {
                    b.move_to(x(i as i32), 500 + step, step < 19, SCREEN).await.unwrap();
                }
            }
            for (b, inbox) in bots.iter_mut() {
                for &id in ids.iter().filter(|id| **id != b.user_id) {
                    inbox
                        .expect(WAIT, |m| match m {
                            Incoming::Sub(Sub::UserMovedMessage(u))
                                if u.user_id == id && u.position.as_ref()?.y == 519 =>
                            {
                                Some(())
                            }
                            _ => None,
                        })
                        .await
                        .unwrap_or_else(|e| panic!("room {r}: {}", e.0));
                }
                for m in inbox.seen() {
                    let pos = match m {
                        Incoming::Sub(Sub::UserMovedMessage(u)) => u.position.as_ref(),
                        Incoming::Sub(Sub::UserJoinedMessage(u)) => u.position.as_ref(),
                        _ => None,
                    };
                    if let Some(p) = pos {
                        assert_eq!((p.x - 100) % 200, r, "room {r} saw a player of another room");
                    }
                }
            }
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }
}

/// Hundreds of players in one room: each sees everybody arrive, and the last move of a player reaches all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hundreds_of_players_in_one_room() {
    let server = start().await;
    const N: i32 = 300;
    let room = "http://play.test/_/global/maps.test/big.json";
    let mut bots = Vec::new();
    for i in 0..N {
        // Far enough apart that nobody forms a bubble: this is about the fan-out.
        bots.push(bot(&server, room, &format!("u{i}"), (i % 20) * 50, (i / 20) * 60).await);
    }
    let (mover, _) = &mut bots[0];
    let mover_id = mover.user_id;
    mover.move_to(999, 999, false, SCREEN).await.unwrap();
    let mut handles = Vec::new();
    for (b, mut inbox) in bots.into_iter().skip(1) {
        handles.push(tokio::spawn(async move {
            let mut seen = HashSet::new();
            inbox
                .expect(Duration::from_secs(20), |m| {
                    if let Incoming::Sub(Sub::UserJoinedMessage(u)) = m {
                        seen.insert(u.user_id);
                    }
                    (seen.len() as i32 >= N - 1).then_some(())
                })
                .await
                .unwrap();
            inbox
                .expect(Duration::from_secs(20), |m| match m {
                    Incoming::Sub(Sub::UserMovedMessage(u))
                        if u.user_id == mover_id && u.position.as_ref()?.x == 999 =>
                    {
                        Some(())
                    }
                    _ => None,
                })
                .await
                .unwrap();
            b
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
}

#[tokio::test]
async fn what_a_player_sent_before_leaving_is_handled_before_it_leaves() {
    // 70d0a91b36: the back closed a joinRoom stream with messages still queued behind a slow handler, and lost
    // them (the last variable write of a player navigating away). Here a session reads its inbox to the end
    // before it leaves, and the room handles its commands in that order.
    use pb::client_to_server_message::Message as M;
    let dir = std::env::temp_dir().join(format!("wa-rust-last-write-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let tmj = serde_json::json!({"layers": [{"type": "objectgroup", "objects": [
        {"name": "door", "class": "variable", "properties": [{"name": "default", "value": 0}, {"name": "persist", "value": true}]},
    ]}]});
    std::fs::write(dir.join("maps/v.tmj"), tmj.to_string()).unwrap();
    std::fs::write(
        dir.join("maps/v.wam"),
        r#"{"version":"1.0.0","mapUrl":"./v.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let (server, _maps) = start_with(&[("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]).await;
    let room = "http://play.test/~/maps/v.wam";
    let (_bob, mut ib) = bot(&server, room, "Bob", 3000, 3000).await;
    let (mut alice, _ia) = bot(&server, room, "Alice", 100, 100).await;

    for i in 1..=30 {
        alice
            .send(M::VariableMessage(pb::VariableMessage { name: "door".into(), value: i.to_string() }))
            .await
            .unwrap();
    }
    alice.close().await;
    ib.expect(WAIT, |m| match m {
        Incoming::Sub(Sub::VariableMessage(v)) if v.name == "door" && v.value == "30" => Some(()),
        _ => None,
    })
    .await
    .unwrap();
    let (carol, _ic) = bot(&server, room, "Carol", 200, 200).await;
    let door = carol.joined.variable.iter().find(|v| v.name == "door").map(|v| v.value.clone());
    assert_eq!(door.as_deref(), Some("30"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rejected_resume_does_not_strand_the_original_transport_retention() {
    use futures_util::StreamExt;
    let (server, _, state) = start_state(&[("SECRET_KEY", "test"), ("CLIENT_DISCONNECTION_RETENTION_MS", "50")]).await;
    let request = resume_request(&server);
    let (old_transport, _) = tokio_tungstenite::connect_async(request(None)).await.unwrap();
    let session = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(session) = state.sessions.get(RESUME_ID) {
                break session.clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();

    let (mut rejected_transport, _) = tokio_tungstenite::connect_async(request(Some(u32::MAX))).await.unwrap();
    let rejected = tokio::time::timeout(WAIT, rejected_transport.next()).await.unwrap().unwrap().unwrap();
    assert!(matches!(rejected, tokio_tungstenite::tungstenite::Message::Close(_)));
    drop(rejected_transport);
    drop(old_transport);

    tokio::time::timeout(WAIT, async {
        while !session.is_ended() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the original transport's retention timer must still end the session");
}

#[tokio::test]
async fn peer_close_is_acknowledged_with_the_original_code_and_reason() {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::{
        Message,
        protocol::{CloseFrame, frame::coding::CloseCode},
    };
    let server = start().await;
    let request = resume_request(&server);
    let (mut socket, _) = tokio_tungstenite::connect_async(request(None)).await.unwrap();
    assert!(matches!(socket.next().await, Some(Ok(Message::Binary(_)))));
    let frame = CloseFrame { code: CloseCode::Normal, reason: "leaving the room".into() };
    socket.close(Some(frame.clone())).await.unwrap();
    tokio::time::timeout(WAIT, async {
        while let Some(message) = socket.next().await {
            if let Message::Close(reply) = message.unwrap() {
                assert_eq!(reply, Some(frame));
                return;
            }
        }
        panic!("transport closed without acknowledging the peer");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn only_the_current_owner_of_a_connection_id_is_retained() {
    use tokio_tungstenite::connect_async;
    let (server, _, state) =
        start_state(&[("SECRET_KEY", "test"), ("CLIENT_DISCONNECTION_RETENTION_MS", "60000")]).await;
    let request = resume_request(&server);
    let (old, _) = connect_async(request(None)).await.unwrap();
    let wait_owner = async |tab: &str| {
        tokio::time::timeout(WAIT, async {
            loop {
                if let Some(session) = state.sessions.get(RESUME_ID)
                    && session.info.tab_id == tab
                {
                    return session.clone();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap()
    };
    let previous = wait_owner("resume-tab").await;
    let mut fresh = request(None);
    *fresh.uri_mut() = fresh.uri().to_string().replace("resume-tab", "next-tab").parse().unwrap();
    let (mut active, _) = connect_async(fresh).await.unwrap();
    let current = wait_owner("next-tab").await;
    assert!(!previous.is_ended());
    drop(old);
    tokio::time::timeout(Duration::from_secs(2), async {
        while !previous.is_ended() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("a displaced session cannot be resumed and must not wait for retention");
    assert!(std::sync::Arc::ptr_eq(&current, &state.sessions.get(RESUME_ID).unwrap()));
    assert!(!current.is_ended());

    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    let (resumed, _) = connect_async(request(Some(0))).await.unwrap();
    tokio::time::timeout(WAIT, async {
        while let Some(message) = active.next().await {
            if let Message::Close(Some(frame)) = message.unwrap() {
                assert_eq!(frame.reason.as_str(), "Replaced by a reconnected socket");
                return;
            }
        }
        panic!("current transport did not receive a replacement close");
    })
    .await
    .unwrap();
    drop(resumed);
    let (_replacement, _) = connect_async(request(None)).await.unwrap();
    let replacement = wait_owner("resume-tab").await;
    tokio::time::timeout(WAIT, async {
        while !current.is_ended() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("a displaced retention timer must end immediately");
    assert!(!replacement.is_ended());
}

#[tokio::test]
async fn shutdown_refuses_new_connections_and_resumes_and_removes_readiness() {
    let front = tempfile::tempdir().unwrap();
    std::fs::write(front.path().join("index.html"), "<title>Ready</title>").unwrap();
    let (server, _, state) =
        start_state(&[("SECRET_KEY", "test"), ("FRONT_ASSETS_DIRECTORY", front.path().to_str().unwrap())]).await;
    wa_server::front::poll_template(state.clone()).await;
    let request = resume_request(&server);
    let (_active, _) = tokio_tungstenite::connect_async(request(None)).await.unwrap();
    tokio::time::timeout(WAIT, async {
        while !state.sessions.contains_key(RESUME_ID) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let ready = || reqwest::get(format!("{server}/ready"));
    assert_eq!(ready().await.unwrap().status(), 200);
    state.shutdown.send_replace(true);
    assert_eq!(ready().await.unwrap().status(), 503);
    for nonce in [None, Some(0)] {
        let result = tokio_tungstenite::connect_async(request(nonce)).await;
        assert!(matches!(result,Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status()==503));
    }
}

const RESUME_ROOM: &str = "http://play.test/_/global/maps.test/resume.json";
const RESUME_ID: &str = "resume-connection";

fn resume_request(server: &str) -> impl Fn(Option<u32>) -> tokio_tungstenite::tungstenite::http::Request<()> + '_ {
    room_request(server, RESUME_ROOM)
}

fn room_request<'a>(
    server: &'a str,
    room: &'a str,
) -> impl Fn(Option<u32>) -> tokio_tungstenite::tungstenite::http::Request<()> + 'a {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    let connection_id = RESUME_ID;
    let token = wa_server::jwt::create(
        "test",
        wa_server::jwt::Claims { identifier: "resume-user".into(), ..Default::default() },
    );
    move |last_received: Option<u32>| {
        let mut url = reqwest::Url::parse(&format!("{}/ws/room", server.replacen("http", "ws", 1))).unwrap();
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("roomId", room)
                .append_pair("version", "dev")
                .append_pair("chatID", "")
                .append_pair("roomName", "")
                .append_pair("cameraState", "false")
                .append_pair("microphoneState", "false")
                .append_pair("tabId", "resume-tab")
                .append_pair("connectionId", connection_id);
            if let Some(last_received) = last_received {
                query.append_pair("lastReceivedNonce", &last_received.to_string());
            }
        }
        let mut request = url.as_str().into_client_request().unwrap();
        request.headers_mut().insert("Sec-WebSocket-Protocol", HeaderValue::from_str(&token).unwrap());
        request
    }
}

#[tokio::test]
async fn pipelined_events_and_conference_queries_require_a_join_and_use_the_assigned_identity() {
    use futures_util::{SinkExt, StreamExt};
    use pb::{answer_message::Answer, client_to_server_message::Message as M};
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::Message as Ws;

    let dir = std::env::temp_dir().join(format!("wa-join-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(dir.join("maps/entry.wam"),r#"{"version":"2.1.0","mapUrl":"./entry.tmj","areas":[{"id":"a","x":0,"y":0,"width":20,"height":20,"name":"A","visible":true,"properties":[{"id":"door","type":"lockableAreaPropertyData","allowedTags":[]}]}],"entities":{},"entityCollections":[]}"#).unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("JITSI_URL", "meet.test"),
        ("SECRET_JITSI_KEY", "conference"),
    ])
    .await;
    let room = "http://play.test/~/maps/entry.wam";
    let (_observer, mut observer) = bot(&server, room, "Observer", 300, 100).await;
    let (socket, _) = tokio_tungstenite::connect_async(room_request(&server, room)(None)).await.unwrap();
    let (mut sink, stream) = socket.split();
    let mut inbox = wa_bot::Inbox::spawn(stream);
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RoomConnectedMessage(_))).then_some(())).await.unwrap();
    let event = |id, name: &str| {
        M::QueryMessage(pb::QueryMessage {
            id,
            query: Some(pb::query_message::Query::SendEventQuery(pb::SendEventQuery {
                name: name.into(),
                ..Default::default()
            })),
        })
    };
    let frame = |nonce, message| {
        Ws::Binary(
            pb::FrontToPusherWebSocketMessage {
                nonce,
                message: Some(pb::ClientToServerMessage { message: Some(message) }),
            }
            .encode_to_vec()
            .into(),
        )
    };
    sink.send(frame(1, event(1, "before"))).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(1)).await.unwrap(), Answer::Error(_)));

    let conference = |id| {
        M::QueryMessage(pb::QueryMessage {
            id,
            query: Some(pb::query_message::Query::JitsiJwtQuery(pb::JitsiJwtQuery { jitsi_room: "board".into() })),
        })
    };
    sink.send(frame(2, conference(3))).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(3)).await.unwrap(), Answer::Error(_)));

    let write = |value: &str| M::VariableMessage(pb::VariableMessage { name: "score".into(), value: value.into() });
    let lock = |value: &str| {
        M::SetAreaPropertyVariableMessage(pb::SetAreaPropertyVariableMessage {
            area_id: "a".into(),
            property_id: "door".into(),
            key: "lock".into(),
            value: value.into(),
        })
    };
    sink.feed(frame(3, write("1"))).await.unwrap();
    sink.feed(frame(4, lock("true"))).await.unwrap();
    // Pipeline Join and the next commands without waiting for RoomJoined.
    sink.feed(frame(
        5,
        M::JoinRoomFrontMessage(pb::JoinRoomFrontMessage {
            position_message: Some(pb::PositionMessage { x: 100, y: 100, ..Default::default() }),
            viewport_message: Some(pb::ViewportMessage { left: 0, top: 0, right: 640, bottom: 480 }),
            name: "Alice".into(),
            availability_status: 1,
        }),
    ))
    .await
    .unwrap();
    sink.feed(frame(6, write("2"))).await.unwrap();
    sink.feed(frame(7, lock("false"))).await.unwrap();
    sink.feed(frame(8, conference(4))).await.unwrap();
    sink.send(frame(9, event(2, "after"))).await.unwrap();
    let sender = inbox
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::RoomJoinedMessage(join)) => Some(join.current_user_id),
            _ => None,
        })
        .await
        .unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(2)).await.unwrap(), Answer::SendEventAnswer(_)));
    let Answer::JitsiJwtAnswer(reply) = inbox.expect(WAIT, answer_to(4)).await.unwrap() else {
        panic!("pipelined conference query lost the pending join");
    };
    let claims = wa_server::jwt::open("conference", &reply.jwt).unwrap();
    assert_eq!(claims["context"]["user"]["id"], sender);
    assert_eq!(claims["context"]["user"]["name"], "Alice");
    for recipient in [&mut inbox, &mut observer] {
        let score = recipient
            .expect(WAIT, |m| match m {
                Incoming::Sub(Sub::VariableMessage(v)) if v.name == "score" => Some(v.value.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(score, "2");
        let state = recipient
            .expect(WAIT, |m| match m {
                Incoming::Sub(Sub::AreaPropertyVariableMessage(v)) if v.property_id == "door" => Some(v.value.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(state, "false");
        let first = recipient
            .expect(WAIT, |m| match m {
                Incoming::Sub(Sub::ReceivedEventMessage(e)) => Some((e.name.clone(), e.sender_id)),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(first, ("after".into(), Some(sender)));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn resume_join() -> pb::client_to_server_message::Message {
    pb::client_to_server_message::Message::JoinRoomFrontMessage(pb::JoinRoomFrontMessage {
        position_message: Some(pb::PositionMessage { x: 100, y: 100, ..Default::default() }),
        viewport_message: Some(pb::ViewportMessage { left: 0, top: 0, right: 640, bottom: 480 }),
        name: "Alice".into(),
        availability_status: 1,
    })
}

#[tokio::test]
async fn room_broadcasts_reach_loading_clients_but_targeted_events_require_a_joined_id() {
    use futures_util::{SinkExt, StreamExt};
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::Message as Ws;
    use wa_server::room_actor::RoomCmd;

    let (server, _, state) = start_state(&[("SECRET_KEY", "test")]).await;
    let (mut player, mut replies) = bot(&server, RESUME_ROOM, "Sender", 400, 400).await;
    let (socket, _) = tokio_tungstenite::connect_async(resume_request(&server)(None)).await.unwrap();
    let (mut sink, stream) = socket.split();
    let mut inbox = wa_bot::Inbox::spawn(stream);
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RoomConnectedMessage(_))).then_some(())).await.unwrap();

    let room = state.rooms.get(RESUME_ROOM).unwrap();
    for (name, targets) in [("private", vec![player.user_id]), ("broadcast", vec![])] {
        let q = player
            .query(pb::query_message::Query::SendEventQuery(pb::SendEventQuery {
                name: name.into(),
                target_user_ids: targets,
                data: None,
            }))
            .await
            .unwrap();
        replies.expect(WAIT, answer_to(q)).await.unwrap();
    }
    let broadcast = |name: &str| RoomCmd::Event { sender: None, name: name.into(), data: None, targets: vec![] };
    let received = |m: &Incoming| match m {
        Incoming::Sub(Sub::ReceivedEventMessage(e)) => Some((e.name.clone(), e.sender_id)),
        _ => None,
    };
    assert!(room.send(broadcast("loading")).await.is_ok());
    inbox.expect(WAIT, |m| received(m).filter(|(name, _)| name == "loading")).await.unwrap();
    let frame = pb::FrontToPusherWebSocketMessage {
        nonce: 1,
        message: Some(pb::ClientToServerMessage { message: Some(resume_join()) }),
    };
    sink.send(Ws::Binary(frame.encode_to_vec().into())).await.unwrap();
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RoomJoinedMessage(_))).then_some(())).await.unwrap();
    assert!(room.send(broadcast("joined")).await.is_ok());
    inbox.expect(WAIT, |m| received(m).filter(|(name, _)| name == "joined")).await.unwrap();
    assert_eq!(
        inbox.seen().iter().filter_map(received).collect::<Vec<_>>(),
        [("broadcast".into(), Some(player.user_id)), ("loading".into(), None), ("joined".into(), None)]
    );
}

#[tokio::test]
async fn map_edits_continue_between_room_connected_and_join_without_duplicates() {
    use futures_util::{SinkExt, StreamExt};
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::Message as Ws;

    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/t.wam"),
        r#"{"version":"1.0.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut editor, mut replies) = bot(&server, room, "Editor", 400, 400).await;
    let (socket, _) = tokio_tungstenite::connect_async(room_request(&server, room)(None)).await.unwrap();
    let (mut sink, stream) = socket.split();
    let mut inbox = wa_bot::Inbox::spawn(stream);
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RoomConnectedMessage(_))).then_some(())).await.unwrap();

    for id in ["loading", "joined", "last"] {
        let area = pb::CreateAreaMessage { id: id.into(), width: 64, height: 64, ..Default::default() };
        editor.send(edit(id, pb::edit_map_message::Message::CreateAreaMessage(area))).await.unwrap();
        let received = |m: &Incoming| edit_echo(m).filter(|c| c.id == id).map(|_| ());
        replies.expect(WAIT, received).await.unwrap();
        inbox.expect(WAIT, received).await.unwrap();
        if id == "loading" {
            let frame = pb::FrontToPusherWebSocketMessage {
                nonce: 1,
                message: Some(pb::ClientToServerMessage { message: Some(resume_join()) }),
            };
            sink.send(Ws::Binary(frame.encode_to_vec().into())).await.unwrap();
            inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RoomJoinedMessage(_))).then_some(())).await.unwrap();
        }
    }
    let ids = inbox.seen().iter().filter_map(edit_echo).map(|c| c.id.as_str()).collect::<Vec<_>>();
    assert_eq!(ids, ["loading", "joined", "last"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn losing_the_room_during_join_ends_the_session() {
    use futures_util::{SinkExt, StreamExt};
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::Message as Ws;
    use wa_server::room_actor::{PlayerVariableScope, RoomCmd};

    let (server, _, state) = start_state(&[("SECRET_KEY", "test")]).await;
    let (sender, mut mailbox) = tokio::sync::mpsc::channel(4);
    let _room = state.rooms.get_or_spawn(RESUME_ROOM, || sender);
    let (mut socket, _) = tokio_tungstenite::connect_async(resume_request(&server)(None)).await.unwrap();
    let frame = pb::FrontToPusherWebSocketMessage {
        nonce: 1,
        message: Some(pb::ClientToServerMessage { message: Some(resume_join()) }),
    };
    socket.send(Ws::Binary(frame.encode_to_vec().into())).await.unwrap();
    tokio::time::timeout(WAIT, async {
        loop {
            match mailbox.recv().await.unwrap() {
                RoomCmd::Connect { .. } => {}
                RoomCmd::PlayerVariableGroup(reply) => reply.send(PlayerVariableScope::Room).unwrap(),
                RoomCmd::Join { .. } => break,
                _ => panic!("unexpected command before join"),
            }
        }
        drop(mailbox);
        loop {
            if let Ws::Close(Some(close)) = socket.next().await.unwrap().unwrap() {
                assert_eq!(u16::from(close.code), wa_server::session::CLOSE_SESSION_DESTROYED);
                break;
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn losing_the_room_after_join_invalidates_a_retained_session() {
    use futures_util::{SinkExt, StreamExt};
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::Message as Ws;

    let (server, _, state) =
        start_state(&[("SECRET_KEY", "test"), ("CLIENT_DISCONNECTION_RETENTION_MS", "60000")]).await;
    // Forward the handshake to a real actor, then close the mailbox seen by the session.
    let actor = wa_server::room_actor::get_or_spawn(&state, "http://play.test/_/global/maps.test/other.json");
    let (sender, mut mailbox) = tokio::sync::mpsc::channel(4);
    let _room = state.rooms.get_or_spawn(RESUME_ROOM, || sender);
    let request = resume_request(&server);
    let (mut socket, _) = tokio_tungstenite::connect_async(request(None)).await.unwrap();
    let frame = pb::FrontToPusherWebSocketMessage {
        nonce: 1,
        message: Some(pb::ClientToServerMessage { message: Some(resume_join()) }),
    };
    socket.send(Ws::Binary(frame.encode_to_vec().into())).await.unwrap();
    tokio::time::timeout(WAIT, async {
        let last = loop {
            tokio::select! {
                cmd = mailbox.recv() => actor.send(cmd.unwrap()).await.unwrap(),
                frame = socket.next() => {
                    if let Ws::Binary(bytes) = frame.unwrap().unwrap() {
                        let env = pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap();
                        if matches!(env.message.and_then(|m| m.message), Some(Top::RoomJoinedMessage(_))) {
                            break env.nonce;
                        }
                    }
                }
            }
        };
        drop(socket);
        assert!(state.sessions.contains_key(RESUME_ID));
        drop(mailbox);
        while state.sessions.contains_key(RESUME_ID) {
            tokio::task::yield_now().await;
        }
        let (mut resumed, _) = tokio_tungstenite::connect_async(request(Some(last))).await.unwrap();
        let Ws::Close(Some(close)) = resumed.next().await.unwrap().unwrap() else { panic!("expected refusal") };
        assert_eq!(u16::from(close.code), 1008);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn a_gap_in_the_clients_replay_requires_a_fresh_session() {
    use futures_util::{SinkExt, StreamExt};
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::Message as Ws;

    let (server, _, state) =
        start_state(&[("SECRET_KEY", "test"), ("CLIENT_DISCONNECTION_RETENTION_MS", "10000")]).await;
    let request = resume_request(&server);
    let (mut original, _) = tokio_tungstenite::connect_async(request(None)).await.unwrap();
    let last = tokio::time::timeout(WAIT, async {
        loop {
            if let Ws::Binary(bytes) = original.next().await.unwrap().unwrap() {
                break pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap().nonce;
            }
        }
    })
    .await
    .unwrap();
    let session = state.sessions.get(RESUME_ID).unwrap().clone();
    drop(original);

    let (mut resumed, _) = tokio_tungstenite::connect_async(request(Some(last))).await.unwrap();
    // The first client command expired offline. The next one must not join the room on its own.
    let frame = pb::FrontToPusherWebSocketMessage {
        nonce: 2,
        message: Some(pb::ClientToServerMessage { message: Some(resume_join()) }),
    };
    resumed.send(Ws::Binary(frame.encode_to_vec().into())).await.unwrap();
    tokio::time::timeout(WAIT, async {
        loop {
            match resumed.next().await.unwrap().unwrap() {
                Ws::Close(Some(close)) => {
                    assert_eq!(u16::from(close.code), 4000);
                    break;
                }
                Ws::Binary(bytes) => {
                    let env = pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap();
                    assert!(!matches!(env.message.and_then(|m| m.message), Some(Top::RoomJoinedMessage(_))));
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert!(session.is_disconnecting());
}

#[tokio::test]
async fn invalid_frames_close_only_the_transport_and_keep_space_membership() {
    use futures_util::{SinkExt, StreamExt};
    use pb::client_to_server_message::Message as M;
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::Message as Ws;

    let (server, _, state) =
        start_state(&[("SECRET_KEY", "test"), ("CLIENT_DISCONNECTION_RETENTION_MS", "10000")]).await;
    let request = resume_request(&server);
    let (mut socket, _) = tokio_tungstenite::connect_async(request(None)).await.unwrap();
    let frame = |nonce, message| {
        Ws::Binary(
            pb::FrontToPusherWebSocketMessage {
                nonce,
                message: Some(pb::ClientToServerMessage { message: Some(message) }),
            }
            .encode_to_vec()
            .into(),
        )
    };
    // Flush both frames together so the space request can arrive before the room task runs.
    socket.feed(frame(1, resume_join())).await.unwrap();
    socket
        .send(frame(
            2,
            M::QueryMessage(pb::QueryMessage {
                id: 1,
                query: Some(pb::query_message::Query::JoinSpaceQuery(pb::JoinSpaceQuery {
                    space_name: "hall".into(),
                    ..Default::default()
                })),
            }),
        ))
        .await
        .unwrap();
    tokio::time::timeout(WAIT, async {
        let mut user = None;
        let mut last = 0;
        loop {
            if let Ws::Binary(bytes) = socket.next().await.unwrap().unwrap() {
                let env = pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap();
                last = last.max(env.nonce);
                match env.message.and_then(|m| m.message) {
                    Some(Top::RoomJoinedMessage(join)) => user = Some(join.current_user_id),
                    Some(Top::AnswerMessage(answer)) => {
                        let Some(pb::answer_message::Answer::JoinSpaceAnswer(join)) = answer.answer else {
                            panic!("pipelined space join failed");
                        };
                        let id = user.expect("room snapshot must precede the space answer");
                        assert_eq!(join.space_user_id, format!("{RESUME_ROOM}_{id}"));
                        break;
                    }
                    _ => {}
                }
            }
        }
        let session = state.sessions.get(RESUME_ID).unwrap().clone();
        assert_eq!(session.user_id(), Some(user.unwrap()));
        for invalid in [vec![0xff; 3], vec![]] {
            socket.send(Ws::Binary(invalid.into())).await.unwrap();
            loop {
                match socket.next().await.unwrap().unwrap() {
                    Ws::Close(Some(close)) => {
                        assert_eq!(u16::from(close.code), 1003);
                        break;
                    }
                    Ws::Binary(bytes) => {
                        last = last.max(pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap().nonce)
                    }
                    _ => {}
                }
            }
            session.push(wa_server::wire::direct(Top::SendUserMessage(Default::default())));
            (socket, _) = tokio_tungstenite::connect_async(request(Some(last))).await.unwrap();
            loop {
                if let Ws::Binary(bytes) = socket.next().await.unwrap().unwrap() {
                    let env = pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap();
                    assert!(env.nonce > last);
                    last = env.nonce;
                    if matches!(env.message.and_then(|m| m.message), Some(Top::SendUserMessage(_))) {
                        break;
                    }
                }
            }
            assert_eq!(state.sessions.get(RESUME_ID).unwrap().user_id(), user);
        }
        let (mut observer, mut inbox) = bot(&server, RESUME_ROOM, "Observer", 400, 100).await;
        let query = observer.join_space("hall", &[]).await.unwrap();
        inbox
            .expect(WAIT, |m| matches!(m, Incoming::Top(Top::AnswerMessage(a)) if a.id == query).then_some(()))
            .await
            .unwrap();
        observer.watch_space("hall").await.unwrap();
        let alice = session.space_user_id().unwrap();
        let present = inbox
            .expect(WAIT, |m| match m {
                Incoming::Sub(Sub::InitSpaceUsersMessage(init)) if init.space_name == "hall" => {
                    Some(init.users.iter().any(|u| u.space_user_id == alice))
                }
                _ => None,
            })
            .await
            .unwrap();
        assert!(present);
        observer.close().await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn reentering_the_viewport_restores_only_an_active_voice_indicator() {
    use pb::client_to_server_message::Message as M;
    let server = start().await;
    let room = "http://play.test/voice-on-reentry";
    let (mut alice, _stream) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut inbox) = bot(&server, room, "Bob", 400, 100).await;
    let id = alice.user_id;
    let view = |left| M::ViewportMessage(pb::ViewportMessage { left, top: 0, right: left + 1000, bottom: 1000 });
    let joined = |message: &Incoming| {
        matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == id).then_some(())
    };
    let left = |message: &Incoming| {
        matches!(message, Incoming::Sub(Sub::UserLeftMessage(user)) if user.user_id == id).then_some(())
    };
    let voice = |message: &Incoming| match message {
        Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(update)) if update.user_id == id => {
            update.details.as_ref()?.show_voice_indicator
        }
        _ => None,
    };

    let speaking = |show| {
        M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            show_voice_indicator: Some(show),
            ..Default::default()
        })
    };
    inbox.expect(WAIT, joined).await.unwrap();
    alice.send(speaking(true)).await.unwrap();
    assert!(inbox.expect(WAIT, voice).await.unwrap());
    // An unrelated appearance update must not reset the last speaking transition.
    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage { outline_color: Some(42), ..Default::default() }))
        .await
        .unwrap();
    inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(update)) if update.user_id == id => {
                (update.details.as_ref()?.outline_color == Some(42)).then_some(())
            }
            _ => None,
        })
        .await
        .unwrap();
    bob.send(view(4000)).await.unwrap();
    inbox.expect(WAIT, left).await.unwrap();
    inbox.clear();

    bob.send(view(0)).await.unwrap();
    inbox.expect(WAIT, joined).await.unwrap();
    // The client resets the indicator at join, so an earlier update would be lost.
    inbox.clear();
    assert!(inbox.expect(WAIT, voice).await.unwrap());
    inbox.clear();
    alice.send(speaking(false)).await.unwrap();
    assert!(!inbox.expect(WAIT, voice).await.unwrap());
    bob.send(view(4000)).await.unwrap();
    inbox.expect(WAIT, left).await.unwrap();
    inbox.clear();

    bob.send(view(0)).await.unwrap();
    inbox.expect(WAIT, joined).await.unwrap();
    // The next departure bounds the snapshot without relying on a timeout.
    bob.send(view(4000)).await.unwrap();
    inbox.expect(WAIT, left).await.unwrap();
    assert!(inbox.seen().iter().all(|message| voice(message).is_none()));
}

#[tokio::test]
async fn initial_chat_id_survives_leaving_and_reentering_the_viewport() {
    let server = start_with(&[("SECRET_KEY", "test")]).await.0;
    let room = "http://play.test/_/global/maps.test/chat.json";
    let chat_id = "@alice:example.test";
    let (alice, _stream) = wa_bot::Bot::connect_with_chat_id(
        wa_bot::Options {
            server: server.clone(),
            room_url: room.into(),
            name: "Alice".into(),
            x: 100,
            y: 100,
            viewport: SCREEN,
            availability: 1,
            token: None,
            tab_id: None,
            connection_id: None,
        },
        chat_id,
    )
    .await
    .unwrap();
    let (mut bob, mut inbox) = bot(&server, room, "Bob", 400, 100).await;
    let joined = |message: &Incoming| match message {
        Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == alice.user_id => Some(user.chat_id.clone()),
        _ => None,
    };
    assert_eq!(inbox.expect(WAIT, joined).await.unwrap().as_deref(), Some(chat_id));
    let view = |left| {
        pb::client_to_server_message::Message::ViewportMessage(pb::ViewportMessage {
            left,
            top: 0,
            right: left + 1000,
            bottom: 1000,
        })
    };
    bob.send(view(4000)).await.unwrap();
    inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Sub(Sub::UserLeftMessage(user)) if user.user_id == alice.user_id).then_some(())
        })
        .await
        .unwrap();
    inbox.clear();
    bob.send(view(0)).await.unwrap();
    assert_eq!(inbox.expect(WAIT, joined).await.unwrap().as_deref(), Some(chat_id));
}
