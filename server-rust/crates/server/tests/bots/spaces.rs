use crate::harness::*;
use std::time::Duration;
use wa_bot::{Bot, Inbox, Incoming, Options, Sub, Top};
use wa_proto::messages as pb;
use wa_server::config::{Config, Env};
use wa_server::{AppState, router};

#[tokio::test]
async fn closing_a_space_notifies_watchers_and_publishers_and_allows_a_fresh_join() {
    let (server, _, state) = start_state(&[("SECRET_KEY", "test"), ("ADMIN_API_TOKEN", "t")]).await;
    let room = "http://play.test/meeting";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room, "Bob", 400, 100).await;
    let key = "http://play.test.stage";
    let snapshot = |event: &Incoming| match event {
        Incoming::Sub(Sub::InitSpaceUsersMessage(m)) if m.space_name == "stage" => Some(m.users.len()),
        _ => None,
    };
    for round in 0..2 {
        for (client, inbox) in [(&mut alice, &mut ia), (&mut bob, &mut ib)] {
            let join = client.join_space("stage", &[]).await.unwrap();
            let answer = inbox.expect(WAIT, answer_to(join)).await.unwrap();
            let pb::answer_message::Answer::JoinSpaceAnswer(member) = answer else { panic!("join rejected") };
            assert_eq!(member.space_user_id, client.space_user_id());
        }
        alice.watch_space("stage").await.unwrap();
        assert_eq!(ia.expect(WAIT, snapshot).await.unwrap(), 2);
        if round == 0 {
            let previous = state.spaces.get(key).unwrap();
            let response = reqwest::Client::new()
                .post(format!("{server}/debug/close-space-connection"))
                .query(&[("token", "t"), ("spaceName", key)])
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            assert!(previous.is_closed());
            for inbox in [&mut ia, &mut ib] {
                let destroyed = inbox
                    .expect(WAIT, |event| match event {
                        Incoming::Sub(Sub::SpaceDestroyedMessage(m)) => Some(m.space_name.clone()),
                        _ => None,
                    })
                    .await
                    .unwrap();
                assert_eq!(destroyed, "stage");
                inbox.clear();
            }
        }
    }
    bob.close().await;
    alice.close().await;
}

async fn join_then_close_space(server: &str, state: &AppState) -> (Bot, Inbox) {
    use pb::answer_message::Answer;
    use wa_server::space_actor::SpaceCmd;

    let (mut client, mut inbox) = bot(server, "http://play.test/closed", "Alice", 100, 100).await;
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let _handle = state.spaces.get_or_spawn("http://play.test.hall", || tx);
    let join = client.join_space("hall", &[]).await.unwrap();
    let Some(SpaceCmd::Join { session, user, query_id, .. }) = tokio::time::timeout(WAIT, rx.recv()).await.unwrap()
    else {
        panic!("expected join");
    };
    session.push(wa_server::wire::answer(
        query_id,
        Answer::JoinSpaceAnswer(pb::JoinSpaceAnswer { space_user_id: user.space_user_id }),
    ));
    assert!(matches!(inbox.expect(WAIT, answer_to(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    drop(rx);
    (client, inbox)
}

#[tokio::test]
async fn closed_space_rejects_state_queries_and_allows_rejoin() {
    use pb::answer_message::Answer;
    let (server, _, state) = start_state(&[("SECRET_KEY", "test")]).await;
    let (mut client, mut inbox) = join_then_close_space(&server, &state).await;
    let hand = || state_query("hall", pb::space_state_query::Query::RaiseHand(pb::RaiseHandQuery { raised: true }));
    for expected in ["Space closed", "You are not part of this space"] {
        let query = client.query(hand()).await.unwrap();
        assert!(
            matches!(inbox.expect(WAIT, answer_to(query)).await.unwrap(), Answer::Error(e) if e.message == expected)
        );
    }

    let join = client.join_space("hall", &[]).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    let retry = client.query(hand()).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(retry)).await.unwrap(), Answer::SpaceStateAnswer(_)));
}

#[tokio::test]
async fn closed_space_acknowledges_leave_and_repeated_leave() {
    use pb::answer_message::Answer;
    let (server, _, state) = start_state(&[("SECRET_KEY", "test")]).await;
    let (mut client, mut inbox) = join_then_close_space(&server, &state).await;
    for _ in 0..2 {
        let leave = client
            .query(pb::query_message::Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "hall".into() }))
            .await
            .unwrap();
        assert!(matches!(inbox.expect(WAIT, answer_to(leave)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
    }
}

#[tokio::test]
async fn disconnect_queues_all_space_leaves_before_any_busy_space_recovers() {
    use pb::client_to_server_message::Message as M;
    use wa_server::space_actor::SpaceCmd;

    let (server, _, state) = start_state(&[("SECRET_KEY", "test")]).await;
    let room = "http://play.test/disconnect";
    let (mut alice, _inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut observer) = bot(&server, room, "Bob", 200, 100).await;
    let user = alice.user_id;
    let space_id = alice.space_user_id();
    let mut mailboxes = Vec::new();
    for name in ["stage", "lobby"] {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let handle = state.spaces.get_or_spawn(&format!("http://play.test.{name}"), || tx);
        let query = alice.join_space(name, &[]).await.unwrap();
        mailboxes.push((handle, rx, query));
    }

    // Confirm both joins have been queued before closing the transport.
    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            outline_color: Some(123),
            ..Default::default()
        }))
        .await
        .unwrap();
    observer
        .expect(WAIT, |m| {
            matches!(m, Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(u)) if u.user_id == user).then_some(())
        })
        .await
        .unwrap();
    alice.close().await;
    observer
        .expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::UserLeftMessage(u)) if u.user_id == user).then_some(()))
        .await
        .unwrap();

    // Don't yield between reads. Each freed slot must already have a waiting sender.
    for (handle, rx, query) in &mut mailboxes {
        assert!(matches!(rx.try_recv(), Ok(SpaceCmd::Join { query_id, .. }) if query_id == *query));
        assert_eq!(handle.capacity(), 0, "leave was not queued");
    }
    for (_, mut rx, _) in mailboxes {
        let leave = tokio::time::timeout(WAIT, rx.recv()).await.unwrap();
        assert!(matches!(leave, Some(SpaceCmd::Leave { id, query_id: None, .. }) if id == space_id));
    }
}

#[tokio::test]
async fn busy_spaces_do_not_delay_room_details_or_receive_empty_updates() {
    use wa_proto::messages::client_to_server_message::Message as M;
    use wa_server::space_actor::SpaceCmd;

    let (server, _, state) = start_state(&[("SECRET_KEY", "test")]).await;
    let room = "http://play.test/details";
    let (mut alice, _alice_inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut observer) = bot(&server, room, "Bob", 200, 100).await;
    let mut mailboxes = Vec::new();
    for name in ["stage", "lobby"] {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let handle = state.spaces.get_or_spawn(&format!("http://play.test.{name}"), || tx);
        let query = alice.join_space(name, &["showVoiceIndicator"]).await.unwrap();
        mailboxes.push((handle, rx, query));
    }

    // Each pending join occupies its space's only slot.
    for details in [
        pb::SetPlayerDetailsMessage { outline_color: Some(123), ..Default::default() },
        pb::SetPlayerDetailsMessage { show_voice_indicator: Some(true), ..Default::default() },
    ] {
        alice.send(M::SetPlayerDetailsMessage(details.clone())).await.unwrap();
        observer
            .expect(WAIT, |message| match message {
                Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(update)) if update.user_id == alice.user_id => {
                    (update.details.as_ref() == Some(&details)).then_some(())
                }
                _ => None,
            })
            .await
            .unwrap();
    }

    // Free just one queue at a time. The first space need not wait for the other.
    for (_handle, mut rx, query) in mailboxes {
        assert!(matches!(rx.try_recv(), Ok(SpaceCmd::Join { query_id, .. }) if query_id == query));
        let Some(SpaceCmd::Details { id, update }) = tokio::time::timeout(WAIT, rx.recv()).await.unwrap() else {
            panic!("missing voice indicator");
        };
        assert_eq!(id, alice.space_user_id());
        assert_eq!(update.show_voice_indicator, Some(true));
    }
}

#[tokio::test]
async fn feedback_viewer_receives_one_self_add_and_one_self_removal_on_stage_changes() {
    use pb::client_to_server_message::Message as M;

    let server = start().await;
    let (mut viewer, mut inbox) = bot(&server, "http://play.test/stage", "Viewer", 100, 100).await;
    let name = "stage";
    let id = viewer.space_user_id();
    let join = viewer
        .query(pb::query_message::Query::JoinSpaceQuery(pb::JoinSpaceQuery {
            space_name: name.into(),
            filter_type: pb::FilterType::LiveStreamingUsersWithFeedback as i32,
            properties_to_sync: vec!["megaphoneState".into(), "attendeesState".into()],
        }))
        .await
        .unwrap();
    inbox.expect(WAIT, answer_to(join)).await.unwrap();
    let role = |speaker| {
        M::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
            space_name: name.into(),
            user: Some(pb::SpaceUser { attendees_state: true, megaphone_state: speaker, ..Default::default() }),
            update_mask: Some(prost_types::FieldMask { paths: vec!["attendeesState".into(), "megaphoneState".into()] }),
        })
    };
    viewer.send(role(false)).await.unwrap();
    viewer.watch_space(name).await.unwrap();
    let initial = inbox
        .expect(WAIT, |m| match m {
            Incoming::Sub(Sub::InitSpaceUsersMessage(m)) => Some(m.users.len()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(initial, 0);

    for (speaker, expected) in [(true, "add"), (false, "remove")] {
        inbox.clear();
        viewer.send(role(speaker)).await.unwrap();
        // Bound the role notifications with the next write on the same connection.
        viewer
            .send(M::UpdateSpaceMetadataMessage(pb::UpdateSpaceMetadataMessage {
                space_name: name.into(),
                metadata: serde_json::json!({"speaker":speaker}).to_string(),
            }))
            .await
            .unwrap();
        inbox
            .expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::UpdateSpaceMetadataMessage(_))).then_some(()))
            .await
            .unwrap();
        let changes: Vec<_> = inbox
            .seen()
            .iter()
            .filter_map(|m| match m {
                Incoming::Sub(Sub::AddSpaceUserMessage(m)) => Some(("add", &m.user.as_ref().unwrap().space_user_id)),
                Incoming::Sub(Sub::RemoveSpaceUserMessage(m)) => Some(("remove", &m.space_user_id)),
                Incoming::Sub(Sub::UpdateSpaceUserMessage(_)) => panic!("viewer was absent from one roster"),
                _ => None,
            })
            .collect();
        assert_eq!(changes, [(expected, &id)]);
    }
    viewer.close().await;
}

#[tokio::test]
async fn space_metadata_reaches_members_and_each_new_watch_gets_one_current_snapshot() {
    use pb::client_to_server_message::Message as M;
    use serde_json::{Value, json};

    let server = start().await;
    let room = "http://play.test/metadata";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room, "Bob", 400, 100).await;
    let name = "hall";
    let update = |delta: Value| {
        M::UpdateSpaceMetadataMessage(pb::UpdateSpaceMetadataMessage {
            space_name: name.into(),
            metadata: delta.to_string(),
        })
    };
    let metadata = |message: &Incoming| match message {
        Incoming::Sub(Sub::UpdateSpaceMetadataMessage(m)) if m.space_name == name => {
            Some(serde_json::from_str::<Value>(&m.metadata).unwrap())
        }
        _ => None,
    };
    let snapshot = |message: &Incoming| match message {
        Incoming::Sub(Sub::InitSpaceUsersMessage(m)) if m.space_name == name => {
            Some(serde_json::from_str::<Value>(&m.metadata).unwrap())
        }
        _ => None,
    };
    let join = alice.join_space(name, &[]).await.unwrap();
    ia.expect(WAIT, answer_to(join)).await.unwrap();
    let initial = json!({"topic":"maps","open":false});
    alice.send(update(initial.clone())).await.unwrap();
    assert_eq!(ia.expect(WAIT, metadata).await.unwrap(), initial);

    let join = bob.join_space(name, &[]).await.unwrap();
    ib.expect(WAIT, answer_to(join)).await.unwrap();
    alice.send(update(json!({"open":true}))).await.unwrap();
    assert_eq!(ib.expect(WAIT, metadata).await.unwrap(), json!({"open":true}));
    assert!(ib.seen().iter().all(|event| snapshot(event).is_none()));

    for round in 1..=2 {
        ib.clear();
        bob.watch_space(name).await.unwrap();
        bob.watch_space(name).await.unwrap();
        // The following write bounds delivery of both watch requests on the same socket.
        bob.send(update(json!({"round":round}))).await.unwrap();
        assert_eq!(ib.expect(WAIT, metadata).await.unwrap(), json!({"round":round}));
        let snapshots: Vec<_> = ib.seen().iter().filter_map(snapshot).collect();
        let mut expected = json!({"topic":"maps","open":true});
        if round == 2 {
            expected["round"] = json!(1);
        }
        assert_eq!(snapshots, [expected]);
        bob.send(M::RemoveSpaceFilterMessage(pb::RemoveSpaceFilterMessage {
            space_filter_message: Some(pb::SpaceFilterMessage { space_name: name.into() }),
        }))
        .await
        .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn later_spaces_receive_the_latest_display_chat_id() {
    use pb::client_to_server_message::Message as M;

    let server = start().await;
    let (mut alice, mut inbox) = bot(&server, "http://play.test/chat-on-join", "Alice", 100, 100).await;
    for (name, expected) in [("display", "@display:d"), ("empty", ""), ("account", "@account:d")] {
        let message = if name == "account" {
            M::UpdateChatIdMessage(pb::UpdateChatIdMessage { email: "alice@test".into(), chat_id: expected.into() })
        } else {
            M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
                chat_id: Some(expected.into()),
                ..Default::default()
            })
        };
        alice.send(message).await.unwrap();
        alice
            .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
                show_voice_indicator: Some(true),
                ..Default::default()
            }))
            .await
            .unwrap();
        let join = alice.join_space(name, &["chatID"]).await.unwrap();
        assert!(matches!(
            inbox.expect(WAIT, answer_to(join)).await.unwrap(),
            pb::answer_message::Answer::JoinSpaceAnswer(_)
        ));
        alice.watch_space(name).await.unwrap();
        let id = inbox
            .expect(WAIT, |event| match event {
                Incoming::Sub(Sub::InitSpaceUsersMessage(m)) if m.space_name == name => m
                    .users
                    .iter()
                    .find(|user| user.space_user_id == alice.space_user_id())
                    .map(|user| user.chat_id.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(id.as_deref(), Some(expected), "{name}");
    }
    alice.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn later_spaces_receive_the_current_voice_indicator_only_when_requested() {
    use pb::client_to_server_message::Message as M;

    let server = start().await;
    let room = "http://play.test/voice-on-join";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room, "Bob", 200, 100).await;
    for (name, properties, speaking, expected) in [
        ("plain", &[][..], Some(true), false),
        ("video", &["cameraState"][..], None, true),
        ("voice", &["showVoiceIndicator"][..], None, true),
        ("quiet", &["microphoneState"][..], Some(false), false),
    ] {
        if let Some(speaking) = speaking {
            alice
                .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
                    show_voice_indicator: Some(speaking),
                    ..Default::default()
                }))
                .await
                .unwrap();
        }
        for (player, inbox) in [(&mut alice, &mut ia), (&mut bob, &mut ib)] {
            let query = player.join_space(name, properties).await.unwrap();
            assert!(matches!(
                inbox.expect(WAIT, answer_to(query)).await.unwrap(),
                pb::answer_message::Answer::JoinSpaceAnswer(_)
            ));
        }
        bob.watch_space(name).await.unwrap();
        let indicator = ib
            .expect(WAIT, |message| match message {
                Incoming::Sub(Sub::InitSpaceUsersMessage(update)) if update.space_name == name => update
                    .users
                    .iter()
                    .find(|user| user.space_user_id == alice.space_user_id())
                    .map(|user| user.show_voice_indicator),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(indicator, expected, "{name}");
    }
    alice.close().await;
    bob.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_video_spaces_do_not_forward_voice_indicator_changes() {
    use pb::client_to_server_message::Message as M;

    let server = start().await;
    let room = "http://play.test/non-video-voice";
    let (mut alice, mut alice_inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut bob_inbox) = bot(&server, room, "Bob", 200, 100).await;
    let alice_join = alice.join_space("plain-space", &[]).await.unwrap();
    alice_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Top(Top::AnswerMessage(answer))
                if answer.id == alice_join
                    && matches!(answer.answer.as_ref(), Some(pb::answer_message::Answer::JoinSpaceAnswer(_))))
            .then_some(())
        })
        .await
        .unwrap();
    alice.watch_space("plain-space").await.unwrap();
    let bob_join = bob.join_space("plain-space", &[]).await.unwrap();
    bob_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Top(Top::AnswerMessage(answer))
                if answer.id == bob_join
                    && matches!(answer.answer.as_ref(), Some(pb::answer_message::Answer::JoinSpaceAnswer(_))))
            .then_some(())
        })
        .await
        .unwrap();
    bob.watch_space("plain-space").await.unwrap();

    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            show_voice_indicator: Some(true),
            ..Default::default()
        }))
        .await
        .unwrap();

    let update = bob_inbox
        .expect(Duration::from_millis(150), |message| match message {
            Incoming::Sub(Sub::UpdateSpaceUserMessage(update))
                if update.update_mask.as_ref().is_some_and(|mask| mask.paths == ["showVoiceIndicator"]) =>
            {
                Some(())
            }
            _ => None,
        })
        .await;
    assert!(update.is_err(), "a space without video properties must not receive this update");
    alice.close().await;
    bob.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_state_change_reaches_every_member_before_the_answer() {
    use pb::answer_message::Answer;
    use pb::space_state_query::Query as Q;
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/state.json";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room, "Bob", 3000, 3000).await;
    for (b, inbox) in [(&mut alice, &mut ia), (&mut bob, &mut ib)] {
        let q = b.join_space("hall", &[]).await.unwrap();
        inbox.expect(WAIT, answer_to(q)).await.unwrap();
        // Then the whole state, as one root replace.
        let init = inbox.expect(WAIT, state_patch).await.unwrap();
        assert_eq!(init[0]["path"], "");
        assert_eq!(init[0]["value"]["recording"]["status"], "idle");
    }
    ia.clear();

    let q = alice.query(state_query("hall", Q::RaiseHand(pb::RaiseHandQuery { raised: true }))).await.unwrap();
    assert!(matches!(ia.expect(WAIT, answer_to(q)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    let patch = ia.seen().iter().find_map(state_patch).expect("the patch came before the answer");
    assert_eq!(patch[0]["op"], "add");
    assert_eq!(patch[0]["path"], "/raisedHands/0");
    assert_eq!(patch[0]["value"]["spaceUserId"], alice.space_user_id());
    let seen_by_bob = ib.expect(WAIT, |m| state_patch(m).filter(|p| p[0]["path"] == "/raisedHands/0")).await.unwrap();
    assert_eq!(seen_by_bob, patch);

    // A refused query: an error, and nothing changes.
    ib.clear();
    let vote = Q::VotePoll(pb::VotePollQuery { poll_id: "nope".into(), answer_ids: vec![] });
    let q = bob.query(state_query("hall", vote)).await.unwrap();
    match ib.expect(WAIT, answer_to(q)).await.unwrap() {
        Answer::Error(e) => assert!(e.message.contains("Poll nope does not exist in this space"), "{}", e.message),
        other => panic!("{other:?}"),
    }
    assert!(ib.seen().iter().all(|m| state_patch(m).is_none()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replacing_a_same_tab_connection_does_not_leak_area_occupancy() {
    let dir = std::env::temp_dir().join(format!("wa-rust-same-tab-area-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/t.wam"),
        r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[{"id":"area","x":0,"y":0,"width":100,"height":100,"name":"","visible":true,"properties":[{"id":"capacity","type":"maxUsersInAreaPropertyData","maxUsers":1}]}],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let server = start_with(&[("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]).await.0;
    let room = "http://play.test/~/maps/t.wam";
    let (observer, mut inbox) = bot(&server, room, "Observer", 500, 500).await;
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "same-user".into(), ..Default::default() });
    let (old, _) = bot_with_ids(&server, room, "Old", 50, 50, token.clone(), "same-tab", "old-connection").await;
    let (new, _) = bot_with_ids(&server, room, "New", 50, 50, token, "same-tab", "new-connection").await;
    new.close().await;

    inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::AreaPropertyVariableMessage(variable))
                if variable.area_id == "area"
                    && variable.property_id == "capacity"
                    && variable.key == "maxUsersReached"
                    && variable.value == "false" =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();

    old.close().await;
    observer.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_first_join_livekit_fetch_keeps_details_and_does_not_block_a_space_leave() {
    use tokio::sync::{Notify, Semaphore};

    let credentials_requested = std::sync::Arc::new(Notify::new());
    let requested = credentials_requested.clone();
    let release_credentials = std::sync::Arc::new(Semaphore::new(0));
    let release = release_credentials.clone();
    let credentials_finished = std::sync::Arc::new(Notify::new());
    let finished = credentials_finished.clone();
    let user_ids = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let next_user_id = user_ids.clone();
    let admin_app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(move || {
                let user_id = next_user_id.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                async move {
                    axum::Json(serde_json::json!({
                        "status": "ok", "email": null, "userUuid": format!("admin-uuid-{user_id}"), "tags": ["member"],
                        "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                        "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false,
                    }))
                }
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({"group": "acme", "mapUrl": "http://maps.test/m.json"}))
            }),
        )
        .route(
            "/api/livekit/credentials",
            axum::routing::get(move || {
                let requested = requested.clone();
                let release = release.clone();
                let finished = finished.clone();
                async move {
                    requested.notify_one();
                    let permit = release.acquire().await.unwrap();
                    permit.forget();
                    finished.notify_one();
                    axum::Json(serde_json::json!({
                        "livekitHost": "http://livekit.test", "livekitApiKey": "key",
                        "livekitApiSecret": "secret", "maxUsersForWebrtc": 4,
                    }))
                }
            }),
        );
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    let (stop_admin, admin_stopped) = tokio::sync::oneshot::channel();
    let admin_server = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async {
                let _ = admin_stopped.await;
            })
            .await
            .unwrap();
    });

    let config = Config::load(Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect())).unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "admin-token",
        serde_json::json!({"api/livekit/credentials": "v1"}),
        reqwest::Client::new(),
    ));
    let spaces = state.spaces.clone();
    let play_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play_listener.local_addr().unwrap());
    let (stop_play, play_stopped) = tokio::sync::oneshot::channel();
    let play_server = tokio::spawn(async move {
        axum::serve(play_listener, router(state))
            .with_graceful_shutdown(async {
                let _ = play_stopped.await;
            })
            .await
            .unwrap();
    });

    let (mut alice, mut inbox) = bot(&server, "http://play.test/@/acme/world/lobby", "Alice", 100, 100).await;
    let plain = alice.join_space("plain", &["showVoiceIndicator"]).await.unwrap();
    tokio::select! {
        _ = credentials_requested.notified() => panic!("plain spaces must not request LiveKit credentials"),
        answer = inbox.expect(WAIT, answer_to(plain)) => assert!(matches!(answer.unwrap(), pb::answer_message::Answer::JoinSpaceAnswer(_))),
    }
    let space_name = "slow-credentials-space";
    let alice_join_id = alice.join_space(space_name, &MEDIA).await.unwrap();
    tokio::time::timeout(WAIT, credentials_requested.notified()).await.unwrap();
    let space_key = format!("acme.{space_name}");
    let space_actor = spaces.get(&space_key).expect("space actor started the credential fetch");
    space_actor
        .send(wa_server::space_actor::SpaceCmd::Details {
            id: alice.space_user_id(),
            update: wa_core::space::DetailsUpdate { show_voice_indicator: Some(true), ..Default::default() },
        })
        .await
        .unwrap();
    let (mut bob, mut bob_inbox) = bot(&server, "http://play.test/@/acme/world/lobby", "Bob", 200, 100).await;
    bob.join_space(space_name, &MEDIA).await.unwrap();

    let leave_id = bob
        .query(pb::query_message::Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: space_name.into() }))
        .await
        .unwrap();
    bob_inbox
        .expect(Duration::from_secs(1), |message| match message {
            Incoming::Top(Top::AnswerMessage(answer))
                if answer.id == leave_id
                    && matches!(answer.answer.as_ref(), Some(pb::answer_message::Answer::LeaveSpaceAnswer(_))) =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();

    // Both joins are waiting for credentials. The actor decides which filter matches.
    let incompatible = bob
        .query(pb::query_message::Query::JoinSpaceQuery(pb::JoinSpaceQuery {
            space_name: space_name.into(),
            filter_type: 1,
            properties_to_sync: vec![],
        }))
        .await
        .unwrap();
    let compatible = bob.join_space(space_name, &MEDIA).await.unwrap();
    let barrier = bob
        .query(pb::query_message::Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "other".into() }))
        .await
        .unwrap();
    bob_inbox.expect(WAIT, answer_to(barrier)).await.unwrap();
    release_credentials.add_permits(1);
    assert!(matches!(
        bob_inbox.expect(WAIT, answer_to(incompatible)).await.unwrap(),
        pb::answer_message::Answer::Error(_)
    ));
    assert!(matches!(
        bob_inbox.expect(WAIT, answer_to(compatible)).await.unwrap(),
        pb::answer_message::Answer::JoinSpaceAnswer(_)
    ));
    tokio::time::timeout(WAIT, credentials_finished.notified()).await.unwrap();
    inbox
        .expect(WAIT, |message| match message {
            Incoming::Top(Top::AnswerMessage(answer))
                if answer.id == alice_join_id
                    && matches!(answer.answer.as_ref(), Some(pb::answer_message::Answer::JoinSpaceAnswer(_))) =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();
    alice.watch_space(space_name).await.unwrap();
    let users = inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::InitSpaceUsersMessage(update)) if update.space_name == space_name => {
                Some(update.users.clone())
            }
            _ => None,
        })
        .await
        .unwrap();
    assert!(users.iter().any(|user| user.space_user_id == alice.space_user_id() && user.show_voice_indicator));
    alice.close().await;
    bob.close().await;
    let _ = stop_play.send(());
    let _ = stop_admin.send(());
    play_server.await.unwrap();
    admin_server.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leave_while_awaiting_credentials_cancels_queued_join_and_state_query_with_errors() {
    check_pending_join(PendingAction::Leave).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn aborting_a_queued_state_query_keeps_the_join_and_skips_the_patch() {
    check_pending_join(PendingAction::AbortStateQuery).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_aborted_join_cannot_set_the_filter_for_its_replacement() {
    check_pending_join(PendingAction::ReplaceJoin).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn aborting_a_second_join_preserves_the_first_membership() {
    check_pending_join(PendingAction::AbortSecondJoin).await;
}

enum PendingAction {
    AbortSecondJoin,
    Leave,
    AbortStateQuery,
    ReplaceJoin,
}

async fn check_pending_join(action: PendingAction) {
    use pb::answer_message::Answer;
    use pb::space_state_query::Query as Q;
    use tokio::sync::{Notify, Semaphore};

    let credentials_requested = std::sync::Arc::new(Notify::new());
    let requested = credentials_requested.clone();
    let release_credentials = std::sync::Arc::new(Semaphore::new(0));
    let release = release_credentials.clone();
    let user_ids = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let next_user_id = user_ids.clone();
    let admin_app = axum::Router::new()
        .route(
            "/api/room/access",
            axum::routing::get(move || {
                let user_id = next_user_id.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                async move {
                    axum::Json(serde_json::json!({
                        "status": "ok", "email": null, "userUuid": format!("admin-uuid-{user_id}"), "tags": ["member"],
                        "visitCardUrl": null, "isCharacterTexturesValid": true, "characterTextures": [],
                        "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "", "canEdit": false,
                    }))
                }
            }),
        )
        .route(
            "/api/map",
            axum::routing::get(|| async {
                axum::Json(serde_json::json!({"group": "acme", "mapUrl": "http://maps.test/m.json"}))
            }),
        )
        .route(
            "/api/livekit/credentials",
            axum::routing::get(move || {
                let requested = requested.clone();
                let release = release.clone();
                async move {
                    requested.notify_one();
                    let permit = release.acquire().await.unwrap();
                    permit.forget();
                    axum::Json(serde_json::json!({
                        "livekitHost": "http://livekit.test", "livekitApiKey": "key",
                        "livekitApiSecret": "secret", "maxUsersForWebrtc": 4,
                    }))
                }
            }),
        );
    let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_url = format!("http://{}", admin_listener.local_addr().unwrap());
    let (stop_admin, admin_stopped) = tokio::sync::oneshot::channel();
    let admin_server = tokio::spawn(async move {
        axum::serve(admin_listener, admin_app)
            .with_graceful_shutdown(async {
                let _ = admin_stopped.await;
            })
            .await
            .unwrap();
    });

    let config = Config::load(Env::new([("SECRET_KEY".to_owned(), "test".to_owned())].into_iter().collect())).unwrap();
    let mut state = AppState::new(config);
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &admin_url,
        "admin-token",
        serde_json::json!({"api/livekit/credentials": "v1"}),
        reqwest::Client::new(),
    ));
    let play_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play_listener.local_addr().unwrap());
    let (stop_play, play_stopped) = tokio::sync::oneshot::channel();
    let play_server = tokio::spawn(async move {
        axum::serve(play_listener, router(state))
            .with_graceful_shutdown(async {
                let _ = play_stopped.await;
            })
            .await
            .unwrap();
    });

    let (mut alice, mut inbox) = bot(&server, "http://play.test/@/acme/world/lobby", "Alice", 100, 100).await;
    let space_name = "cancelled-join-space";
    let join_id = alice.join_space(space_name, &MEDIA).await.unwrap();
    tokio::time::timeout(WAIT, credentials_requested.notified()).await.unwrap();

    let pending = match action {
        PendingAction::ReplaceJoin | PendingAction::AbortSecondJoin => {
            pb::query_message::Query::JoinSpaceQuery(pb::JoinSpaceQuery {
                space_name: space_name.into(),
                filter_type: 1,
                properties_to_sync: vec![],
            })
        }
        _ => state_query(space_name, Q::RaiseHand(pb::RaiseHandQuery { raised: true })),
    };
    let pending_id = alice.query(pending).await.unwrap();
    let leave = |name: &str| pb::query_message::Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: name.into() });
    let abort = match action {
        PendingAction::Leave => None,
        PendingAction::ReplaceJoin => Some(join_id),
        PendingAction::AbortStateQuery | PendingAction::AbortSecondJoin => Some(pending_id),
    };
    if let Some(id) = abort {
        alice
            .send(pb::client_to_server_message::Message::AbortQueryMessage(pb::AbortQueryMessage { id }))
            .await
            .unwrap();
        // A reply for another space proves the socket processed the abort before credentials arrived.
        let barrier = alice.query(leave("unrelated")).await.unwrap();
        assert!(matches!(inbox.expect(WAIT, answer_to(barrier)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
        release_credentials.add_permits(1);

        let first = inbox.expect(WAIT, answer_to(join_id)).await.unwrap();
        let second = inbox.expect(WAIT, answer_to(pending_id)).await.unwrap();
        let (cancelled, joined) = if id == join_id { (first, second) } else { (second, first) };
        assert!(matches!(joined, Answer::JoinSpaceAnswer(_)), "{joined:?}");
        let expected = match action {
            PendingAction::AbortStateQuery => "Client abort message received",
            _ => "Join space aborted",
        };
        assert!(matches!(cancelled, Answer::Error(e) if e.message == expected));
        assert!(inbox.seen().iter().filter_map(state_patch).all(|patch| patch[0]["path"] != "/raisedHands/0"));

        // The surviving membership can still raise the hand.
        inbox.clear();
        let next =
            alice.query(state_query(space_name, Q::RaiseHand(pb::RaiseHandQuery { raised: true }))).await.unwrap();
        assert!(matches!(inbox.expect(WAIT, answer_to(next)).await.unwrap(), Answer::SpaceStateAnswer(_)));
        assert!(inbox.seen().iter().filter_map(state_patch).any(|patch| patch[0]["path"] == "/raisedHands/0"));
    } else {
        let leave_id = alice.query(leave(space_name)).await.unwrap();
        assert!(matches!(inbox.expect(Duration::from_secs(1), answer_to(join_id)).await.unwrap(), Answer::Error(_)));
        assert!(matches!(inbox.expect(Duration::from_secs(1), answer_to(pending_id)).await.unwrap(), Answer::Error(_)));
        assert!(matches!(
            inbox.expect(Duration::from_secs(1), answer_to(leave_id)).await.unwrap(),
            Answer::LeaveSpaceAnswer(_)
        ));
        release_credentials.add_permits(1);
    }
    alice.close().await;
    let _ = stop_play.send(());
    let _ = stop_admin.send(());
    play_server.await.unwrap();
    admin_server.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_admin_kicks_and_forces_a_mute_in_a_space() {
    use pb::private_space_event::Event as P;
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/e2e.json";
    let admin_token = wa_server::jwt::create(
        "test",
        wa_server::jwt::Claims {
            identifier: "admin@test".into(),
            tags: Some(vec!["admin".into()]),
            ..Default::default()
        },
    );
    let connect = |name: &str, token: Option<String>, x: i32| {
        Bot::connect(Options {
            server: server.clone(),
            room_url: room.into(),
            name: name.into(),
            x,
            y: 100,
            viewport: SCREEN,
            availability: 1,
            token,
            tab_id: None,
            connection_id: None,
        })
    };
    let (mut alice, sa) = connect("Alice", Some(admin_token), 100).await.unwrap();
    let (mut bob, sb) = connect("Bob", None, 3000).await.unwrap();
    let (mut ia, mut ib) = (Inbox::spawn(sa), Inbox::spawn(sb));
    for (bot, inbox) in [(&mut alice, &mut ia), (&mut bob, &mut ib)] {
        let q = bot.join_space("s", &[]).await.unwrap();
        inbox.expect(WAIT, answer_to(q)).await.unwrap();
    }
    let private = |to: String, e: P| {
        pb::client_to_server_message::Message::PrivateEvent(pb::PrivateEventFrontToPusher {
            space_name: "s".into(),
            receiver_user_id: to,
            space_event: Some(pb::PrivateSpaceEvent { event: Some(e) }),
        })
    };
    // Bob is no admin: his kick goes nowhere, his mute is a request.
    bob.send(private(alice.space_user_id(), P::KickOffUser(pb::KickOffUserPrivateMessage {}))).await.unwrap();
    bob.send(private(alice.space_user_id(), P::MuteAudio(pb::MuteAudioPrivateMessage { force: true }))).await.unwrap();
    let first = ia
        .expect(WAIT, |m| match private_event(m) {
            Some((_, P::KickOffUser(_))) => Some("kick"),
            Some((_, P::MuteAudio(a))) => Some(if a.force { "forced" } else { "asked" }),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(first, "asked");
    // Alice is: both reach Bob, the mute forced.
    alice.send(private(bob.space_user_id(), P::MuteAudio(pb::MuteAudioPrivateMessage { force: false }))).await.unwrap();
    alice.send(private(bob.space_user_id(), P::KickOffUser(pb::KickOffUserPrivateMessage {}))).await.unwrap();
    let mute =
        ib.expect(WAIT, |m| matches!(private_event(m), Some((_, P::MuteAudio(a))) if a.force).then_some(())).await;
    assert!(mute.is_ok());
    let kick = ib.expect(WAIT, |m| matches!(private_event(m), Some((_, P::KickOffUser(_)))).then_some(())).await;
    assert!(kick.is_ok());
}

/// The moderator tag of a meeting room (livekitRoomAdminTag of the WAM) gives its holders the admin's rights in that
/// room's space: a mute forced, a removal relayed (#6858).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_meeting_room_tag_moderates_the_meeting() {
    use pb::private_space_event::Event as P;
    let dir = std::env::temp_dir().join(format!("wa-rust-moderator-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let wam = r#"{"version":"1.0.0","mapUrl":"./t.tmj","entities":{},"entityCollections":[],
        "areas":[{"id":"a1","name":"","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":[
        {"id":"p1","type":"livekitRoomProperty","roomName":"Board","livekitRoomAdminTag":"chair"}]}]}"#;
    std::fs::write(dir.join("maps/m.wam"), wam).unwrap();
    let (server, _) = start_with(&[("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]).await;
    let room = "http://play.test/~/maps/m.wam";
    let space = wa_core::wam::slugify_jitsi_room_name("Board", room);
    let other = format!("other.{space}");
    let token = |tag: &str| {
        Some(wa_server::jwt::create(
            "test",
            wa_server::jwt::Claims {
                identifier: format!("{tag}@test"),
                tags: Some(vec![tag.into()]),
                ..Default::default()
            },
        ))
    };
    let connect = |name: &str, token: Option<String>, x: i32| {
        Bot::connect(Options {
            server: server.clone(),
            room_url: room.into(),
            name: name.into(),
            x,
            y: 100,
            viewport: SCREEN,
            availability: 1,
            token,
            tab_id: None,
            connection_id: None,
        })
    };
    let (mut chair, sc) = connect("Chair", token("chair"), 100).await.unwrap();
    let (mut bob, sb) = connect("Bob", token("other"), 3000).await.unwrap();
    let (mut ic, mut ib) = (Inbox::spawn(sc), Inbox::spawn(sb));
    for (bot, inbox) in [(&mut chair, &mut ic), (&mut bob, &mut ib)] {
        for name in [space.as_str(), "elsewhere", &other] {
            let q = bot.join_space(name, &[]).await.unwrap();
            inbox.expect(WAIT, answer_to(q)).await.unwrap();
        }
    }
    let private = |space: &str, to: String, e: P| {
        pb::client_to_server_message::Message::PrivateEvent(pb::PrivateEventFrontToPusher {
            space_name: space.into(),
            receiver_user_id: to,
            space_event: Some(pb::PrivateSpaceEvent { event: Some(e) }),
        })
    };
    let mute = |force| P::MuteAudio(pb::MuteAudioPrivateMessage { force });
    use pb::space_event::Event as E;
    let public = |space: &str, event| {
        pb::client_to_server_message::Message::PublicEvent(pb::PublicEventFrontToPusher {
            space_name: space.into(),
            space_event: Some(pb::SpaceEvent { event: Some(event) }),
        })
    };
    let audio = E::MuteAudioForEverybody(pb::MuteAudioForEverybodyPublicMessage {});
    let video = E::MuteVideoForEverybody(pb::MuteVideoForEverybodyPublicMessage {});
    // The actor receives a local name. A different space with the same suffix is still independent.
    for outside in ["elsewhere", &other] {
        ib.clear();
        chair.send(public(outside, audio.clone())).await.unwrap();
        chair.send(private(outside, bob.space_user_id(), mute(true))).await.unwrap();
        let forced = ib
            .expect(WAIT, |m| {
                if matches!(m, Incoming::Sub(Sub::PublicEvent(_))) {
                    return Some(true);
                }
                match private_event(m) {
                    Some((_, P::MuteAudio(a))) => Some(a.force),
                    _ => None,
                }
            })
            .await
            .unwrap();
        assert!(!forced, "unexpected moderation in {outside}");
    }
    for event in [audio, video] {
        chair.send(public(&space, event.clone())).await.unwrap();
        ib.expect(WAIT, |m| match m {
            Incoming::Sub(Sub::PublicEvent(e))
                if e.space_name == space && e.space_event.as_ref()?.event.as_ref() == Some(&event) =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();
    }
    // In it: the mute is forced and the removal reaches Bob.
    chair.send(private(&space, bob.space_user_id(), mute(false))).await.unwrap();
    chair.send(private(&space, bob.space_user_id(), P::KickOffUser(pb::KickOffUserPrivateMessage {}))).await.unwrap();
    let forced =
        ib.expect(WAIT, |m| matches!(private_event(m), Some((_, P::MuteAudio(a))) if a.force).then_some(())).await;
    assert!(forced.is_ok());
    let kick = ib.expect(WAIT, |m| matches!(private_event(m), Some((_, P::KickOffUser(_)))).then_some(())).await;
    assert!(kick.is_ok());
}

#[tokio::test]
async fn malformed_matrix_properties_are_rejected_before_calling_synapse() {
    use reqwest::Method;
    let (server, _) = start_with(&[("SECRET_KEY", "test"), ("MAP_STORAGE_API_TOKEN", "ms")]).await;
    let client = reqwest::Client::new();
    let invalid = serde_json::json!({"id":"p","type":"matrixRoomPropertyData","shouldOpenAutomatically":true,
        "displayName":"Lobby","serverData":{"matrixRoomId":null}});
    for method in [Method::POST, Method::PATCH, Method::DELETE] {
        let response = client
            .request(method.clone(), format!("{server}/roomArea"))
            .header("authorization", "ms")
            .json(&invalid)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        let expected = if method == Method::POST { "Invalid Request Body" } else { "Invalid request body" };
        assert_eq!(response.text().await.unwrap(), expected);
    }
}

#[tokio::test]
async fn unprovisioned_area_changes_need_authentication_but_no_matrix_connection() {
    let (server, _) = start_with(&[("SECRET_KEY", "test"), ("MAP_STORAGE_API_TOKEN", "ms")]).await;
    let http = reqwest::Client::new();
    let url = format!("{server}/roomArea");
    for data in [serde_json::json!({}), serde_json::json!({"matrixRoomId":""})] {
        let property = serde_json::json!({"id":"p","type":"matrixRoomPropertyData","shouldOpenAutomatically":true,
            "displayName":"Lobby","serverData":data});
        for (method, status) in [(reqwest::Method::PATCH, 200), (reqwest::Method::DELETE, 204)] {
            let request = || http.request(method.clone(), &url).json(&property);
            assert_eq!(request().send().await.unwrap().status(), 401);
            assert_eq!(request().header("authorization", "ms").send().await.unwrap().status(), status);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn area_chat_rooms_are_made_in_synapse_and_players_go_in_and_out() {
    use pb::client_to_server_message::Message as M;
    let resume = std::sync::Arc::new(tokio::sync::Notify::new());
    let (synapse, calls) = fake_synapse_with_pending_invite(Some(resume.clone())).await;
    let rooms = ["!area:d", "!refused:d", "!retry:d", "!second:d", "!pending:d"];
    let map = crate::matrix_areas::chat_map(&rooms.map(|room| (room, &[][..])));
    let storage = crate::matrix_areas::storage(&[("area.wam", map)]);
    let vars = [
        ("STORAGE_DIRECTORY", storage.to_str().unwrap()),
        ("SECRET_KEY", "test"),
        ("MATRIX_API_URI", synapse.as_str()),
        ("MATRIX_ADMIN_USER", "admin"),
        ("MATRIX_ADMIN_PASSWORD", "p"),
        ("MATRIX_DOMAIN", "d"),
        ("MAP_STORAGE_API_TOKEN", "ms"),
    ];
    let (admin_url, admin_calls) = fake_admin().await;
    let mut state = AppState::new(
        Config::load(Env::new(vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect())).unwrap(),
    );
    state.admin =
        Some(wa_server::admin_api::AdminApi::with(&admin_url, "tok", serde_json::json!({}), reqwest::Client::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let sessions = state.sessions.clone();
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    let http = reqwest::Client::new();
    let property = serde_json::json!({"id": "p1", "type": "matrixRoomPropertyData", "shouldOpenAutomatically": true,
        "displayName": "Lobby", "resourceUrl": format!("{server}/roomArea"), "serverData": {}});

    // map-storage creates the room, with its token only.
    assert_eq!(http.post(format!("{server}/roomArea")).json(&property).send().await.unwrap().status(), 401);
    let r = http.post(format!("{server}/roomArea")).header("authorization", "ms").json(&property).send().await.unwrap();
    assert_eq!(r.status(), 201);
    let created: serde_json::Value = r.json().await.unwrap();
    assert_eq!(created["serverData"]["matrixRoomId"], "!area:d");
    let mut renamed = created.clone();
    renamed["displayName"] = "Hall".into();
    let r = http.patch(format!("{server}/roomArea")).header("authorization", "ms").json(&renamed).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let seen = calls.lock().join("\n");
    assert!(seen.contains("POST /_synapse/admin/v1/users/@admin:d/override_ratelimit"), "{seen}");
    assert!(seen.contains("PUT /_matrix/client/r0/rooms/!folder:d/state/m.space.child/!area:d"), "{seen}");
    assert!(seen.contains("PUT /_matrix/client/r0/rooms/!area:d/state/m.room.name {\"name\":\"Hall\"}"), "{seen}");
    assert_eq!(seen.matches("/login").count(), 1, "one login for every call: {seen}");

    // An admin of the world walks in: invited and moderator; leaving and closing kick them.
    let expect_chat_id = async |chat_id: &str| {
        let update =
            serde_json::json!({"userIdentifier":"a@test","roomUrl":"http://play.test/~/area.wam","chatId":chat_id});
        tokio::time::timeout(WAIT, async {
            while !admin_calls
                .lock()
                .iter()
                .any(|call| serde_json::from_str::<serde_json::Value>(call).ok().as_ref() == Some(&update))
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    };
    let admin_token = wa_server::jwt::create(
        "test",
        wa_server::jwt::Claims { identifier: "a@test".into(), tags: Some(vec!["admin".into()]), ..Default::default() },
    );
    let (mut alice, stream) = Bot::connect(Options {
        server: server.clone(),
        room_url: "http://play.test/~/area.wam".into(),
        name: "Alice".into(),
        x: 100,
        y: 100,
        viewport: SCREEN,
        availability: 1,
        token: Some(admin_token),
        tab_id: None,
        connection_id: None,
    })
    .await
    .unwrap();
    let mut ia = Inbox::spawn(stream);
    let q = alice
        .query(pb::query_message::Query::EnterChatRoomAreaQuery(pb::EnterChatRoomAreaQuery {
            room_id: "!area:d".into(),
        }))
        .await
        .unwrap();
    // Admin still has @stale:d. Only the current session can establish the Matrix login.
    let refused = ia.expect(WAIT, answer_to(q)).await.unwrap();
    assert!(
        matches!(refused, pb::answer_message::Answer::Error(ref e) if e.message.contains("try again later")),
        "{refused:?}"
    );
    alice
        .send(M::UpdateChatIdMessage(pb::UpdateChatIdMessage { email: "a@test".into(), chat_id: "@a:d".into() }))
        .await
        .unwrap();
    expect_chat_id("@a:d").await;
    // A presence change must not redirect the area invitation or moderator rights.
    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            chat_id: Some("@display:d".into()),
            ..Default::default()
        }))
        .await
        .unwrap();
    let q = alice
        .query(pb::query_message::Query::EnterChatRoomAreaQuery(pb::EnterChatRoomAreaQuery {
            room_id: "!area:d".into(),
        }))
        .await
        .unwrap();
    let answer = ia.expect(WAIT, answer_to(q)).await.unwrap();
    assert!(matches!(answer, pb::answer_message::Answer::EnterChatRoomAreaAnswer(_)));
    let seen = calls.lock().join("\n");
    assert!(seen.contains("POST /_matrix/client/r0/rooms/!area:d/invite {\"user_id\":\"@a:d\"}"), "{seen}");
    assert!(seen.contains("\"@a:d\":50"), "{seen}");
    alice
        .send(M::UpdateChatIdMessage(pb::UpdateChatIdMessage { email: "a@test".into(), chat_id: "@new:d".into() }))
        .await
        .unwrap();
    expect_chat_id("@new:d").await;
    alice.send(M::LeaveChatRoomAreaMessage(pb::LeaveChatRoomAreaMessage { room_id: "!area:d".into() })).await.unwrap();
    let kicked = || calls.lock().iter().filter(|c| c.contains("/kick") && c.contains("@a:d")).count();
    let deadline = std::time::Instant::now() + WAIT;
    while kicked() == 0 && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(kicked(), 1);

    let q = alice
        .query(pb::query_message::Query::EnterChatRoomAreaQuery(pb::EnterChatRoomAreaQuery {
            room_id: "!refused:d".into(),
        }))
        .await
        .unwrap();
    assert!(matches!(ia.expect(WAIT, answer_to(q)).await.unwrap(), pb::answer_message::Answer::Error(_)));
    let seen = calls.lock().join("\n");
    assert!(seen.contains("!refused:d/invite {\"user_id\":\"@new:d\"}"), "{seen}");
    assert!(seen.contains("!refused:d/state/m.room.member/%40new%3Ad"), "{seen}");
    assert!(!seen.contains("!refused:d/state/m.room.power_levels") && !seen.contains("@stale:d"), "{seen}");

    // Two failed restores must not turn a temporary grant into permanent access.
    let enter =
        || pb::query_message::Query::EnterChatRoomAreaQuery(pb::EnterChatRoomAreaQuery { room_id: "!retry:d".into() });
    let q = alice.query(enter()).await.unwrap();
    assert!(matches!(
        ia.expect(WAIT, answer_to(q)).await.unwrap(),
        pb::answer_message::Answer::EnterChatRoomAreaAnswer(_)
    ));
    alice.send(M::LeaveChatRoomAreaMessage(pb::LeaveChatRoomAreaMessage { room_id: "!retry:d".into() })).await.unwrap();
    let q = alice.query(enter()).await.unwrap();
    assert!(matches!(ia.expect(WAIT, answer_to(q)).await.unwrap(), pb::answer_message::Answer::Error(_)));
    let seen = calls.lock().join("\n");
    assert_eq!(seen.matches("!retry:d/invite").count(), 1);
    assert_eq!(seen.matches("!retry:d/kick").count(), 1);
    let q = alice.query(enter()).await.unwrap();
    assert!(matches!(
        ia.expect(WAIT, answer_to(q)).await.unwrap(),
        pb::answer_message::Answer::EnterChatRoomAreaAnswer(_)
    ));
    let seen = calls.lock().join("\n");
    assert_eq!(seen.matches("\"@new:d\":15").count(), 3);
    assert_eq!(seen.matches("!retry:d/invite").count(), 2);

    // Disconnect without an explicit leave. Only successful invitations need cleanup.
    let q = alice
        .query(pb::query_message::Query::EnterChatRoomAreaQuery(pb::EnterChatRoomAreaQuery {
            room_id: "!second:d".into(),
        }))
        .await
        .unwrap();
    assert!(matches!(
        ia.expect(WAIT, answer_to(q)).await.unwrap(),
        pb::answer_message::Answer::EnterChatRoomAreaAnswer(_)
    ));
    alice
        .query(pb::query_message::Query::EnterChatRoomAreaQuery(pb::EnterChatRoomAreaQuery {
            room_id: "!pending:d".into(),
        }))
        .await
        .unwrap();
    tokio::time::timeout(WAIT, async {
        while !calls.lock().iter().any(|c| c.contains("!pending:d/invite")) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    sessions.iter().next().unwrap().value().end();
    resume.notify_one();
    alice.close().await;
    tokio::time::timeout(WAIT, async {
        while !["!second:d/kick", "!pending:d/kick"]
            .iter()
            .all(|path| calls.lock().iter().any(|c| c.contains(path) && c.contains("@new:d")))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(!calls.lock().iter().any(|c| c.contains("!refused:d/kick")));
    assert!(!calls.lock().iter().any(|c| c.contains("!pending:d/state/m.room.power_levels")));

    // A partial cleanup must keep the admin available for a retry.
    let mut broken = renamed.clone();
    broken["serverData"]["matrixRoomId"] = serde_json::json!("!broken:d");
    let r = http.delete(format!("{server}/roomArea")).header("authorization", "ms").json(&broken).send().await.unwrap();
    assert_eq!(r.status(), 500);
    assert!(!calls.lock().iter().any(|c| c.contains("!broken:d/kick") && c.contains("@admin:d")));

    calls.lock().clear();
    let r =
        http.delete(format!("{server}/roomArea")).header("authorization", "ms").json(&renamed).send().await.unwrap();
    assert_eq!(r.status(), 204);
    let seen = calls.lock().join("\n");
    assert!(seen.contains("@gone:d") && seen.contains("@joined:d"), "{seen}");
    assert!(!seen.contains("@left:d") && !seen.contains("@banned:d"), "{seen}");
    assert!(seen.lines().last().unwrap().contains("@admin:d"), "{seen}");
    assert!(seen.contains("kick {\"reason\":\"kick\",\"user_id\":\"@admin:d\"}"), "{seen}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn space_relays_transient_screen_events_but_persists_only_authorized_annotations() {
    use pb::answer_message::Answer;
    use pb::client_to_server_message::Message as M;
    use pb::screen_annotation_event::Operation;
    use pb::space_event::Event;
    use pb::space_state_query::Query as Q;

    let server = start().await;
    let room = "http://play.test/_/global/maps.test/annotations.json";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, room, "Bob", 3000, 3000).await;
    for (bot, inbox) in [(&mut alice, &mut ia), (&mut bob, &mut ib)] {
        let q = bot.join_space("hall", &MEDIA).await.unwrap();
        assert!(matches!(inbox.expect(WAIT, answer_to(q)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
        let init = inbox.expect(WAIT, state_patch).await.unwrap();
        assert_eq!(init[0]["value"]["annotations"], serde_json::json!({}));
        inbox.clear();
    }
    let target = alice.space_user_id();
    alice
        .send(M::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
            space_name: "hall".into(),
            user: Some(pb::SpaceUser { screen_sharing_state: true, ..Default::default() }),
            update_mask: Some(prost_types::FieldMask { paths: vec!["screenSharingState".into()] }),
        }))
        .await
        .unwrap();

    let stroke = pb::ScreenAnnotationElement {
        id: "stroke".into(),
        author_user_id: "forged".into(),
        tool: "pen".into(),
        color: "#ff0000".into(),
        width: 0.01,
        points: vec![pb::ScreenAnnotationPoint { x: 0.25, y: 0.5 }],
    };
    let draft = Event::ScreenAnnotation(pb::ScreenAnnotationEvent {
        target_user_id: target.clone(),
        operation: Some(Operation::Draft(pb::ScreenAnnotationElement { tool: "pointer".into(), ..stroke.clone() })),
    });
    let effect = Event::PresenterEffect(pb::PresenterEffectEvent {
        target_user_id: target.clone(),
        tool: "laser".into(),
        x: 0.5,
        y: 0.5,
        active: true,
        ..Default::default()
    });
    for event in [draft, effect] {
        alice
            .send(M::PublicEvent(pb::PublicEventFrontToPusher {
                space_name: "hall".into(),
                space_event: Some(pb::SpaceEvent { event: Some(event.clone()) }),
            }))
            .await
            .unwrap();
        ib.expect(WAIT, |message| match message {
            Incoming::Sub(Sub::PublicEvent(e))
                if e.sender_user_id == target && e.space_event.as_ref()?.event.as_ref() == Some(&event) =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();
    }
    let missing =
        Q::UpsertScreenAnnotation(pb::UpsertScreenAnnotationQuery { target_user_id: target.clone(), element: None });
    let q = bob.query(state_query("hall", missing)).await.unwrap();
    assert!(
        matches!(ib.expect(WAIT, answer_to(q)).await.unwrap(), Answer::Error(e) if e.message.contains("Missing annotation element"))
    );
    let upsert = Q::UpsertScreenAnnotation(pb::UpsertScreenAnnotationQuery {
        target_user_id: target.clone(),
        element: Some(stroke.clone()),
    });
    let q = bob.query(state_query("hall", upsert.clone())).await.unwrap();
    assert!(matches!(ib.expect(WAIT, answer_to(q)).await.unwrap(), Answer::Error(_)));
    assert!(ib.seen().iter().all(|m| state_patch(m).is_none()));

    let allow = Q::SetScreenAnnotationOthersAllowed(pb::SetScreenAnnotationOthersAllowedQuery { allowed: true });
    let q = alice.query(state_query("hall", allow)).await.unwrap();
    assert!(matches!(ia.expect(WAIT, answer_to(q)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    let q = bob.query(state_query("hall", upsert)).await.unwrap();
    assert!(matches!(ib.expect(WAIT, answer_to(q)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    let patch = ia.expect(WAIT, |m| state_patch(m).filter(|p| p[0]["value"]["id"] == "stroke")).await.unwrap();
    assert_eq!(patch[0]["value"]["authorUserId"], bob.space_user_id());
    assert_eq!(patch[0]["value"]["points"][0]["x"], 0.25);

    // A late viewer paints in object-key order, including when IDs sort opposite to the drawing order.
    let overlay = Q::UpsertScreenAnnotation(pb::UpsertScreenAnnotationQuery {
        target_user_id: target.clone(),
        element: Some(pb::ScreenAnnotationElement { id: "overlay".into(), color: "#0000ff".into(), ..stroke }),
    });
    let q = alice.query(state_query("hall", overlay)).await.unwrap();
    assert!(matches!(ia.expect(WAIT, answer_to(q)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    let (mut carol, mut ic) = bot(&server, room, "Carol", 4000, 4000).await;
    let q = carol.join_space("hall", &MEDIA).await.unwrap();
    assert!(matches!(ic.expect(WAIT, answer_to(q)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    let snapshot = ic.expect(WAIT, state_patch).await.unwrap();
    let elements = snapshot[0]["value"]["annotations"][&target]["elements"].as_object().unwrap();
    assert_eq!(elements.keys().collect::<Vec<_>>(), ["stroke", "overlay"]);

    let clear = Q::ClearScreenAnnotations(pb::ClearScreenAnnotationsQuery {});
    let q = alice.query(state_query("hall", clear)).await.unwrap();
    assert!(matches!(ia.expect(WAIT, answer_to(q)).await.unwrap(), Answer::SpaceStateAnswer(_)));
    let deletion = ib.expect(WAIT, |m| state_patch(m).filter(|patch| patch[0]["op"] == "remove")).await.unwrap();
    assert!(deletion.as_array().unwrap().iter().any(|op| op["path"] == patch[0]["path"]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_space_with_large_annotations_accepts_late_viewers() {
    use pb::answer_message::Answer;
    use pb::client_to_server_message::Message as M;
    use pb::space_state_query::Query as Q;

    let server = start().await;
    let room = "http://play.test/_/global/maps.test/large-annotations.json";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let q = alice.join_space("hall", &MEDIA).await.unwrap();
    assert!(matches!(ia.expect(WAIT, answer_to(q)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    alice
        .send(M::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
            space_name: "hall".into(),
            user: Some(pb::SpaceUser { screen_sharing_state: true, ..Default::default() }),
            update_mask: Some(prost_types::FieldMask { paths: vec!["screenSharingState".into()] }),
        }))
        .await
        .unwrap();
    let points: Vec<_> = (0..5000)
        .map(|i| pb::ScreenAnnotationPoint { x: (i as f32 + 0.1) / 5000.0, y: (i as f32 + 0.7) / 5000.0 })
        .collect();
    let strokes = 12;
    for i in 0..strokes {
        let upsert = Q::UpsertScreenAnnotation(pb::UpsertScreenAnnotationQuery {
            target_user_id: alice.space_user_id(),
            element: Some(pb::ScreenAnnotationElement {
                id: format!("stroke-{i}"),
                author_user_id: String::new(),
                tool: "pen".into(),
                color: "#ff0000".into(),
                width: 0.01,
                points: points.clone(),
            }),
        });
        let q = alice.query(state_query("hall", upsert)).await.unwrap();
        assert!(matches!(ia.expect(WAIT, answer_to(q)).await.unwrap(), Answer::SpaceStateAnswer(_)));
        ia.clear();
    }

    let (mut carol, mut ic) = bot(&server, room, "Carol", 4000, 4000).await;
    let q = carol.join_space("hall", &MEDIA).await.unwrap();
    assert!(matches!(ic.expect(WAIT, answer_to(q)).await, Ok(Answer::JoinSpaceAnswer(_))), "the join was not answered");
    let Ok(snapshot) = ic.expect(WAIT, state_patch).await else { panic!("the late viewer was disconnected") };
    assert!(snapshot.to_string().len() > 2 * 1024 * 1024, "the state must exceed the queue limit");
    let elements = snapshot[0]["value"]["annotations"][&alice.space_user_id()]["elements"].as_object().unwrap();
    assert_eq!(elements.len(), strokes);
    let q = carol.join_space("lobby", &MEDIA).await.unwrap();
    assert!(ic.expect(WAIT, answer_to(q)).await.is_ok(), "the session must survive the join");
}

#[tokio::test]
async fn prometheus_uses_only_the_dedicated_listener_when_configured() {
    let metrics = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = metrics.local_addr().unwrap();
    let (server, _, state) =
        start_state(&[("SECRET_KEY", "test"), ("PROMETHEUS_PORT", &address.port().to_string())]).await;
    let app = wa_server::http::prometheus_routes().with_state(state);
    tokio::spawn(async move { axum::serve(metrics, app).await });

    let response = reqwest::get(format!("http://{address}/metrics")).await.unwrap();
    assert_eq!(response.status(), 200);
    assert!(response.text().await.unwrap().contains("workadventure_nb_rooms"));
    assert_eq!(reqwest::get(format!("{server}/metrics")).await.unwrap().status(), 404);
    assert_eq!(reqwest::get(format!("{server}/ping")).await.unwrap().text().await.unwrap(), "pong");
}

#[tokio::test]
async fn prometheus_counts_media_across_spaces_and_releases_the_world_label() {
    use pb::client_to_server_message::Message as M;
    let (server, _) = start_with(&[("SECRET_KEY", "test"), ("PROMETHEUS_AUTHORIZATION_TOKEN", "probe")]).await;
    let room = "http://metric.test/_/global/maps.test/office.json";
    let (mut alice, mut inbox) = bot(&server, room, "Alice", 100, 100).await;
    let http = reqwest::Client::new();
    let endpoint = format!("{server}/metrics");
    assert_eq!(http.get(&endpoint).send().await.unwrap().status(), 401);
    for name in ["one", "two"] {
        let id = alice.join_space(name, &MEDIA).await.unwrap();
        assert!(matches!(
            inbox.expect(WAIT, answer_to(id)).await.unwrap(),
            pb::answer_message::Answer::JoinSpaceAnswer(_)
        ));
        alice
            .send(M::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
                space_name: name.into(),
                user: Some(pb::SpaceUser { microphone_state: true, ..Default::default() }),
                update_mask: Some(prost_types::FieldMask { paths: vec!["microphoneState".into()] }),
            }))
            .await
            .unwrap();
    }
    let check = async |expected: Option<u32>| {
        tokio::time::timeout(WAIT, async {
            loop {
                let body = http
                    .get(&endpoint)
                    .bearer_auth("probe")
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .text()
                    .await
                    .unwrap();
                let matches = ["publishers_per_space", "watchers_per_world"].iter().all(|name| {
                    let prefix = format!("workadventure_nb_{name}{{world=\"http://metric.test\"}} ");
                    let value = body.lines().find_map(|line| line.strip_prefix(&prefix));
                    value.map(|n| n.parse::<u32>().unwrap()) == expected
                });
                if matches {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    };
    check(Some(2)).await;
    alice.close().await;
    check(None).await;
}

#[tokio::test]
async fn following_respects_silence_and_stops_distant_audio_on_abort() {
    use pb::client_to_server_message::Message as M;

    async fn joined(inbox: &mut Inbox) -> String {
        inbox
            .expect(WAIT, |m| match m {
                Incoming::Top(Top::JoinSpaceRequestMessage(r)) => Some(r.space_name.clone()),
                _ => None,
            })
            .await
            .unwrap()
    }

    async fn left(inbox: &mut Inbox, name: &str) {
        inbox
            .expect(WAIT, |m| {
                matches!(m, Incoming::Top(Top::LeaveSpaceRequestMessage(r)) if r.space_name == name).then_some(())
            })
            .await
            .unwrap();
    }

    let server = start().await;
    let room = "http://play.test/follow-silent";
    let (mut alice, mut a) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut b) = bot(&server, room, "Bob", 130, 100).await;
    let leader = alice.user_id;
    let follower = bob.user_id;
    let original = joined(&mut a).await;
    assert_eq!(joined(&mut b).await, original);
    alice.send(M::FollowRequestMessage(pb::FollowRequestMessage { leader, force_follow: false })).await.unwrap();
    let recipients = |m: &Incoming| match m {
        Incoming::Top(Top::FollowRequestSentMessage(sent)) => Some(sent.user_ids.clone()),
        _ => None,
    };
    assert_eq!(a.expect(WAIT, recipients).await.unwrap(), [follower]);
    b.expect(WAIT, |m| matches!(m, Incoming::Top(Top::FollowRequestMessage(r)) if r.leader == leader).then_some(()))
        .await
        .unwrap();
    bob.send(M::FollowConfirmationMessage(pb::FollowConfirmationMessage { leader, follower })).await.unwrap();
    a.expect(WAIT, |m| {
        matches!(m, Incoming::Top(Top::FollowConfirmationMessage(r)) if r.follower == follower).then_some(())
    })
    .await
    .unwrap();

    let availability = |status: pb::AvailabilityStatus| {
        M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            availability_status: status as i32,
            ..Default::default()
        })
    };
    bob.send(availability(pb::AvailabilityStatus::Silent)).await.unwrap();
    left(&mut a, &original).await;
    left(&mut b, &original).await;
    bob.send(availability(pb::AvailabilityStatus::Online)).await.unwrap();
    let resumed = joined(&mut a).await;
    assert_eq!(joined(&mut b).await, resumed);
    bob.move_to(300, 100, false, SCREEN).await.unwrap();
    a.expect(WAIT, |m| match m {
        Incoming::Sub(Sub::UserMovedMessage(u)) if u.user_id == follower && u.position.as_ref()?.x == 300 => Some(()),
        _ => None,
    })
    .await
    .unwrap();
    alice.send(M::FollowAbortMessage(pb::FollowAbortMessage { leader, follower })).await.unwrap();
    left(&mut a, &resumed).await;
    left(&mut b, &resumed).await;
    alice.close().await;
    bob.close().await;
}

#[tokio::test]
async fn a_departing_leader_ends_distant_audio_for_both_remaining_clients() {
    use pb::client_to_server_message::Message as M;
    let server = start().await;
    let room = "http://play.test/follow-departure";
    let (alice, mut a) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut b) = bot(&server, room, "Bob", 130, 100).await;
    let (_carol, mut c) = bot(&server, room, "Carol", 120, 100).await;
    let joined = |m: &Incoming| match m {
        Incoming::Top(Top::JoinSpaceRequestMessage(r)) => Some(r.space_name.clone()),
        _ => None,
    };
    let space = b.expect(WAIT, joined).await.unwrap();
    assert_eq!(c.expect(WAIT, joined).await.unwrap(), space);
    let (leader, follower) = (alice.user_id, bob.user_id);
    bob.send(M::FollowConfirmationMessage(pb::FollowConfirmationMessage { leader, follower })).await.unwrap();
    a.expect(WAIT, |m| {
        matches!(m, Incoming::Top(Top::FollowConfirmationMessage(r)) if r.follower == follower).then_some(())
    })
    .await
    .unwrap();
    bob.move_to(500, 100, false, SCREEN).await.unwrap();
    c.expect(WAIT, |m| match m {
        Incoming::Sub(Sub::UserMovedMessage(u)) if u.user_id == follower && u.position.as_ref()?.x == 500 => Some(()),
        _ => None,
    })
    .await
    .unwrap();
    let left = |m: &Incoming| {
        matches!(m, Incoming::Top(Top::LeaveSpaceRequestMessage(r)) if r.space_name == space).then_some(())
    };
    assert!(!c.seen().iter().any(|m| left(m).is_some()));
    alice.close().await;
    b.expect(WAIT, |m| matches!(m, Incoming::Top(Top::FollowAbortMessage(r)) if r.leader == leader).then_some(()))
        .await
        .unwrap();
    for inbox in [&mut b, &mut c] {
        inbox.expect(WAIT, left).await.unwrap();
    }
}

#[tokio::test]
async fn file_offers_use_the_senders_name_and_avatar() {
    use pb::private_space_event::Event::ProximityFileTransferOffer;
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/offers.json";
    let (mut alice, mut a) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut b) = bot(&server, room, "Bob", 200, 100).await;
    for (client, inbox) in [(&mut alice, &mut a), (&mut bob, &mut b)] {
        let id = client.join_space("hall", &[]).await.unwrap();
        inbox.expect(WAIT, answer_to(id)).await.unwrap();
    }
    let mut offer = pb::ProximityFileTransferOfferMessage {
        transfer_id: "transfer".into(),
        file_name: "photo.jpg".into(),
        mime_type: "image/jpeg".into(),
        size: 238,
        name: Some("Other".into()),
        character_textures: vec![pb::CharacterTextureMessage { id: "other".into(), url: "other.png".into() }],
    };
    alice
        .send(pb::client_to_server_message::Message::PrivateEvent(pb::PrivateEventFrontToPusher {
            space_name: "hall".into(),
            receiver_user_id: bob.space_user_id(),
            space_event: Some(pb::PrivateSpaceEvent { event: Some(ProximityFileTransferOffer(offer.clone())) }),
        }))
        .await
        .unwrap();
    let (sender, received) = b
        .expect(WAIT, |m| match private_event(m) {
            Some((sender, ProximityFileTransferOffer(offer))) => Some((sender.clone(), offer.clone())),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(sender.name, "Alice");
    offer.name = Some(sender.name);
    offer.character_textures = sender.character_textures;
    assert_eq!(received, offer);
}

/// The server alone decides on the transport and the user lists. Members only exchange what the front emits
/// (emitPrivateMessage and emitPrivateEvent).
#[tokio::test]
async fn members_relay_only_the_private_events_a_front_emits() {
    use pb::private_space_event::Event as P;
    let server = start().await;
    let room = "http://play.test/_/global/maps.test/private-events.json";
    let (mut alice, mut a) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut b) = bot(&server, room, "Bob", 200, 100).await;
    for (client, inbox) in [(&mut alice, &mut a), (&mut bob, &mut b)] {
        let id = client.join_space("hall", &[]).await.unwrap();
        inbox.expect(WAIT, answer_to(id)).await.unwrap();
    }
    let strategy = || "LIVEKIT".to_owned();
    let signal = pb::WebRtcSignal { signal: "{}".into(), connection_id: "c1".into() };
    let server_only = [
        P::WebRtcStartMessage(pb::WebRtcStartMessage {
            user_id: "u".into(),
            initiator: true,
            connection_id: "c".into(),
        }),
        P::WebRtcDisconnectMessage(pb::WebRtcDisconnectMessage { user_id: "u".into() }),
        P::CommunicationStrategyMessage(pb::CommunicationStrategyMessage { strategy: strategy() }),
        P::SwitchMessage(pb::SwitchMessage { strategy: strategy() }),
        P::FinalizeSwitchMessage(pb::FinalizeSwitchMessage { strategy: strategy() }),
        P::LivekitInvitationMessage(pb::LivekitInvitationMessage {
            token: "t".into(),
            server_url: "wss://media.invalid".into(),
        }),
        P::LivekitDisconnectMessage(pb::LivekitDisconnectMessage {}),
        P::AddSpaceUserMessage(pb::AddSpaceUserMessage::default()),
        P::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage::default()),
        P::RemoveSpaceUserMessage(pb::RemoveSpaceUserMessage::default()),
        P::MeetingConnectionRestartMessage(pb::MeetingConnectionRestartMessage::default()),
        P::RecordingUnexpectedlyStoppedMessage(pb::RecordingUnexpectedlyStoppedPrivateMessage {}),
    ];
    let from_members = [
        P::WebRtcSignal(signal.clone()),
        P::WebRtcScreenSharingSignal(signal),
        P::MuteAudio(pb::MuteAudioPrivateMessage { force: false }),
        P::MuteVideo(pb::MuteVideoPrivateMessage { force: false }),
        P::BlockUserMessage(pb::BlockUserMessage {}),
        P::UnblockUserMessage(pb::UnblockUserMessage {}),
        P::ProximityFileTransferSignal(pb::ProximityFileTransferSignalMessage {
            transfer_id: "t".into(),
            connection_id: "c".into(),
            signal: "{}".into(),
        }),
        P::ProximityFileTransferDecline(pb::ProximityFileTransferDeclineMessage { transfer_id: "t".into() }),
    ];
    for event in server_only.iter().chain(&from_members) {
        alice
            .send(pb::client_to_server_message::Message::PrivateEvent(pb::PrivateEventFrontToPusher {
                space_name: "hall".into(),
                receiver_user_id: bob.space_user_id(),
                space_event: Some(pb::PrivateSpaceEvent { event: Some(event.clone()) }),
            }))
            .await
            .unwrap();
    }
    let mut received = Vec::new();
    b.expect(WAIT, |m| {
        received.extend(private_event(m).map(|(sender, event)| (sender.name.clone(), event.clone())));
        (received.len() == from_members.len()).then_some(())
    })
    .await
    .unwrap();
    assert_eq!(received, from_members.map(|event| ("Alice".to_owned(), event)));
}

#[tokio::test]
async fn rejected_join_does_not_keep_an_empty_space_alive() {
    use pb::{answer_message::Answer, query_message::Query as Q};

    let server = start().await;
    let room = "http://play.test/_/global/maps.test/space-lease.json";
    let (mut alice, mut alice_inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut bob_inbox) = bot(&server, room, "Bob", 300, 100).await;
    let (mut carol, mut carol_inbox) = bot(&server, room, "Carol", 500, 100).await;
    let streaming = || {
        Q::JoinSpaceQuery(pb::JoinSpaceQuery { space_name: "hall".into(), filter_type: 1, properties_to_sync: vec![] })
    };

    let joined = alice.join_space("hall", &[]).await.unwrap();
    assert!(matches!(alice_inbox.expect(WAIT, answer_to(joined)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    let rejected = bob.query(streaming()).await.unwrap();
    assert!(matches!(bob_inbox.expect(WAIT, answer_to(rejected)).await.unwrap(), Answer::Error(_)));

    // Bob stays connected. Alice was the only member, so Carol can now choose a different filter.
    let left = alice.query(Q::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "hall".into() })).await.unwrap();
    assert!(matches!(alice_inbox.expect(WAIT, answer_to(left)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
    let fresh = carol.query(streaming()).await.unwrap();
    let answer = carol_inbox.expect(WAIT, answer_to(fresh)).await.unwrap();
    assert!(matches!(answer, Answer::JoinSpaceAnswer(_)), "{answer:?}");
    bob.close().await;
}

#[tokio::test]
async fn only_the_current_join_can_abort_space_membership() {
    use pb::{answer_message::Answer, query_message::Query as Q};
    let server = start().await;
    let (mut client, mut inbox) =
        bot(&server, "http://play.test/_/global/maps.test/rejoin.json", "Alice", 100, 100).await;
    let first = client.join_space("hall", &[]).await.unwrap();
    inbox.expect(WAIT, answer_to(first)).await.unwrap();
    let leave = client.query(Q::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: "hall".into() })).await.unwrap();
    inbox.expect(WAIT, answer_to(leave)).await.unwrap();
    let current = client.join_space("hall", &[]).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(current)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    let duplicate = client.join_space("hall", &[]).await.unwrap();
    assert!(matches!(inbox.expect(WAIT, answer_to(duplicate)).await.unwrap(), Answer::Error(_)));
    for id in [first, duplicate, current] {
        client
            .send(pb::client_to_server_message::Message::AbortQueryMessage(pb::AbortQueryMessage { id }))
            .await
            .unwrap();
        let probe = client
            .query(state_query(
                "hall",
                pb::space_state_query::Query::RaiseHand(pb::RaiseHandQuery { raised: id == first }),
            ))
            .await
            .unwrap();
        let answer = inbox.expect(WAIT, answer_to(probe)).await.unwrap();
        assert_eq!(matches!(answer, Answer::SpaceStateAnswer(_)), id != current, "abort {id}: {answer:?}");
    }
}

#[tokio::test]
async fn broadcast_resubscription_announces_the_strategy_before_webrtc() {
    use pb::client_to_server_message::Message as M;
    use pb::private_space_event::Event;
    let endpoint = start().await;
    let (mut speaker, mut events) = bot(&endpoint, "http://play.test/stage", "Speaker", 100, 100).await;
    let (mut viewer, mut inbox) = bot(&endpoint, "http://play.test/stage", "Viewer", 300, 100).await;
    let name = "concert";
    let join = || {
        pb::query_message::Query::JoinSpaceQuery(pb::JoinSpaceQuery {
            space_name: name.into(),
            filter_type: pb::FilterType::LiveStreamingUsers as i32,
            properties_to_sync: vec!["cameraState".into(), "megaphoneState".into()],
        })
    };
    let id = speaker.query(join()).await.unwrap();
    events.expect(WAIT, answer_to(id)).await.unwrap();
    speaker
        .send(M::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
            space_name: name.into(),
            user: Some(pb::SpaceUser { megaphone_state: true, ..Default::default() }),
            update_mask: Some(prost_types::FieldMask { paths: vec!["megaphoneState".into()] }),
        }))
        .await
        .unwrap();
    events
        .expect(WAIT, |m| matches!(private_event(m), Some((_, Event::SwitchMessage(_)))).then_some(()))
        .await
        .unwrap();
    let id = viewer.query(join()).await.unwrap();
    inbox.expect(WAIT, answer_to(id)).await.unwrap();
    for round in 1..=2 {
        inbox.clear();
        viewer.watch_space(name).await.unwrap();
        viewer.watch_space(name).await.unwrap();
        viewer
            .send(M::UpdateSpaceMetadataMessage(pb::UpdateSpaceMetadataMessage {
                space_name: name.into(),
                metadata: serde_json::json!({"round":round}).to_string(),
            }))
            .await
            .unwrap();
        inbox
            .expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::UpdateSpaceMetadataMessage(_))).then_some(()))
            .await
            .unwrap();
        let signals: Vec<_> = inbox
            .seen()
            .iter()
            .filter_map(|m| match private_event(m)? {
                (_, Event::SwitchMessage(strategy)) => Some(strategy.strategy.as_str()),
                (_, Event::WebRtcStartMessage(_)) => Some("start"),
                _ => None,
            })
            .collect();
        assert_eq!(signals, ["WEBRTC", "start"]);
        viewer
            .send(M::RemoveSpaceFilterMessage(pb::RemoveSpaceFilterMessage {
                space_filter_message: Some(pb::SpaceFilterMessage { space_name: name.into() }),
            }))
            .await
            .unwrap();
    }
}
