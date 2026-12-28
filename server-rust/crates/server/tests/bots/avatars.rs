use crate::harness::*;
use std::time::Duration;
use wa_bot::{Incoming, Sub, Top};
use wa_proto::messages as pb;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn avatar_resolution_updates_zone_and_space_snapshots_and_filters_client_masks() {
    use pb::client_to_server_message::Message as M;

    let (server, woka_queries) = start_with_avatar_admin().await;
    let room = "http://play.test/avatar-slice";
    let guest: serde_json::Value = reqwest::Client::new()
        .post(format!("{server}/anonymLogin"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let guest_id = guest["userUuid"].as_str().unwrap();
    let token = guest["authToken"].as_str().unwrap().to_owned();
    let (mut alice, mut alice_inbox) = bot_with_ids(&server, room, "Alice", 100, 100, token, "alice", "guest").await;
    let (mut bob, mut bob_inbox) = bot(&server, room, "Bob", 200, 100).await;
    let alice_id = alice.user_id;
    let alice_space_user_id = alice.space_user_id();
    let space = "avatar-space";

    let alice_join = alice.join_space(space, &["cameraState", "showVoiceIndicator"]).await.unwrap();
    alice_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Top(Top::AnswerMessage(answer))
                if answer.id == alice_join
                    && matches!(answer.answer.as_ref(), Some(pb::answer_message::Answer::JoinSpaceAnswer(_))))
            .then_some(())
        })
        .await
        .unwrap();
    alice.watch_space(space).await.unwrap();
    let bob_join = bob.join_space(space, &["cameraState", "showVoiceIndicator"]).await.unwrap();
    bob_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Top(Top::AnswerMessage(answer))
                if answer.id == bob_join
                    && matches!(answer.answer.as_ref(), Some(pb::answer_message::Answer::JoinSpaceAnswer(_))))
            .then_some(())
        })
        .await
        .unwrap();
    bob.watch_space(space).await.unwrap();

    let request = serde_json::json!({"requestId": "avatar-ok", "textureIds": ["body", "shared"]}).to_string();
    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "workadventure.avatar".into(),
                value: request,
                public: true,
                persist: true,
                scope: pb::set_player_variable_message::Scope::World as i32,
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();

    let ack = alice_inbox
        .expect(WAIT, |message| {
            player_details_variable(message, "workadventure.avatar.ack").filter(|value| {
                serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v["requestId"] == "avatar-ok")
            })
        })
        .await
        .unwrap();
    let expected = serde_json::json!([
        {"id": "body", "url": "/body.png"},
        {"id": "shared", "url": "/first-shared.png"}
    ]);
    let ack: serde_json::Value = serde_json::from_str(&ack).unwrap();
    assert_eq!(ack["requestId"], "avatar-ok");
    assert_eq!(ack["textures"], expected);

    let public_variable = bob_inbox
        .expect(WAIT, |message| player_details_variable_message(message, "workadventure.avatar"))
        .await
        .unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&public_variable.value).unwrap(), expected);
    assert!(public_variable.public);
    assert!(!public_variable.persist);
    assert_eq!(public_variable.scope, pb::set_player_variable_message::Scope::Room as i32);
    let snapshot = bob_inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::UserJoinedMessage(user))
                if user.user_id == alice_id
                    && user.character_textures.iter().map(|texture| texture.id.as_str()).collect::<Vec<_>>()
                        == ["body", "shared"] =>
            {
                Some(user.clone())
            }
            _ => None,
        })
        .await
        .unwrap();
    assert!(snapshot.variables.iter().any(|(name, _)| name == "workadventure.avatar"));
    let texture_update = bob_inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::UpdateSpaceUserMessage(update))
                if update.space_name == space
                    && update.update_mask.as_ref().is_some_and(|mask| mask.paths == ["characterTextures"]) =>
            {
                update.user.clone()
            }
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(texture_update.space_user_id, alice_space_user_id);
    assert_eq!(
        texture_update.character_textures.iter().map(|texture| texture.id.as_str()).collect::<Vec<_>>(),
        ["body", "shared"]
    );

    let later_space = "space-joined-after-avatar";
    let alice_join = alice.join_space(later_space, &[]).await.unwrap();
    alice_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Top(Top::AnswerMessage(answer))
                if answer.id == alice_join
                    && matches!(answer.answer.as_ref(), Some(pb::answer_message::Answer::JoinSpaceAnswer(_))))
            .then_some(())
        })
        .await
        .unwrap();
    alice.watch_space(later_space).await.unwrap();
    let bob_join = bob.join_space(later_space, &[]).await.unwrap();
    bob_inbox
        .expect(WAIT, |message| {
            matches!(message, Incoming::Top(Top::AnswerMessage(answer))
                if answer.id == bob_join
                    && matches!(answer.answer.as_ref(), Some(pb::answer_message::Answer::JoinSpaceAnswer(_))))
            .then_some(())
        })
        .await
        .unwrap();
    bob.watch_space(later_space).await.unwrap();
    let later_users = bob_inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::InitSpaceUsersMessage(update)) if update.space_name == later_space => {
                Some(update.users.clone())
            }
            _ => None,
        })
        .await
        .unwrap();
    let alice_later = later_users.iter().find(|user| user.space_user_id == alice_space_user_id).unwrap();
    assert_eq!(
        alice_later.character_textures.iter().map(|texture| texture.id.as_str()).collect::<Vec<_>>(),
        ["body", "shared"]
    );

    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            show_voice_indicator: Some(true),
            ..Default::default()
        }))
        .await
        .unwrap();
    let voice = bob_inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::UpdateSpaceUserMessage(update))
                if update.space_name == space
                    && update.update_mask.as_ref().is_some_and(|mask| mask.paths == ["showVoiceIndicator"]) =>
            {
                update.user.clone()
            }
            _ => None,
        })
        .await
        .unwrap();
    assert!(voice.show_voice_indicator);
    assert_eq!(voice.space_user_id, alice_space_user_id);

    alice
        .send(M::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
            space_name: space.into(),
            user: Some(pb::SpaceUser {
                space_user_id: "forged-id".into(),
                name: "forged name".into(),
                camera_state: true,
                availability_status: 3,
                character_textures: vec![pb::CharacterTextureMessage { id: "forged".into(), url: "/forged".into() }],
                ..Default::default()
            }),
            update_mask: Some(prost_types::FieldMask {
                paths: ["cameraState", "availabilityStatus", "characterTextures", "name", "unknownField"]
                    .map(str::to_owned)
                    .to_vec(),
            }),
        }))
        .await
        .unwrap();
    let masked = bob_inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::UpdateSpaceUserMessage(update))
                if update.space_name == space
                    && update.update_mask.as_ref().is_some_and(|mask| mask.paths == ["cameraState"]) =>
            {
                update.user.clone()
            }
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(masked.space_user_id, alice_space_user_id);
    assert!(masked.camera_state);
    assert!(masked.name.is_empty());
    assert_eq!(masked.availability_status, 0);
    assert!(masked.character_textures.is_empty());

    bob_inbox.clear();
    alice
        .send(M::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
            space_name: space.into(),
            user: Some(pb::SpaceUser { camera_state: false, ..Default::default() }),
            update_mask: None,
        }))
        .await
        .unwrap();
    assert!(
        bob_inbox
            .expect(Duration::from_millis(100), |message| match message {
                Incoming::Sub(Sub::UpdateSpaceUserMessage(update)) if update.space_name == space => Some(()),
                _ => None,
            })
            .await
            .is_err()
    );

    alice
        .send(M::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
            space_name: space.into(),
            user: None,
            update_mask: Some(prost_types::FieldMask { paths: vec!["cameraState".into()] }),
        }))
        .await
        .unwrap();
    assert!(
        bob_inbox
            .expect(Duration::from_millis(100), |message| match message {
                Incoming::Sub(Sub::UpdateSpaceUserMessage(update)) if update.space_name == space => Some(()),
                _ => None,
            })
            .await
            .is_err()
    );

    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            chat_id: Some("ordinary-details-survive".into()),
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "workadventure.avatar".into(),
                value: serde_json::json!({"requestId": "bad-list", "textureIds": []}).to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();
    let rejected = alice_inbox
        .expect(WAIT, |message| {
            player_details_variable(message, "workadventure.avatar.ack").filter(|value| {
                serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v["requestId"] == "bad-list")
            })
        })
        .await
        .unwrap();
    let rejected: serde_json::Value = serde_json::from_str(&rejected).unwrap();
    assert_eq!(rejected, serde_json::json!({"requestId": "bad-list"}));
    bob_inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(update))
                if update.details.as_ref().and_then(|details| details.chat_id.as_deref())
                    == Some("ordinary-details-survive") =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(woka_queries.lock().len(), 1, "invalid texture arrays must not query the catalog");
    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "workadventure.avatar".into(),
                value: serde_json::json!({"requestId": "unknown-id", "textureIds": ["not-in-catalog"]}).to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();
    let unknown = alice_inbox
        .expect(WAIT, |message| {
            player_details_variable(message, "workadventure.avatar.ack").filter(|value| {
                serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v["requestId"] == "unknown-id")
            })
        })
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&unknown).unwrap(),
        serde_json::json!({"requestId": "unknown-id"})
    );
    {
        let queries = woka_queries.lock();
        assert_eq!(queries.len(), 2);
        assert!(queries[0].contains("roomUrl=http%3A%2F%2Fplay.test%2Favatar-slice"), "{}", queries[0]);
        assert_ne!(guest_id, "avatar-user-1");
        assert!(queries.iter().all(|query| query.contains(&format!("uuid={guest_id}"))));
    }
    assert!(
        bob_inbox.seen().iter().all(|message| player_details_variable(message, "workadventure.avatar.ack").is_none())
    );

    alice.close().await;
    bob.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_avatar_request_rejects_the_old_lookup_and_ignores_its_late_result() {
    use pb::client_to_server_message::Message as M;

    let (server, gate, started, calls) = start_with_gated_avatar_admin().await;
    let room = "http://play.test/avatar-stale";
    let (mut alice, mut alice_inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (bob, mut bob_inbox) = bot(&server, room, "Bob", 200, 100).await;
    let alice_id = alice.user_id;

    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "workadventure.avatar".into(),
                value: serde_json::json!({"requestId": "old", "textureIds": ["body"]}).to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();
    started.notified().await;
    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "workadventure.avatar".into(),
                value: serde_json::json!({"requestId": "new", "textureIds": ["eyes"]}).to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();

    let old_ack = alice_inbox
        .expect(WAIT, |message| {
            player_details_variable(message, "workadventure.avatar.ack")
                .filter(|value| serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v["requestId"] == "old"))
        })
        .await
        .unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&old_ack).unwrap(), serde_json::json!({"requestId": "old"}));
    let new_ack = alice_inbox
        .expect(WAIT, |message| {
            player_details_variable(message, "workadventure.avatar.ack")
                .filter(|value| serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v["requestId"] == "new"))
        })
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&new_ack).unwrap(),
        serde_json::json!({"requestId": "new", "textures": [{"id": "eyes", "url": "/eyes.png"}]})
    );
    bob_inbox
        .expect(WAIT, |message| match message {
            Incoming::Sub(Sub::UserJoinedMessage(user))
                if user.user_id == alice_id
                    && user.character_textures.iter().map(|texture| texture.id.as_str()).collect::<Vec<_>>()
                        == ["eyes"] =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();

    gate.add_permits(1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(
        bob_inbox
            .expect(Duration::from_millis(100), |message| match message {
                Incoming::Sub(Sub::UserJoinedMessage(user))
                    if user.user_id == alice_id
                        && user.character_textures.iter().any(|texture| texture.id == "body") =>
                {
                    Some(())
                }
                _ => None,
            })
            .await
            .is_err()
    );
    alice.close().await;
    bob.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn avatar_catalog_lookup_times_out_and_rejects_without_changing_textures() {
    use pb::client_to_server_message::Message as M;

    let (server, gate, started, calls) = start_with_gated_avatar_admin().await;
    let room = "http://play.test/avatar-timeout";
    let (mut alice, mut alice_inbox) = bot(&server, room, "Alice", 100, 100).await;
    let (bob, mut bob_inbox) = bot(&server, room, "Bob", 200, 100).await;
    let alice_id = alice.user_id;
    let sent_at = tokio::time::Instant::now();
    alice
        .send(M::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "workadventure.avatar".into(),
                value: serde_json::json!({"requestId": "slow", "textureIds": ["body"]}).to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();
    started.notified().await;

    let ack = alice_inbox
        .expect(Duration::from_secs(12), |message| {
            player_details_variable(message, "workadventure.avatar.ack").filter(|value| {
                serde_json::from_str::<serde_json::Value>(value).is_ok_and(|v| v["requestId"] == "slow")
            })
        })
        .await
        .unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&ack).unwrap(), serde_json::json!({"requestId": "slow"}));
    assert!(sent_at.elapsed() >= Duration::from_secs(7));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    gate.add_permits(1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        bob_inbox
            .expect(Duration::from_millis(100), |message| match message {
                Incoming::Sub(Sub::UserJoinedMessage(user))
                    if user.user_id == alice_id
                        && user.character_textures.iter().any(|texture| texture.id == "body") =>
                {
                    Some(())
                }
                _ => None,
            })
            .await
            .is_err()
    );
    alice.close().await;
    bob.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prejoin_avatar_requests_are_rejected_before_catalog_lookup() {
    use futures_util::{SinkExt, StreamExt};
    use prost::Message as _;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;

    let (server, woka_queries) = start_with_avatar_admin().await;
    let token: serde_json::Value =
        reqwest::Client::new().post(format!("{server}/anonymLogin")).send().await.unwrap().json().await.unwrap();
    let mut query = form_urlencoded::Serializer::new(String::new());
    query
        .append_pair("roomId", "http://play.test/prejoin-avatar")
        .append_pair("characterTextureIds", "male1")
        .append_pair("version", "dev")
        .append_pair("chatID", "")
        .append_pair("roomName", "")
        .append_pair("cameraState", "false")
        .append_pair("microphoneState", "false")
        .append_pair("tabId", "prejoin-tab")
        .append_pair("connectionId", "prejoin-connection");
    let url = format!("{}/ws/room?{}", server.replacen("http", "ws", 1), query.finish());
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", HeaderValue::from_str(token["authToken"].as_str().unwrap()).unwrap());
    let (mut socket, _) = connect_async(request).await.unwrap();
    let WsMessage::Binary(bytes) = tokio::time::timeout(WAIT, socket.next()).await.unwrap().unwrap().unwrap() else {
        panic!("the server must send RoomConnected before any join request");
    };
    let connected = pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap();
    assert!(matches!(connected.message.and_then(|message| message.message), Some(Top::RoomConnectedMessage(_))));

    let request = pb::FrontToPusherWebSocketMessage {
        nonce: 1,
        message: Some(pb::ClientToServerMessage {
            message: Some(pb::client_to_server_message::Message::SetPlayerDetailsMessage(
                pb::SetPlayerDetailsMessage {
                    set_variable: Some(pb::SetPlayerVariableMessage {
                        name: "workadventure.avatar".into(),
                        value: serde_json::json!({"requestId": "prejoin", "textureIds": ["body"]}).to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )),
        }),
    };
    socket.send(WsMessage::Binary(request.encode_to_vec().into())).await.unwrap();

    let mut ack = None;
    let deadline = tokio::time::Instant::now() + WAIT;
    while ack.is_none() {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        let WsMessage::Binary(bytes) = tokio::time::timeout(left, socket.next()).await.unwrap().unwrap().unwrap()
        else {
            continue;
        };
        let frame = pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap();
        if let Some(Top::BatchMessage(batch)) = frame.message.and_then(|message| message.message) {
            for entry in batch.payload {
                if let Some(message) = entry.message {
                    let incoming = Incoming::Sub(message);
                    ack = player_details_variable(&incoming, "workadventure.avatar.ack");
                }
                if ack.is_some() {
                    break;
                }
            }
        }
    }
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&ack.unwrap()).unwrap(),
        serde_json::json!({"requestId": "prejoin"})
    );
    assert!(woka_queries.lock().is_empty(), "prejoin requests must not query the catalog");
    socket.close(None).await.unwrap();
}

#[tokio::test]
async fn live_avatar_changes_use_the_same_account_as_the_catalog() {
    use wa_server::jwt::{Claims, create};
    let (server, queries) = start_with_avatar_admin().await;
    let room = "http://play.test/avatar-account";
    let token = create(
        "test",
        Claims { identifier: "alice@example.test".into(), access_token: Some("fixture".into()), ..Default::default() },
    );
    let list: serde_json::Value = reqwest::Client::new()
        .get(format!("{server}/woka/list"))
        .header("authorization", &token)
        .query(&[("roomUrl", room)])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["body"]["collections"][0]["textures"][0]["id"], "body");
    let (mut alice, _inbox) = bot_with_ids(&server, room, "Alice", 100, 100, token, "tab", "conn").await;
    let (_bob, mut observer) = bot(&server, room, "Bob", 200, 100).await;
    alice
        .send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "workadventure.avatar".into(),
                value: serde_json::json!({"requestId":"account", "textureIds":["body"]}).to_string(),
                public: true,
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();
    let value = observer.expect(WAIT, |m| player_details_variable(m, "workadventure.avatar")).await.unwrap();
    assert!(value.contains("/body.png"));
    let queries = queries.lock();
    assert_eq!(queries.len(), 2);
    assert!(queries[0].contains("uuid=alice%40example.test"));
    assert_eq!(queries[1], queries[0]);
}
