use crate::harness::*;
use wa_bot::{Incoming, Sub, Top};
use wa_proto::messages as pb;

#[tokio::test]
async fn a_large_room_snapshot_precedes_the_visible_peer_without_disconnect() {
    large_room_joins(1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "sustained WebSocket load with more than 512 MiB of room snapshots"]
async fn sustained_room_joins_release_session_and_resume_budgets() {
    large_room_joins(64).await;
}

async fn large_room_joins(rounds: usize) {
    let dir = std::env::temp_dir().join(format!("wa-large-join-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..4 {
        std::fs::write(
            dir.join(format!("large{i}.wam")),
            r#"{"version":"1.0.0","mapUrl":"./large.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
        )
        .unwrap();
    }
    let value = "x".repeat(2 * 1024 * 1024 + 1);
    let tmj = serde_json::json!({"layers":[{"type":"objectgroup","objects":[{
        "name":"board","class":"variable","properties":[{"name":"default","value":value}]
    }]}]});
    std::fs::write(dir.join("large.tmj"), tmj.to_string()).unwrap();
    let (server, _maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("SERVER_OUTBOX_BUDGET_MB", "1"),
        ("SERVER_RESUME_BUDGET_MB", "4"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
    ])
    .await;
    let join_pair = async |index| {
        let url = format!("http://play.test/~/large{index}.wam");
        let room = url.as_str();
        let (alice, mut observer) = bot(&server, room, "Alice", 100, 100).await;
        for round in 0..rounds {
            let (mut bob, mut inbox) = bot(&server, room, "Bob", 300, 300).await;
            assert_eq!(bob.joined.variable[0].value.len(), value.len() + 2);
            inbox
                .expect(WAIT, |message| {
                    matches!(message, Incoming::Sub(Sub::UserJoinedMessage(user)) if user.user_id == alice.user_id)
                        .then_some(())
                })
                .await
                .unwrap();
            bob.move_to(310, 310, false, SCREEN).await.unwrap();
            let id = bob.user_id;
            observer
                .expect(WAIT, |message| {
                    matches!(message, Incoming::Sub(Sub::UserMovedMessage(user)) if user.user_id == id).then_some(())
                })
                .await
                .unwrap();
            if round + 1 == rounds {
                bob.send(pb::client_to_server_message::Message::VariableMessage(pb::VariableMessage {
                    name: "board".into(),
                    value: "true".into(),
                }))
                .await
                .unwrap();
                inbox
                    .expect(WAIT, |message| {
                        matches!(message, Incoming::Sub(Sub::VariableMessage(v)) if v.name=="board" && v.value=="true")
                            .then_some(())
                    })
                    .await
                    .unwrap();
            }
            bob.close().await;
            observer
                .expect(WAIT, |message| {
                    matches!(message, Incoming::Sub(Sub::UserLeftMessage(user)) if user.user_id == id).then_some(())
                })
                .await
                .unwrap();
            observer.clear();
        }
        alice.close().await;
    };
    tokio::join!(join_pair(0), join_pair(1), join_pair(2), join_pair(3));
    tokio::time::timeout(WAIT, async {
        while !state.sessions.is_empty()
            || !state.rooms.live().is_empty()
            || state.budgets.outboxes.used() != 0
            || state.budgets.resume.used() != 0
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("all rooms, sessions and queue charges must be released");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn an_external_tiled_map_supplies_variables_only_when_the_network_policy_allows_it() {
    use axum::{Json, Router, extract::OriginalUri, routing::get};
    use serde_json::json;

    let (requests, mut received) = tokio::sync::mpsc::unbounded_channel();
    let routes = Router::new().fallback(get(move |OriginalUri(uri): OriginalUri| {
        requests.send(uri.to_string()).unwrap();
        async {
            Json(json!({"layers":[{"type":"objectgroup","objects":[{
                "name":"door", "class":"variable", "properties":[{"name":"default","value":false}]
            }]}]}))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let url = format!("{origin}/Team%20Room.tmj?v=2#start");
    let provider = tokio::spawn(async move { axum::serve(listener, routes).await });
    let dir = std::env::temp_dir().join(format!("wa-external-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let shadow = json!({"layers":[{"type":"objectgroup","objects":[{
        "name":"wrongDoor", "class":"variable", "properties":[{"name":"default","value":true}]
    }]}]});
    std::fs::write(dir.join("Team Room.tmj"), shadow.to_string()).unwrap();
    let mounted = format!("{origin}/storage/");
    for (storage, reference) in [("https://maps.test", url.as_str()), (mounted.as_str(), "/Team%20Room.tmj?v=2#start")]
    {
        std::fs::write(dir.join("maps/main.wam"), wa_core::wam::Wam::fresh(reference, b"{}").to_json()).unwrap();
        for allowed in [false, true] {
            let (server, _) = start_with(&[
                ("SECRET_KEY", "test"),
                ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
                ("PUBLIC_MAP_STORAGE_URL", storage),
                ("STORE_VARIABLES_FOR_LOCAL_MAPS", if allowed { "true" } else { "false" }),
            ])
            .await;
            let (mut client, mut inbox) = bot(&server, "https://play.test/~/maps/main.wam", "Alice", 100, 100).await;
            if allowed {
                let [variable] = client.joined.variable.as_slice() else { panic!("expected the external map default") };
                assert_eq!((variable.name.as_str(), variable.value.as_str()), ("door", "false"));
                assert_eq!(received.try_recv().unwrap(), "/Team%20Room.tmj?v=2");
            } else {
                assert!(client.joined.variable.is_empty());
                assert!(received.try_recv().is_err());
                client
                    .send(pb::client_to_server_message::Message::VariableMessage(pb::VariableMessage {
                        name: "door".into(),
                        value: "true".into(),
                    }))
                    .await
                    .unwrap();
                inbox
                    .expect(WAIT, |m| {
                        matches!(m, Incoming::Top(Top::ErrorMessage(error)) if error.message.contains("read-only"))
                            .then_some(())
                    })
                    .await
                    .unwrap();
            }
        }
    }
    provider.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn room_variables_follow_the_map_rights_and_reach_who_may_read_them() {
    use pb::client_to_server_message::Message as M;
    let dir = std::env::temp_dir().join(format!("wa-rust-vars-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/v.wam"),
        r#"{"version":"1.0.0","mapUrl":"./v.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let variable = |name: &str, props: serde_json::Value| serde_json::json!({"name": name, "class": "variable", "properties": props});
    let tmj = serde_json::json!({"layers": [{"type": "objectgroup", "objects": [
        variable("door", serde_json::json!([{"name": "default", "value": false}, {"name": "persist", "value": true}])),
        variable("secret", serde_json::json!([{"name": "readableBy", "value": "vip"}])),
        variable("locked", serde_json::json!([{"name": "writableBy", "value": "admin"}])),
    ]}]});
    std::fs::write(dir.join("maps/v.tmj"), tmj.to_string()).unwrap();
    let (server, _maps) = start_with(&[("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]).await;
    let room = "http://play.test/~/maps/v.wam";
    let var =
        |name: &str, value: &str| M::VariableMessage(pb::VariableMessage { name: name.into(), value: value.into() });
    let seen_var = |name: &'static str| {
        move |m: &Incoming| match m {
            Incoming::Sub(Sub::VariableMessage(v)) if v.name == name => Some(v.value.clone()),
            _ => None,
        }
    };

    // Defaults come with the room.
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    assert_eq!(
        alice.joined.variable.iter().map(|v| (v.name.as_str(), v.value.as_str())).collect::<Vec<_>>(),
        [("door", "false")]
    );
    let (_bob, mut ib) = bot(&server, room, "Bob", 3000, 3000).await;

    // A change reaches everyone, the writer included, however far.
    alice.send(var("door", "true")).await.unwrap();
    assert_eq!(ib.expect(WAIT, seen_var("door")).await.unwrap(), "true");
    assert_eq!(ia.expect(WAIT, seen_var("door")).await.unwrap(), "true");
    // One readable by a tag nobody here has goes to nobody, but is kept.
    alice.send(var("secret", "\"s\"")).await.unwrap();
    alice.send(var("door", "false")).await.unwrap();
    ib.expect(WAIT, |m| (seen_var("door")(m).as_deref() == Some("false")).then_some(())).await.unwrap();
    assert!(ib.seen().iter().all(|m| seen_var("secret")(m).is_none()));
    let (carol, _ic) = bot(&server, room, "Carol", 200, 200).await;
    assert_eq!(carol.joined.variable.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["door"]);

    // Without the tag to write it: an error, then the connection ends (the map was read less than 10 s ago).
    alice.send(var("locked", "1")).await.unwrap();
    let error = ia
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::ErrorMessage(e)) => Some(e.message.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert!(error.contains("Required tag: \"admin\""), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn entity_sounds_reach_the_sender_and_distant_players_only_in_the_current_room() {
    use pb::client_to_server_message::Message as M;
    let storage = storage_with(&["maps/sounds.wam", "maps/other.wam"]);
    let server = start_with(&[("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", &storage)]).await.0;
    let room = "http://play.test/~/maps/sounds.wam";
    let (mut alice, mut sender) = bot(&server, room, "Alice", 9000, 9000).await;
    let (_bob, mut distant) = bot(&server, room, "Bob", 100, 100).await;
    let (mut carol, mut other) = bot(&server, "http://play.test/~/maps/other.wam", "Carol", 100, 100).await;
    let sound = |id: &str| pb::EntityMessage {
        entity_id: id.into(),
        entity_event: Some(pb::EntityEvent {
            event: Some(pb::entity_event::Event::EntitySoundPlayed(pb::EntitySoundPlayed {
                sound_url: "./media/ding.ogg?volume=1".into(),
            })),
        }),
    };
    alice.send(M::EntityMessage(pb::EntityMessage { entity_id: "empty".into(), entity_event: None })).await.unwrap();
    let bell = sound("bell");
    alice.send(M::EntityMessage(bell.clone())).await.unwrap();
    let entity = |msg: &Incoming| match msg {
        Incoming::Sub(Sub::EntityMessage(event)) => Some(event.clone()),
        _ => None,
    };
    assert_eq!(sender.expect(WAIT, entity).await.unwrap(), bell);
    assert_eq!(distant.expect(WAIT, entity).await.unwrap(), bell);
    let chime = sound("chime");
    carol.send(M::EntityMessage(chime.clone())).await.unwrap();
    assert_eq!(other.expect(WAIT, entity).await.unwrap(), chime);
}

fn item_event(item_id: i32, state: &str, parameters: &str) -> pb::client_to_server_message::Message {
    pb::client_to_server_message::Message::ItemEventMessage(pb::ItemEventMessage {
        item_id,
        event: "toggle".into(),
        state_json: state.into(),
        parameters_json: parameters.into(),
    })
}

#[tokio::test]
async fn item_replay_preserves_first_seen_order_and_only_normalizes_the_saved_state() {
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/items.json";
    let (mut alice, mut live) = bot(&server, room, "Alice", 100, 100).await;
    let state = r#"{ "level": 1.0, "flags": [false, -0.0], "level": 2.0 }"#;
    for (id, value) in [(9, "false"), (2, "true"), (9, state)] {
        alice.send(item_event(id, value, "{}")).await.unwrap();
    }
    let echoed = live
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::ItemEventMessage(item)) if item.item_id == 9 && item.state_json != "false" => {
                Some(item.state_json.clone())
            }
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(echoed, state);

    let (bob, _) = bot(&server, room, "Bob", 500, 500).await;
    let snapshot: Vec<_> = bob.joined.item.iter().map(|item| (item.item_id, item.state_json.as_str())).collect();
    assert_eq!(snapshot, [(9, r#"{"level":2,"flags":[false,0]}"#), (2, "true")]);
}

/// Broadcasts `events` back to back, then checks that everyone in the room still gets what follows.
async fn events_reach_everyone(room: &str, events: &[(&str, &str)]) {
    let server = start().await;
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut ib) = bot(&server, room, "Bob", 500, 500).await;
    for (state, parameters) in events {
        alice.send(item_event(1, state, parameters)).await.unwrap();
    }
    alice.send(item_event(2, "true", "{}")).await.unwrap();
    for (name, inbox) in [("Alice", &mut ia), ("Bob", &mut ib)] {
        let mut received = 0;
        let last = inbox
            .expect(WAIT, |message| match message {
                Incoming::Sub(Sub::ItemEventMessage(item)) if item.item_id == 1 => {
                    received += 1;
                    None
                }
                Incoming::Sub(Sub::ItemEventMessage(item)) if item.item_id == 2 => Some(()),
                _ => None,
            })
            .await;
        assert!(last.is_ok(), "{name} was disconnected after {received} of {} events", events.len());
        assert_eq!(received, events.len(), "{name}");
    }
}

#[tokio::test]
async fn a_broadcast_larger_than_the_queue_limit_keeps_the_room_connected() {
    let large = format!("\"{}\"", "x".repeat(2 * 1024 * 1024 + 1));
    events_reach_everyone("http://play.test/_/global/maps.test/large-item.json", &[("true", &large)]).await;
}

#[tokio::test]
async fn oversized_broadcast_is_refused_without_interrupting_the_next_action() {
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/item-limit.json";
    let (mut alice, mut sender) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut recipient) = bot(&server, room, "Bob", 500, 500).await;
    let large = format!("\"{}\"", "x".repeat(4 * 1024 * 1024));
    alice.send(item_event(1, "true", &large)).await.unwrap();
    alice.send(item_event(2, "true", "{}")).await.unwrap();
    sender
        .expect(WAIT, |message| match message {
            Incoming::Top(Top::ErrorMessage(e)) if e.message.contains("4 MiB") => Some(()),
            _ => None,
        })
        .await
        .unwrap();
    let next = recipient
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::ItemEventMessage(item)) => Some(item.item_id),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(next, 2);
    let (late, _) = bot(&server, room, "Late", 200, 200).await;
    assert!(late.joined.item.iter().all(|item| item.item_id != 1));
}

#[tokio::test]
async fn a_burst_that_adds_up_to_more_than_the_queue_limit_keeps_the_room_connected() {
    let part = format!("\"{}\"", "x".repeat(900 * 1024));
    events_reach_everyone("http://play.test/_/global/maps.test/item-burst.json", &[("true", part.as_str()); 4]).await;
}

#[tokio::test]
async fn a_late_follow_abort_cannot_undo_a_leader_switch() {
    use pb::client_to_server_message::Message as M;
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/switch.json";
    let (alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room, "Bob", 110, 100).await;
    let (mut carol, mut ic) = bot(&server, room, "Carol", 120, 100).await;
    let (a, b, c) = (alice.user_id, bob.user_id, carol.user_id);
    ia.expect(WAIT, |m| {
        matches!(m, Incoming::Sub(Sub::GroupUpdateMessage(g)) if g.user_ids.contains(&b) && g.user_ids.contains(&c))
            .then_some(())
    })
    .await
    .unwrap();

    let confirm = |leader| M::FollowConfirmationMessage(pb::FollowConfirmationMessage { leader, follower: b });
    let confirmed = |m: &Incoming| match m {
        Incoming::Top(Top::FollowConfirmationMessage(msg)) => Some((msg.leader, msg.follower)),
        _ => None,
    };
    let abort = |m: &Incoming| match m {
        Incoming::Top(Top::FollowAbortMessage(msg)) => Some((msg.leader, msg.follower)),
        _ => None,
    };
    bob.send(confirm(a)).await.unwrap();
    assert_eq!(ia.expect(WAIT, confirmed).await.unwrap(), (a, b));
    bob.send(confirm(c)).await.unwrap();
    assert_eq!(ia.expect(WAIT, abort).await.unwrap(), (a, b));
    assert_eq!(ic.expect(WAIT, confirmed).await.unwrap(), (c, b));

    bob.send(M::FollowAbortMessage(pb::FollowAbortMessage { leader: a, follower: b })).await.unwrap();
    // A reply on Bob's connection proves the room processed his late cancellation first.
    let query = bob
        .query(pb::query_message::Query::SendEventQuery(pb::SendEventQuery {
            name: "after-switch".into(),
            data: None,
            target_user_ids: vec![b],
        }))
        .await
        .unwrap();
    ib.expect(WAIT, answer_to(query)).await.unwrap();
    carol.send(M::FollowAbortMessage(pb::FollowAbortMessage { leader: c, follower: 0 })).await.unwrap();
    assert_eq!(ib.expect(WAIT, abort).await.unwrap(), (c, b));
    assert_eq!(ic.expect(WAIT, abort).await.unwrap(), (c, b));
}

#[tokio::test]
async fn players_reach_each_other_by_events_follows_invitations_items_and_emotes() {
    use pb::client_to_server_message::Message as M;
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/social.json";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room, "Bob", 130, 100).await;
    let (_carol, mut ic) = bot(&server, room, "Carol", 3000, 3000).await;
    let (eve, mut pending) = bot(&server, room, "Eve", 110, 120).await;
    let (a, b) = (alice.user_id, bob.user_id);
    // Wait for the full bubble before sending Alice's request.
    ia.expect(WAIT, |m| {
        matches!(m, Incoming::Sub(Sub::GroupUpdateMessage(g)) if g.user_ids.contains(&b) && g.user_ids.contains(&eve.user_id)).then_some(())
    })
    .await
    .unwrap();

    // An event to the room reaches everyone, the sender included; a targeted one only its target.
    let event = |name: &str, targets: Vec<i32>| {
        pb::query_message::Query::SendEventQuery(pb::SendEventQuery {
            name: name.into(),
            data: None,
            target_user_ids: targets,
        })
    };
    let got = |name: &'static str| {
        move |m: &Incoming| match m {
            Incoming::Sub(Sub::ReceivedEventMessage(e)) if e.name == name => Some(e.sender_id),
            _ => None,
        }
    };
    let q = alice.query(event("hello", vec![])).await.unwrap();
    ia.expect(WAIT, answer_to(q)).await.unwrap();
    for inbox in [&mut ia, &mut ib, &mut ic] {
        assert_eq!(inbox.expect(WAIT, got("hello")).await.unwrap(), Some(a));
    }
    alice.query(event("psst", vec![b, 999])).await.unwrap();
    assert_eq!(ib.expect(WAIT, got("psst")).await.unwrap(), Some(a));
    alice.query(event("after", vec![])).await.unwrap();
    ic.expect(WAIT, got("after")).await.unwrap();
    assert!(ic.seen().iter().all(|m| got("psst")(m).is_none()));

    // Follow: the request reaches the bubble, the confirmation the leader, the abort both.
    alice.send(M::FollowRequestMessage(pb::FollowRequestMessage { leader: a, force_follow: true })).await.unwrap();
    ib.expect(WAIT, |m| matches!(m, Incoming::Top(Top::FollowRequestMessage(r)) if r.leader == a).then_some(()))
        .await
        .unwrap();
    bob.send(M::FollowConfirmationMessage(pb::FollowConfirmationMessage { leader: a, follower: b })).await.unwrap();
    ia.expect(WAIT, |m| matches!(m, Incoming::Top(Top::FollowConfirmationMessage(c)) if c.follower == b).then_some(()))
        .await
        .unwrap();
    alice.send(M::FollowAbortMessage(pb::FollowAbortMessage { leader: a, follower: 0 })).await.unwrap();
    // Bob accepted and Eve did not. Each receives just the cancellation for their state.
    let abort = |m: &Incoming| match m {
        Incoming::Top(Top::FollowAbortMessage(c)) => Some((c.leader, c.follower)),
        _ => None,
    };
    assert_eq!(ib.expect(WAIT, abort).await.unwrap(), (a, b));
    assert_eq!(pending.expect(WAIT, abort).await.unwrap(), (a, 0));
    alice.query(event("after-abort", vec![])).await.unwrap();
    for (inbox, count) in [(&mut ib, 1), (&mut pending, 1), (&mut ic, 0)] {
        inbox.expect(WAIT, got("after-abort")).await.unwrap();
        assert_eq!(inbox.seen().iter().filter_map(abort).count(), count);
    }

    // Items: everyone, the sender included.
    bob.send(item_event(7, "true", "{}")).await.unwrap();
    bob.send(item_event(7, "{", "{}")).await.unwrap();
    bob.send(item_event(7, "false", "[")).await.unwrap();
    bob.query(event("after-items", vec![])).await.unwrap();
    for inbox in [&mut ib, &mut ic] {
        inbox.expect(WAIT, got("after-items")).await.unwrap();
        let items = inbox.seen().iter().filter_map(|message| match message {
            Incoming::Sub(Sub::ItemEventMessage(item)) => Some((item.item_id, item.state_json.as_str())),
            _ => None,
        });
        assert_eq!(items.collect::<Vec<_>>(), [(7, "true")]);
    }
    let (dave, _id) = bot(&server, room, "Dave", 200, 200).await;
    assert_eq!(dave.joined.item.iter().map(|i| (i.item_id, i.state_json.as_str())).collect::<Vec<_>>(), [(7, "true")]);

    // Emotes: emoji only, to who sees the player, not the player.
    bob.send(M::EmotePromptMessage(pb::EmotePromptMessage { emote: "not an emoji".into() })).await.unwrap();
    bob.send(M::EmotePromptMessage(pb::EmotePromptMessage { emote: "👋".into() })).await.unwrap();
    let emote = ia
        .expect(WAIT, |m| match m {
            Incoming::Sub(Sub::EmoteEventMessage(e)) => Some((e.actor_user_id, e.emote.clone())),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(emote, (b, "👋".to_owned()));

    // Invitations: the fourth one to the same person within ten minutes is refused.
    let bob_uuid = ia
        .seen()
        .iter()
        .find_map(|m| match m {
            Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == b => Some(u.user_uuid.clone()),
            _ => None,
        })
        .unwrap();
    for _ in 0..3 {
        alice
            .send(M::MeetingInvitationRequestMessage(pb::MeetingInvitationRequestMessage {
                receiver_user_uuid: bob_uuid.clone(),
                receiver_user_id: None,
            }))
            .await
            .unwrap();
    }
    ib.expect(WAIT, |m| {
        matches!(m, Incoming::Top(Top::MeetingInvitationRequestReceivedMessage(r)) if r.sender_name == "Alice")
            .then_some(())
    })
    .await
    .unwrap();
    alice
        .send(M::MeetingInvitationRequestMessage(pb::MeetingInvitationRequestMessage {
            receiver_user_uuid: bob_uuid.clone(),
            receiver_user_id: None,
        }))
        .await
        .unwrap();
    ia.expect(WAIT, |m| matches!(m, Incoming::Top(Top::MeetingInvitationRequestTooHighMessage(_))).then_some(()))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_map_reload_does_not_flush_retries_before_refresh_completes() {
    use pb::client_to_server_message::Message as M;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::{Notify, Semaphore};
    use wa_server::config::{Config, Env};
    use wa_server::{AppState, router};

    let reload_started = std::sync::Arc::new(Notify::new());
    let reload_started_srv = reload_started.clone();
    let reload_release = std::sync::Arc::new(Semaphore::new(0));
    let reload_release_srv = reload_release.clone();
    let map1_calls = std::sync::Arc::new(AtomicUsize::new(0));
    let map1_calls_srv = map1_calls.clone();

    let meta_started = std::sync::Arc::new(Notify::new());
    let meta_started_srv = meta_started.clone();
    let meta_release = std::sync::Arc::new(Semaphore::new(0));
    let meta_release_srv = meta_release.clone();

    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    let details = std::sync::Arc::new(parking_lot::Mutex::new(serde_json::json!({
        "group": "v1",
        "mapUrl": format!("{admin_url}/map-1"),
    })));
    let next_details = details.clone();

    let tmj_v1 = serde_json::json!({"layers": [{"type": "objectgroup", "objects": [
        {"name": "oldVar", "class": "variable", "properties": [{"name": "default", "value": true}]}
    ]}]});
    let tmj_v2 = serde_json::json!({"layers": [{"type": "objectgroup", "objects": [
        {"name": "oldVar", "class": "variable", "properties": [{"name": "default", "value": true}]},
        {"name": "newVar", "class": "variable", "properties": [{"name": "default", "value": false}]}
    ]}]});

    let admin_app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({
                    "status": "ok", "email": null, "userUuid": "var-user", "tags": ["member"],
                    "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                    "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false,
                }))
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(move || {
                let details = next_details.clone();
                async move { axum::Json(details.lock().clone()) }
            }),
        )
        .route(
            "/map-1",
            axum::routing::get(move || {
                let call = map1_calls_srv.fetch_add(1, Ordering::SeqCst);
                let started = reload_started_srv.clone();
                let release = reload_release_srv.clone();
                let tmj = tmj_v1.clone();
                async move {
                    if call == 1 {
                        started.notify_one();
                        let permit = release.acquire().await.unwrap();
                        permit.forget();
                    }
                    axum::Json(tmj)
                }
            }),
        )
        .route(
            "/map-2",
            axum::routing::get(move || {
                let started = meta_started_srv.clone();
                let release = meta_release_srv.clone();
                let tmj = tmj_v2.clone();
                async move {
                    started.notify_one();
                    let permit = release.acquire().await.unwrap();
                    permit.forget();
                    axum::Json(tmj)
                }
            }),
        );
    let (stop_admin, admin_stopped) = tokio::sync::oneshot::channel();
    let admin_server = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async {
                let _ = admin_stopped.await;
            })
            .await
            .unwrap();
    });

    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("ADMIN_API_TOKEN".to_owned(), "refresh-token".to_owned()),
            ("STORE_VARIABLES_FOR_LOCAL_MAPS".to_owned(), "true".to_owned()),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "remote-admin-token",
        serde_json::json!({}),
        reqwest::Client::new(),
    ));
    let play_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play_listener.local_addr().unwrap());
    let (stop_play, play_stopped) = tokio::sync::oneshot::channel();
    let play_app = router(state.clone());
    let play_server = tokio::spawn(async move {
        axum::serve(play_listener, play_app)
            .with_graceful_shutdown(async {
                let _ = play_stopped.await;
            })
            .await
            .unwrap();
    });

    let room_url = "http://play.test/@/acme/world/lobby";
    let (mut alice, mut ia) = bot(&server, room_url, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room_url, "Bob", 300, 300).await;
    let actor = state.rooms.get(room_url).expect("the connected room should be active");

    // Let the 10-second map reload cooldown pass so a refused variable triggers map_reload.
    tokio::time::sleep(Duration::from_millis(10_100)).await;
    alice
        .send(M::VariableMessage(pb::VariableMessage { name: "newVar".into(), value: "\"ready\"".into() }))
        .await
        .unwrap();
    tokio::time::timeout(WAIT, reload_started.notified()).await.unwrap();
    let ready = alice
        .query(pb::query_message::Query::SendEventQuery(pb::SendEventQuery {
            name: "ready".into(),
            ..Default::default()
        }))
        .await
        .unwrap();
    ia.expect(WAIT, answer_to(ready)).await.unwrap();
    // Bob has no pending writes. His broadcast must not wait on Alice's reload.
    bob.query(pb::query_message::Query::SendEventQuery(pb::SendEventQuery {
        name: "independent".into(),
        ..Default::default()
    }))
    .await
    .unwrap();
    ia.expect(WAIT, |m| {
        matches!(m, Incoming::Sub(Sub::ReceivedEventMessage(e)) if e.name == "independent").then_some(())
    })
    .await
    .unwrap();

    // Start an Admin refresh to map-2 (bumping map_epoch) while map_reload for epoch 0 is in flight.
    *details.lock() = serde_json::json!({
        "group": "v2",
        "mapUrl": format!("{admin_url}/map-2"),
    });
    let response = reqwest::Client::new()
        .post(format!("{server}/room/refresh"))
        .header("Authorization", "refresh-token")
        .json(&serde_json::json!({"roomId": room_url}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    tokio::time::timeout(WAIT, meta_started.notified()).await.unwrap();

    // Let the stale map_reload (epoch 0) finish BEFORE Metadata (epoch 1) finishes.
    reload_release.add_permits(1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    meta_release.add_permits(1);

    ia.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
    ib.expect(WAIT, |m| {
        matches!(m, Incoming::Sub(Sub::ReceivedEventMessage(e)) if e.name == "ready" && e.sender_id == Some(alice.user_id))
            .then_some(())
    })
    .await
    .unwrap();
    assert!(
        ib.seen().iter().any(|m| {
            matches!(m, Incoming::Sub(Sub::VariableMessage(v)) if v.name == "newVar" && v.value == "\"ready\"")
        }),
        "the event must follow the write it announces"
    );
    bob.close().await;
    assert!(
        ia.seen().iter().all(|m| !matches!(m, Incoming::Top(Top::ErrorMessage(_)))),
        "stale map_reload must not refuse queued retries: {:?}",
        ia.seen()
    );
    let (reply, answer) = tokio::sync::oneshot::channel();
    actor
        .send(wa_server::room_actor::RoomCmd::Api(wa_server::room_actor::RoomApiCmd::Read {
            name: "newVar".into(),
            reply,
        }))
        .await
        .unwrap();
    assert_eq!(answer.await.unwrap().unwrap().as_deref(), Some("\"ready\""));

    drop(actor);
    alice.close().await;
    let _ = stop_play.send(());
    let _ = stop_admin.send(());
    play_server.await.unwrap();
    admin_server.await.unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn a_room_replays_pending_writes_after_redis_disconnect_and_reloads_on_another_server() {
    use pb::client_to_server_message::Message as M;
    use redis::AsyncCommands;
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::oneshot;

    let port = std::env::var("WA_TEST_REDIS_PORT").unwrap().parse::<u16>().unwrap();
    let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_port = relay.local_addr().unwrap().port().to_string();
    let (disconnect, cut) = oneshot::channel();
    let (offline, disconnected) = oneshot::channel();
    let (resume, reconnect) = oneshot::channel();

    // Disconnect the first server's multiplexed connection without touching Redis.
    let proxy = tokio::spawn(async move {
        let forward = || async {
            let (mut client, _) = relay.accept().await.unwrap();
            let mut upstream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        };
        tokio::select! {
            _ = cut => (),
            _ = forward() => panic!("Redis connection ended before the outage"),
        }
        offline.send(()).unwrap();
        reconnect.await.unwrap();
        loop {
            forward().await;
        }
    });

    let id = uuid::Uuid::new_v4().to_string();
    let dir = std::env::temp_dir().join(&id);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join(format!("maps/{id}.wam")),
        r#"{"version":"2.1.0","mapUrl":"./state.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let map = serde_json::json!({"layers":[{"type":"objectgroup","objects":[
        {"name":"door","class":"variable","properties":[{"name":"persist","value":true}]},
        {"name":"light","class":"variable","properties":[]},
        {"name":"state","class":"variable","properties":[
            {"name":"persist","value":true},{"name":"default","value":{"steps":[1.0,2.5]}}
        ]}
    ]}]});
    std::fs::write(dir.join("maps/state.tmj"), map.to_string()).unwrap();
    let mut vars = [
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("REDIS_HOST", "127.0.0.1"),
        ("REDIS_PORT", proxy_port.as_str()),
    ];
    let (first, _) = start_with(&vars).await;
    let room = format!("http://play.test/~/maps/{id}.wam");
    let (mut alice, mut incoming) = bot(&first, &room, "Alice", 100, 100).await;
    let default = r#"{"steps":[1,2.5]}"#;
    alice.send(M::VariableMessage(pb::VariableMessage { name: "state".into(), value: default.into() })).await.unwrap();
    disconnect.send(()).unwrap();
    tokio::time::timeout(WAIT, disconnected).await.unwrap().unwrap();
    for (name, value) in [("door", "1"), ("light", "true"), ("door", "2")] {
        alice.send(M::VariableMessage(pb::VariableMessage { name: name.into(), value: value.into() })).await.unwrap();
        incoming
            .expect(WAIT, |message| match message {
                Incoming::Sub(Sub::VariableMessage(v)) if v.name == name && v.value == value => Some(()),
                _ => None,
            })
            .await
            .unwrap();
    }
    assert!(!incoming.seen().iter().any(|m| matches!(m, Incoming::Sub(Sub::VariableMessage(v)) if v.name == "state")));
    let mut redis = redis::Client::open(format!("redis://127.0.0.1:{port}"))
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    assert!(!redis.exists::<_, bool>(&room).await.unwrap());
    resume.send(()).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while redis.hget::<_, _, Option<String>>(&room, "door").await.unwrap().as_deref() != Some("2") {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("queued room writes did not reach Redis after reconnect");
    assert_eq!(redis.hlen::<_, usize>(&room).await.unwrap(), 1);
    let direct_port = port.to_string();
    vars[3].1 = &direct_port;
    let (second, _) = start_with(&vars).await;
    let (bob, _) = bot(&second, &room, "Bob", 100, 100).await;
    let restored: Vec<_> = bob.joined.variable.iter().map(|v| (v.name.as_str(), v.value.as_str())).collect();
    assert_eq!(restored, [("door", "2"), ("state", default)]);
    redis.del::<_, ()>(&room).await.unwrap();
    proxy.abort();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn refreshing_the_same_map_preserves_transient_room_variables() {
    use wa_server::room_actor::{ListenerItem, RoomApiCmd, RoomCmd};

    let maps = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let room = format!("http://play.test/_/variables/{}/map.json", maps.local_addr().unwrap());
    let initial = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let app = axum::Router::new().route(
        "/map.json",
        axum::routing::get(move || {
            let first = initial.swap(false, std::sync::atomic::Ordering::SeqCst);
            async move {
                let variable = |name: &str, value: i32, restricted: bool| {
                    serde_json::json!({
                        "class":"variable","name":name,"properties":[
                            {"name":"default","value":value},
                            {"name":"readableBy","value":if restricted {"vip"} else {""}}
                        ]
                    })
                };
                axum::Json(serde_json::json!({"layers": [{"type":"objectgroup","objects":[
                    variable("score",0,false), variable("granted",42,first),
                    variable("revoked", if first {1} else {99},!first), variable("hidden",if first {2} else {3},true)
                ]}]}))
            }
        }),
    );
    tokio::spawn(async move { axum::serve(maps, app).await });
    let (server, _, state) = start_state(&[("SECRET_KEY", "test"), ("STORE_VARIABLES_FOR_LOCAL_MAPS", "true")]).await;
    let (mut alice, mut inbox) = bot(&server, &room, "Alice", 100, 100).await;
    let actor = state.rooms.get(&room).unwrap();
    alice
        .send(pb::client_to_server_message::Message::VariableMessage(pb::VariableMessage {
            name: "score".into(),
            value: "7".into(),
        }))
        .await
        .unwrap();
    inbox
        .expect(WAIT, |m| {
            matches!(m, Incoming::Sub(Sub::VariableMessage(v)) if v.name == "score" && v.value == "7").then_some(())
        })
        .await
        .unwrap();

    let (tx, mut updates) = tokio::sync::mpsc::channel(4);
    for name in ["score", "granted"] {
        actor.send(RoomCmd::Api(RoomApiCmd::ListenVariable { name: name.into(), tx: tx.clone() })).await.unwrap();
    }
    inbox.clear();
    actor.send(RoomCmd::Refresh).await.unwrap();
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
    for (key, expected) in [("granted", "42"), ("revoked", "")] {
        let actual = inbox
            .expect(WAIT, |m| match m {
                Incoming::Sub(Sub::VariableMessage(v)) if v.name == key => Some(v.value.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(actual, expected);
    }
    assert!(inbox.seen().iter().all(
        |m| !matches!(m,Incoming::Sub(Sub::VariableMessage(v)) if v.name=="hidden" || v.value=="99" || v.name=="score")
    ));

    let (reply, answer) = tokio::sync::oneshot::channel();
    actor.send(RoomCmd::Api(RoomApiCmd::Read { name: "score".into(), reply })).await.unwrap();
    assert_eq!(tokio::time::timeout(WAIT, answer).await.unwrap().unwrap().unwrap().as_deref(), Some("7"));
    let (bob, _) = bot(&server, &room, "Bob", 200, 200).await;
    assert_eq!(bob.joined.variable.iter().find(|v| v.name == "score").map(|v| v.value.as_str()), Some("7"));

    // Neither the refresh nor the unchanged save should reach a Room API subscriber.
    for value in ["7", "8"] {
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor
            .send(RoomCmd::Api(RoomApiCmd::Save {
                room: actor.clone(),
                name: "score".into(),
                value: value.into(),
                reply,
            }))
            .await
            .unwrap();
        assert_eq!(tokio::time::timeout(WAIT, answer).await.unwrap().unwrap(), Ok(()));
    }
    assert!(matches!(updates.try_recv(), Ok(ListenerItem::Update(value)) if value == "8"));
    assert!(updates.is_empty());
}

#[tokio::test]
async fn a_player_write_reloads_an_updated_map_for_everyone() {
    check_updated_map_write(false).await;
}

#[tokio::test]
async fn a_room_api_write_reloads_an_updated_map_for_everyone() {
    check_updated_map_write(true).await;
}

async fn check_updated_map_write(via_api: bool) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wa_server::room_actor::{RoomApiCmd, RoomCmd};

    let maps = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let room = format!("http://play.test/_/variables/{}/map.json", maps.local_addr().unwrap());
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = (started.clone(), release.clone());
    let app = axum::Router::new().route(
        "/map.json",
        axum::routing::get(move || {
            let first = counter.fetch_add(1, Ordering::SeqCst) == 0;
            let (started, release) = gate.clone();
            async move {
                if !first && !via_api {
                    started.notify_one();
                    release.notified().await;
                }
                let name = if first { "old" } else { "myvar" };
                let version = if first { 1 } else { 2 };
                axum::Json(serde_json::json!({"layers": [{"type":"objectgroup","objects":[
                    {"class":"variable","name":name,"properties":[{"name":"default","value":false}]},
                    {"class":"variable","name":"version","properties":[{"name":"default","value":version}]}
                ]}]}))
            }
        }),
    );
    tokio::spawn(async move { axum::serve(maps, app).await });
    let (server, _, state) = start_state(&[("SECRET_KEY", "test"), ("STORE_VARIABLES_FOR_LOCAL_MAPS", "true")]).await;
    let (alice, mut ia) = bot(&server, &room, "Alice", 100, 100).await;
    assert_eq!(alice.joined.variable[0].name, "old");

    let (tx, mut updates) = tokio::sync::mpsc::channel(4);
    state
        .rooms
        .get(&room)
        .unwrap()
        .send(RoomCmd::Api(RoomApiCmd::ListenVariable { name: "version".into(), tx }))
        .await
        .unwrap();
    // The room caches its definitions for ten seconds, even when a second user joins.
    tokio::time::sleep(std::time::Duration::from_millis(10_100)).await;
    let (mut bob, mut ib) = bot(&server, &room, "Bob", 200, 200).await;
    assert_eq!(bob.joined.variable[0].name, "old");
    assert_eq!(requests.load(Ordering::SeqCst), 1);

    let value = r#"{"foo":"bar"}"#;
    if via_api {
        let actor = state.rooms.get(&room).unwrap();
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor
            .send(RoomCmd::Api(RoomApiCmd::Save {
                room: actor.clone(),
                name: "myvar".into(),
                value: value.into(),
                reply,
            }))
            .await
            .unwrap();
        assert_eq!(tokio::time::timeout(WAIT, answer).await.unwrap().unwrap(), Ok(()));
    } else {
        bob.send(pb::client_to_server_message::Message::VariableMessage(pb::VariableMessage {
            name: "myvar".into(),
            value: value.into(),
        }))
        .await
        .unwrap();

        // A read during the player-triggered reload must use the replacement map.
        tokio::time::timeout(WAIT, started.notified()).await.unwrap();
        let actor = state.rooms.get(&room).unwrap();
        let (reply, answer) = tokio::sync::oneshot::channel();
        actor.send(RoomCmd::Api(RoomApiCmd::Read { name: "version".into(), reply })).await.unwrap();
        let (reply, described) = tokio::sync::oneshot::channel();
        actor.send(RoomCmd::Describe { reply }).await.unwrap();
        tokio::time::timeout(WAIT, described).await.unwrap().unwrap();
        // The join snapshot is a variable read too. Give the third client time to
        // connect while the HTTP map response is deliberately held back.
        let late = bot(&server, &room, "Late", 350, 350);
        tokio::pin!(late);
        let early = tokio::time::timeout(std::time::Duration::from_millis(300), &mut late).await;
        release.notify_one();
        let (third, _) = match early {
            Ok(joined) => joined,
            Err(_) => tokio::time::timeout(WAIT, late).await.unwrap(),
        };
        let joined = |name: &str| third.joined.variable.iter().find(|v| v.name == name).map(|v| v.value.as_str());
        assert_eq!(joined("version"), Some("2"));
        assert_eq!(joined("myvar"), Some(value));
        assert_eq!(joined("old"), None);
        assert_eq!(tokio::time::timeout(WAIT, answer).await.unwrap().unwrap().unwrap().as_deref(), Some("2"));
    }
    assert!(matches!(updates.try_recv(), Ok(wa_server::room_actor::ListenerItem::Update(value)) if value == "2"));
    for inbox in [&mut ia, &mut ib] {
        for (name, expected) in [("version", "2"), ("old", "")] {
            let current = inbox
                .expect(WAIT, |m| match m {
                    Incoming::Sub(Sub::VariableMessage(v)) if v.name == name => Some(v.value.clone()),
                    _ => None,
                })
                .await
                .unwrap();
            assert_eq!(current, expected);
        }
        let received = inbox
            .expect(WAIT, |message| match message {
                Incoming::Sub(Sub::VariableMessage(v)) if v.name == "myvar" && v.value == value => {
                    Some(v.value.clone())
                }
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(received, value);
    }
    assert_eq!(requests.load(Ordering::SeqCst), 2);
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn a_room_recovers_a_failed_initial_redis_read_without_losing_live_writes() {
    use pb::client_to_server_message::Message as M;
    use redis::AsyncCommands;
    use serde_json::json;

    let port = std::env::var("WA_TEST_REDIS_PORT").unwrap().parse::<u16>().unwrap();
    let mut redis = redis::Client::open(format!("redis://127.0.0.1:{port}"))
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let dir = std::env::temp_dir().join(&id);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join(format!("maps/{id}.wam")),
        r#"{"version":"2.1.0","mapUrl":"./state.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let map = json!({"layers":[{"type":"objectgroup","objects":[
        {"name":"locked","class":"variable","properties":[{"name":"persist","value":true},{"name":"default","value":false}]},
        {"name":"door","class":"variable","properties":[{"name":"persist","value":true},{"name":"default","value":false}]},
        {"name":"secret","class":"variable","properties":[{"name":"persist","value":true},{"name":"readableBy","value":"vip"}]},
        {"name":"newer","class":"variable","properties":[{"name":"persist","value":true}]},
        {"name":"clear","class":"variable","properties":[{"name":"persist","value":true}]},
        {"name":"empty","class":"variable","properties":[{"name":"persist","value":true}]}
    ]}]});
    std::fs::write(dir.join("maps/state.tmj"), map.to_string()).unwrap();

    // Fail HGETALL and writes for this room alone. RENAME restores the original hash atomically.
    let room = format!("http://play.test/~/maps/{id}.wam");
    let original = format!("{room}:original");
    let saved = [("locked", "true"), ("door", "true"), ("secret", "7"), ("newer", "1"), ("clear", "1"), ("empty", "1")];
    for (name, value) in saved {
        let _: () = redis.hset(&original, name, value).await.unwrap();
    }
    let _: () = redis.set(&room, "unavailable").await.unwrap();
    let port = port.to_string();
    let settings = [
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("REDIS_HOST", "127.0.0.1"),
        ("REDIS_PORT", port.as_str()),
    ];
    let (server, _) = start_with(&settings).await;
    let (mut alice, mut ordinary) = bot(&server, &room, "Alice", 100, 100).await;
    assert_eq!(alice.joined.variable.len(), 2);
    assert_eq!(alice.joined.variable[0].value, "false");
    let token = wa_server::jwt::create(
        "test",
        wa_server::jwt::Claims { identifier: "vip@test".into(), tags: Some(vec!["vip".into()]), ..Default::default() },
    );
    let (_vip, mut privileged) =
        bot_with_ids(&server, &room, "Vip", 200, 200, token, "vip-tab", "vip-connection").await;
    let variable = |name: &'static str, value: &'static str| {
        move |m: &Incoming| match m {
            Incoming::Sub(Sub::VariableMessage(v)) if v.name == name && v.value == value => Some(()),
            _ => None,
        }
    };
    for (name, value) in [("locked", "false"), ("newer", "2"), ("clear", ""), ("empty", r#""""#)] {
        alice.send(M::VariableMessage(pb::VariableMessage { name: name.into(), value: value.into() })).await.unwrap();
        ordinary.expect(WAIT, variable(name, value)).await.unwrap();
    }
    let _: () = redis.rename(&original, &room).await.unwrap();
    privileged.expect(WAIT, variable("secret", "7")).await.unwrap();
    ordinary.expect(WAIT, variable("door", "true")).await.unwrap();
    // A subsequent write fences both recovered messages regardless of hash iteration order.
    alice.send(M::VariableMessage(pb::VariableMessage { name: "door".into(), value: "false".into() })).await.unwrap();
    ordinary.expect(WAIT, variable("door", "false")).await.unwrap();
    assert!(
        ordinary
            .seen()
            .iter()
            .all(|m| !matches!(m, Incoming::Sub(Sub::VariableMessage(v)) if v.name == "secret" || v.value == "1"))
    );
    let (bob, _) = bot(&server, &room, "Bob", 300, 300).await;
    let current: Vec<_> = bob.joined.variable.iter().map(|v| (v.name.as_str(), v.value.as_str())).collect();
    assert_eq!(current, [("clear", ""), ("door", "false"), ("empty", r#""""#), ("locked", "false"), ("newer", "2")]);
    tokio::time::timeout(WAIT, async {
        loop {
            let fields: std::collections::HashMap<String, String> = redis.hgetall(&room).await.unwrap();
            if !fields.contains_key("clear")
                && fields.get("empty").map(String::as_str) == Some(r#""""#)
                && fields["newer"] == "2"
                && fields["locked"] == "false"
                && fields["door"] == "false"
                && fields["secret"] == "7"
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("expected HDEL for undefined and HSET for a JSON empty string");
    let (fresh, _) = start_with(&settings).await;
    let (returning, _) = bot(&fresh, &room, "Returning", 300, 300).await;
    let restored: Vec<_> = returning.joined.variable.iter().map(|v| (v.name.as_str(), v.value.as_str())).collect();
    assert_eq!(restored, [("door", "false"), ("empty", r#""""#), ("locked", "false"), ("newer", "2")]);
    redis.del::<_, ()>(&room).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn the_last_player_can_leave_while_persistent_writes_wait_for_a_map_reload() {
    persistent_writes_during_reload(false).await;
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn cancelled_room_api_calls_still_persist_queued_writes_in_order_after_a_map_reload() {
    persistent_writes_during_reload(true).await;
}

async fn persistent_writes_during_reload(via_api: bool) {
    use redis::AsyncCommands;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;

    let port = std::env::var("WA_TEST_REDIS_PORT").unwrap();
    let mut redis = redis::Client::open(format!("redis://127.0.0.1:{port}"))
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let room = format!("http://play.test/_/{}/{}/map.json", uuid::Uuid::new_v4(), listener.local_addr().unwrap());
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let gate = (started.clone(), release.clone());
    let requests = Arc::new(AtomicUsize::new(0));
    let app = axum::Router::new().route("/map.json", axum::routing::get(move || {
        let request = requests.fetch_add(1, Ordering::SeqCst);
        let (started, release) = gate.clone();
        async move {
            if request == 1 {
                started.notify_one();
                release.notified().await;
            }
            let name = if request == 0 { "old" } else { "score" };
            axum::Json(serde_json::json!({"layers":[{"type":"objectgroup","objects":[
                {"class":"variable","name":name,"properties":[{"name":"persist","value":true},{"name":"default","value":0}]}
            ]}]}))
        }
    }));
    tokio::spawn(async move { axum::serve(listener, app).await });
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("CLIENT_DISCONNECTION_RETENTION_MS", "0"),
        ("STORE_VARIABLES_FOR_LOCAL_MAPS", "true"),
        ("REDIS_HOST", "127.0.0.1"),
        ("REDIS_PORT", &port),
    ])
    .await;
    let (mut alice, mut inbox) = bot(&server, &room, "Alice", 100, 100).await;
    assert_eq!(alice.joined.variable[0].name, "old");
    // A refused write reloads the declarations after the ten-second cache interval.
    tokio::time::sleep(Duration::from_millis(10_100)).await;
    for value in ["1", "2"] {
        if via_api {
            use wa_server::room_actor::{RoomApiCmd, RoomCmd};
            let actor = state.rooms.get(&room).unwrap();
            let (reply, answer) = tokio::sync::oneshot::channel();
            actor
                .send(RoomCmd::Api(RoomApiCmd::Save {
                    room: actor.clone(),
                    name: "score".into(),
                    value: value.into(),
                    reply,
                }))
                .await
                .unwrap();
            drop(answer);
            continue;
        }
        alice
            .send(pb::client_to_server_message::Message::VariableMessage(pb::VariableMessage {
                name: "score".into(),
                value: value.into(),
            }))
            .await
            .unwrap();
    }
    tokio::time::timeout(WAIT, started.notified()).await.unwrap();
    // The actor acknowledges this query after consuming both writes.
    let fence = alice
        .query(pb::query_message::Query::SendEventQuery(pb::SendEventQuery {
            name: "fence".into(),
            ..Default::default()
        }))
        .await
        .unwrap();
    assert!(matches!(
        inbox.expect(WAIT, answer_to(fence)).await.unwrap(),
        pb::answer_message::Answer::SendEventAnswer(_)
    ));
    alice.close().await;
    tokio::time::timeout(WAIT, async {
        while !state.sessions.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("session cleanup did not release the room");
    // No test handle or subscription may keep the actor alive through this check.
    assert!(state.rooms.get(&room).is_some(), "the pending writes lost their room");
    release.notify_one();
    tokio::time::timeout(WAIT, async {
        while state.rooms.count() != 0
            || redis.hget::<_, _, Option<String>>(&room, "score").await.unwrap().as_deref() != Some("2")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the room must persist its last write and stop");
    let (bob, _) = bot(&server, &room, "Bob", 100, 100).await;
    let score = bob.joined.variable.iter().find(|v| v.name == "score").unwrap();
    assert_eq!(score.value, "2");
    let _: usize = redis.del(&room).await.unwrap();
}

#[tokio::test]
async fn stale_invitation_responses_leave_the_other_tab_open() {
    use pb::client_to_server_message::Message as M;
    use wa_server::jwt::{Claims, create};
    let (server, _) = start_with(&[("SECRET_KEY", "test")]).await;
    let room = "http://play.test/_/global/maps.test/invitations.json";
    let token = |id: &str| create("test", Claims { identifier: id.into(), ..Default::default() });
    let (mut sender, _sender_inbox) = bot_with_ids(&server, room, "Alice", 50, 50, token("alice"), "a", "1").await;
    let (mut carol, mut replies) = bot_with_ids(&server, room, "Carol", 150, 50, token("carol"), "d", "4").await;
    let (mut bob, _inbox) = bot_with_ids(&server, room, "Bob", 100, 50, token("bob"), "b", "2").await;
    let (_other, mut sibling) = bot_with_ids(&server, room, "Bob", 100, 50, token("bob"), "c", "3").await;
    let request = || {
        M::MeetingInvitationRequestMessage(pb::MeetingInvitationRequestMessage {
            receiver_user_uuid: "bob".into(),
            receiver_user_id: None,
        })
    };
    sender.send(request()).await.unwrap();
    sibling
        .expect(WAIT, |m| matches!(m, Incoming::Top(Top::MeetingInvitationRequestReceivedMessage(_))).then_some(()))
        .await
        .unwrap();
    sibling.clear();
    let response = |sender: &str| {
        M::MeetingInvitationResponseMessage(pb::MeetingInvitationResponseMessage {
            request_sender_user_uuid: sender.into(),
            accept: true,
            invitation_id: None,
        })
    };
    carol.send(request()).await.unwrap();
    sibling
        .expect(WAIT, |m| {
            matches!(m, Incoming::Top(Top::MeetingInvitationRequestReceivedMessage(r)) if r.sender_user_uuid == "carol")
                .then_some(())
        })
        .await
        .unwrap();
    sibling.clear();
    bob.send(response("departed")).await.unwrap();
    bob.send(response("alice")).await.unwrap();
    // An unrelated room command marks both responses without replacing Carol's invitation.
    bob.send(item_event(7, "true", "{}")).await.unwrap();
    sibling
        .expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::ItemEventMessage(i)) if i.item_id==7).then_some(()))
        .await
        .unwrap();
    assert!(!sibling.seen().iter().any(|m| matches!(m, Incoming::Top(Top::MeetingInvitationRequestClosedMessage(_)))));
    sibling.clear();
    bob.send(response("carol")).await.unwrap();
    sibling
        .expect(WAIT, |m| matches!(m, Incoming::Top(Top::MeetingInvitationRequestClosedMessage(_))).then_some(()))
        .await
        .unwrap();
    replies
        .expect(WAIT, |m| {
            matches!(m, Incoming::Top(Top::MeetingInvitationResponseReceivedMessage(r))
            if r.accepted && r.responder_name == "Bob")
            .then_some(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn repeated_invitations_share_one_id_across_tabs_and_accept_only_one_reply() {
    use pb::client_to_server_message::Message as M;
    use wa_server::jwt::{Claims, create};
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/invitations.json";
    let token = |id: &str| create("test", Claims { identifier: id.into(), ..Default::default() });
    let (mut alice, mut replies) = bot_with_ids(&server, room, "Alice", 50, 50, token("alice"), "a", "1").await;
    let (mut bob, mut first) = bot_with_ids(&server, room, "Bob", 100, 50, token("bob"), "b", "2").await;
    let (mut other, mut sibling) = bot_with_ids(&server, room, "Bob", 100, 50, token("bob"), "c", "3").await;
    let received = |m: &Incoming| match m {
        Incoming::Top(Top::MeetingInvitationRequestReceivedMessage(r)) => r.invitation_id.clone(),
        _ => None,
    };
    let mut ids = Vec::new();
    for _ in 0..2 {
        alice
            .send(M::MeetingInvitationRequestMessage(pb::MeetingInvitationRequestMessage {
                receiver_user_uuid: "bob".into(),
                receiver_user_id: None,
            }))
            .await
            .unwrap();
        let id = first.expect(WAIT, received).await.unwrap();
        assert!(!id.is_empty());
        assert_eq!(sibling.expect(WAIT, received).await.unwrap(), id);
        ids.push(id);
        first.clear();
        sibling.clear();
    }
    assert_ne!(ids[0], ids[1]);
    let reply = |index: usize, accept| {
        M::MeetingInvitationResponseMessage(pb::MeetingInvitationResponseMessage {
            request_sender_user_uuid: "alice".into(),
            invitation_id: Some(ids[index].clone()),
            accept,
        })
    };
    bob.send(reply(0, true)).await.unwrap();
    bob.send(reply(1, false)).await.unwrap();
    let closed = sibling
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::MeetingInvitationRequestClosedMessage(r)) => Some(r.invitation_id.clone()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(closed.as_ref(), Some(&ids[1]));
    other.send(reply(1, true)).await.unwrap();
    other.send(item_event(8, "true", "{}")).await.unwrap();
    replies
        .expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::ItemEventMessage(i)) if i.item_id==8).then_some(()))
        .await
        .unwrap();
    let answers: Vec<_> = replies
        .seen()
        .iter()
        .filter_map(|m| match m {
            Incoming::Top(Top::MeetingInvitationResponseReceivedMessage(r)) => Some(r.accepted),
            _ => None,
        })
        .collect();
    assert_eq!(answers, [false]);
}

#[tokio::test]
async fn accepting_an_invitation_moves_only_the_winning_tab_to_the_actual_sender() {
    use pb::client_to_server_message::Message as M;
    use wa_server::jwt::{Claims, create};
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/invitations.json";
    let token = |id: &str| create("test", Claims { identifier: id.into(), ..Default::default() });
    let (_old, _old_inbox) = bot_with_ids(&server, room, "Alice", 50, 50, token("alice"), "a", "1").await;
    let (mut alice, _) = bot_with_ids(&server, room, "Alice", 450, 50, token("alice"), "d", "4").await;
    let (mut bob, mut first) = bot_with_ids(&server, room, "Bob", 100, 50, token("bob"), "b", "2").await;
    let (mut other, mut sibling) = bot_with_ids(&server, room, "Bob", 100, 50, token("bob"), "c", "3").await;
    let request = || {
        M::MeetingInvitationRequestMessage(pb::MeetingInvitationRequestMessage {
            receiver_user_uuid: "bob".into(),
            receiver_user_id: None,
        })
    };
    let received = |m: &Incoming| match m {
        Incoming::Top(Top::MeetingInvitationRequestReceivedMessage(r)) => r.invitation_id.clone(),
        _ => None,
    };
    let accept = |invitation_id| {
        M::MeetingInvitationResponseMessage(pb::MeetingInvitationResponseMessage {
            request_sender_user_uuid: "alice".into(),
            invitation_id,
            accept: true,
        })
    };
    let moved = |m: &Incoming| match m {
        Incoming::Top(Top::MoveToPositionMessage(r)) => Some(r.position.as_ref()?.x),
        _ => None,
    };
    let barrier = || item_event(9, "true", "{}");
    let seen = |m: &Incoming| matches!(m,Incoming::Sub(Sub::ItemEventMessage(i)) if i.item_id==9).then_some(());
    alice.send(request()).await.unwrap();
    let id = first.expect(WAIT, received).await.unwrap();
    alice.move_to(550, 50, false, SCREEN).await.unwrap();
    first
        .expect(WAIT, |m| match m {
            Incoming::Sub(Sub::UserMovedMessage(u)) if u.user_id == alice.user_id && u.position.as_ref()?.x == 550 => {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();
    bob.send(accept(Some("stale".into()))).await.unwrap();
    bob.send(accept(Some(id.clone()))).await.unwrap();
    sibling
        .expect(WAIT, |m| matches!(m, Incoming::Top(Top::MeetingInvitationRequestClosedMessage(_))).then_some(()))
        .await
        .unwrap();
    other.send(accept(Some(id))).await.unwrap();
    other.send(barrier()).await.unwrap();
    for inbox in [&mut first, &mut sibling] {
        inbox.expect(WAIT, seen).await.unwrap();
    }
    assert_eq!(first.seen().iter().filter_map(moved).collect::<Vec<_>>(), [550]);
    assert!(!sibling.seen().iter().any(|m| moved(m).is_some()));
    first.clear();
    sibling.clear();
    alice.send(request()).await.unwrap();
    let next = first.expect(WAIT, received).await.unwrap();
    assert_eq!(sibling.expect(WAIT, received).await.unwrap(), next);
    let departed = alice.user_id;
    let closed = |m: &Incoming| match m {
        Incoming::Top(Top::MeetingInvitationRequestClosedMessage(r)) => r.invitation_id.clone(),
        _ => None,
    };
    alice.move_to(20000, 20000, false, SCREEN).await.unwrap();
    first
        .expect(WAIT, |m| matches!(m,Incoming::Sub(Sub::UserLeftMessage(u)) if u.user_id==departed).then_some(()))
        .await
        .unwrap();
    assert!(!first.seen().iter().any(|m| closed(m).is_some()));
    // Leaving the viewport is not a disconnect. Leaving the room closes the exact invitation on both tabs.
    alice.close().await;
    for inbox in [&mut first, &mut sibling] {
        assert_eq!(inbox.expect(WAIT, closed).await.expect("sender departure must close the invitation"), next);
    }
    bob.send(accept(Some(next))).await.unwrap();
    bob.send(barrier()).await.unwrap();
    first.expect(WAIT, seen).await.unwrap();
    assert!(!first.seen().iter().any(|m| moved(m).is_some()));
}

#[tokio::test]
async fn position_queries_ignore_unknown_actions_and_keep_the_requested_identity() {
    use pb::client_to_server_message::Message as M;
    use wa_server::jwt::{Claims, create};
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/positions.json";
    let (mut bob, mut inbox) = bot(&server, room, "Bob", 100, 100).await;
    let token = create("test", Claims { identifier: "alice".into(), ..Default::default() });
    let (alice, _) = bot_with_ids(&server, room, "Alice", 400, 100, token, "a", "1").await;
    for ask_type in [2, pb::ask_position_message::AskType::Locate as i32] {
        bob.send(M::AskPositionMessage(pb::AskPositionMessage {
            user_identifier: "alice".into(),
            user_id: Some(bob.user_id),
            ask_type,
            play_uri: room.into(),
        }))
        .await
        .unwrap();
    }
    let located = inbox
        .expect(WAIT, |m| match m {
            Incoming::Top(Top::LocatePositionMessage(r)) => Some((r.user_id, r.position.as_ref()?.x)),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(located, (alice.user_id, 400));
    assert!(!inbox.seen().iter().any(|m| matches!(m, Incoming::Top(Top::MoveToPositionMessage(_)))));
}

#[tokio::test]
async fn invitation_quota_is_shared_by_tabs_and_resets_on_acceptance() {
    use pb::client_to_server_message::Message as M;
    use wa_server::jwt::{Claims, create};
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/invitations.json";
    let token = |id: &str| create("test", Claims { identifier: id.into(), ..Default::default() });
    let (mut first, _inbox) = bot_with_ids(&server, room, "Alice", 50, 50, token("alice"), "a", "1").await;
    let (mut second, mut replies) = bot_with_ids(&server, room, "Alice", 50, 50, token("alice"), "b", "2").await;
    let request = || {
        M::MeetingInvitationRequestMessage(pb::MeetingInvitationRequestMessage {
            receiver_user_uuid: "bob".into(),
            receiver_user_id: None,
        })
    };
    // A stale contact list can outlive a room departure. Wait for the room to process
    // the requests before Bob joins, using the next item event as a barrier.
    for _ in 0..4 {
        second.send(request()).await.unwrap();
    }
    second.send(item_event(1, "true", "{}")).await.unwrap();
    replies.expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::ItemEventMessage(_))).then_some(())).await.unwrap();
    assert!(!replies.seen().iter().any(|m| matches!(m, Incoming::Top(Top::MeetingInvitationRequestTooHighMessage(_)))));
    let (mut bob, mut invites) = bot_with_ids(&server, room, "Bob", 100, 50, token("bob"), "c", "3").await;
    let received =
        |m: &Incoming| matches!(m, Incoming::Top(Top::MeetingInvitationRequestReceivedMessage(_))).then_some(());
    for _ in 0..3 {
        first.send(request()).await.unwrap();
        invites.expect(WAIT, received).await.unwrap();
        invites.clear();
    }
    second.send(request()).await.unwrap();
    replies
        .expect(WAIT, |m| matches!(m, Incoming::Top(Top::MeetingInvitationRequestTooHighMessage(_))).then_some(()))
        .await
        .unwrap();
    bob.send(M::MeetingInvitationResponseMessage(pb::MeetingInvitationResponseMessage {
        request_sender_user_uuid: "alice".into(),
        accept: true,
        invitation_id: None,
    }))
    .await
    .unwrap();
    replies
        .expect(WAIT, |m| matches!(m, Incoming::Top(Top::MeetingInvitationResponseReceivedMessage(_))).then_some(()))
        .await
        .unwrap();
    second.send(request()).await.unwrap();
    invites.expect(WAIT, received).await.unwrap();
}

#[tokio::test]
async fn a_stored_room_admits_nobody_until_its_wam_can_be_read() {
    let dir = std::env::temp_dir().join(format!("wa-unreadable-wam-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let tmj = serde_json::json!({"layers":[{"type":"objectgroup","objects":[{
        "name":"locked", "class":"variable",
        "properties":[{"name":"default","value":1},{"name":"writableBy","value":"admin"}]
    }]}]});
    std::fs::write(dir.join("maps/v.tmj"), tmj.to_string()).unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./v.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    let room = "http://play.test/~/maps/v.wam";
    // Another handle, such as an admin socket, can keep the refused room registered.
    for held in [false, true] {
        std::fs::write(dir.join("maps/v.wam"), "{").unwrap();
        let (server, _, state) =
            start_state(&[("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]).await;
        let _holder = held.then(|| wa_server::room_actor::get_or_spawn(&state, room));
        let connect = || {
            wa_bot::Bot::connect(wa_bot::Options {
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
            })
        };
        let refused = tokio::time::timeout(WAIT, connect()).await.unwrap();
        assert!(refused.is_err(), "a player entered a room whose WAM could not be read (held: {held})");
        std::fs::write(dir.join("maps/v.wam"), wam).unwrap();
        let (alice, _stream) = tokio::time::timeout(WAIT, async {
            loop {
                if let Ok(joined) = connect().await {
                    break joined;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the repaired room must open");
        let [locked] = alice.joined.variable.as_slice() else { panic!("expected the declared variable") };
        assert_eq!((locked.name.as_str(), locked.value.as_str()), ("locked", "1"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
