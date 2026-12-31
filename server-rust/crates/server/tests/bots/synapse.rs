//! Matrix membership belongs to the account, while area events come from individual tabs.
use crate::harness::{SCREEN, WAIT, answer_to, start_state};
use serde_json::{Value, json};
use wa_bot::{Bot, Inbox, Options};
use wa_proto::messages::{self as pb, client_to_server_message::Message};
use wa_server::jwt::{Claims, create};

const ALICE: &str = "@alice:matrix.test";

async fn tab(server: &str, admin: bool) -> (Bot, Inbox) {
    let claims =
        Claims { identifier: "alice@test".into(), tags: admin.then(|| vec!["admin".into()]), ..Default::default() };
    let options = Options {
        server: server.into(),
        room_url: "http://play.test/~/area.wam".into(),
        name: "Alice".into(),
        x: 100,
        y: 100,
        viewport: SCREEN,
        availability: 1,
        token: Some(create("test", claims)),
        tab_id: None,
        connection_id: None,
    };
    let (bot, stream) = Bot::connect_with_chat_id(options, ALICE).await.unwrap();
    (bot, Inbox::spawn(stream))
}

async fn enter((bot, inbox): &mut (Bot, Inbox), room: &str) {
    let query = bot
        .query(pb::query_message::Query::EnterChatRoomAreaQuery(pb::EnterChatRoomAreaQuery { room_id: room.into() }))
        .await
        .unwrap();
    let answer = inbox.expect(WAIT, answer_to(query)).await.unwrap();
    assert!(matches!(answer, pb::answer_message::Answer::EnterChatRoomAreaAnswer(_)), "{answer:?}");
}

#[tokio::test]
#[ignore = "requires disposable Synapse accounts from tools/check-services.sh"]
async fn synapse_keeps_the_other_tab_until_its_last_area_exit() {
    exercise_membership(Deployment::Local).await;
}

#[tokio::test]
#[ignore = "requires disposable Redis and Synapse from tools/check-services.sh"]
async fn synapse_keeps_tabs_on_other_replicas_until_the_final_exit() {
    exercise_membership(Deployment::Replicated).await;
}

#[tokio::test]
#[ignore = "requires disposable Redis and Synapse from tools/check-services.sh"]
async fn synapse_recovers_expired_visits_without_new_area_events() {
    exercise_membership(Deployment::Expired).await;
}

enum Deployment {
    Local,
    Replicated,
    Expired,
}

// Advance only the fixture visits instead of waiting for their 90-second lifetime.
async fn expire(room: &str, moderator: bool) {
    use redis::AsyncCommands;
    let port = std::env::var("WA_TEST_REDIS_PORT").unwrap();
    let client = redis::Client::open(format!("redis://127.0.0.1:{port}")).unwrap();
    let mut redis = client.get_connection_manager().await.unwrap();
    let prefix = "wa:matrix:v1:{matrix.test}";
    // Synapse can expose restored power before the sweeper commits its Redis snapshot.
    let lock = format!("{prefix}:lock:{room}");
    let owner = uuid::Uuid::new_v4().to_string();
    tokio::time::timeout(WAIT, async {
        while !wa_server::redis_store::try_acquire_lease(&mut redis, &lock, &owner, 30).await.unwrap() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("Matrix cleanup did not release the room lease");
    let key = format!("{prefix}:room:{room}");
    let raw: String = redis.get(&key).await.unwrap();
    let mut state: Value = serde_json::from_str(&raw).unwrap();
    let tabs = state[ALICE]["tabs"].as_object_mut().unwrap();
    assert_eq!(tabs.len(), if moderator { 2 } else { 1 });
    let tab = tabs.values_mut().find(|tab| tab["moderator"] == moderator).unwrap();
    tab["until"] = json!(0);
    redis::pipe()
        .atomic()
        .set(&key, state.to_string())
        .ignore()
        .zadd(format!("{prefix}:due"), room, 0)
        .ignore()
        .query_async::<()>(&mut redis)
        .await
        .unwrap();
    wa_server::redis_store::delete_if_value(&mut redis, &lock, &owner).await;
}

// Optional peer running play/tests/pusher/SharedMatrixAreas.test.ts on the same disposable Redis.
async fn typescript_tab(channel: &str, room: &str, action: &str) {
    use redis::AsyncCommands;
    let port = std::env::var("WA_TEST_REDIS_PORT").unwrap();
    let client = redis::Client::open(format!("redis://127.0.0.1:{port}")).unwrap();
    let mut redis = client.get_multiplexed_async_connection().await.unwrap();
    redis.rpush::<_, _, ()>(channel, json!({ "action": action, "room": room }).to_string()).await.unwrap();
    let reply = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let answer: Option<String> = redis.lpop(format!("{channel}:ack"), None).await.unwrap();
            if let Some(answer) = answer {
                return answer;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("TypeScript peer did not respond");
    assert_eq!(reply, action);
}

async fn exercise_membership(deployment: Deployment) {
    let replicated = !matches!(deployment, Deployment::Local);
    let port: u16 = std::env::var("WA_TEST_SYNAPSE_PORT").unwrap().parse().unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let storage = crate::matrix_areas::storage(&[]);
    let mut settings = vec![
        ("STORAGE_DIRECTORY", storage.to_str().unwrap()),
        ("SECRET_KEY", "test"),
        ("MATRIX_DOMAIN", "matrix.test"),
        ("MATRIX_API_URI", base.as_str()),
        ("MATRIX_ADMIN_USER", "admin"),
        ("MATRIX_ADMIN_PASSWORD", "area-fixture"),
    ];
    let redis_port;
    if replicated {
        redis_port = std::env::var("WA_TEST_REDIS_PORT").unwrap();
        settings.extend([("REDIS_HOST", "127.0.0.1"), ("REDIS_PORT", redis_port.as_str())]);
    }
    let (server, _, state) = start_state(&settings).await;
    let other = if replicated { start_state(&settings).await.0 } else { server.clone() };
    let matrix = state.matrix.unwrap();
    let room = matrix.create_room_for_area().await.unwrap();
    let barrier = matrix.create_room_for_area().await.unwrap();
    let map = crate::matrix_areas::chat_map(&[(&room, &[]), (&barrier, &[])]);
    std::fs::write(storage.join("area.wam"), map).unwrap();
    let client = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let api = format!("{base}/_matrix/client/v3");
    let login: Value = client
        .post(format!("{api}/login"))
        .json(&json!({"type":"m.login.password","user":"alice","password":"area-fixture"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["access_token"].as_str().unwrap();
    let joined = async || {
        let list: Value = client
            .get(format!("{api}/joined_rooms"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        list["joined_rooms"].as_array().unwrap().iter().any(|id| id == &room)
    };
    let power = async || {
        let levels: Value = client
            .get(format!("{api}/rooms/{room}/state/m.room.power_levels"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        levels["users"][ALICE].as_i64().unwrap_or_default()
    };

    let mut first = tab(&server, true).await;
    let mut second = tab(&other, false).await;
    enter(&mut first, &room).await;
    client
        .post(format!("{api}/join/{room}"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(joined().await);
    assert_eq!(power().await, 50);
    enter(&mut second, &room).await;
    if matches!(deployment, Deployment::Expired) {
        expire(&room, true).await;
        tokio::time::timeout(WAIT * 2, async {
            while power().await == 50 {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await
            }
        })
        .await
        .unwrap();
        assert!(joined().await);
        assert_eq!(power().await, 0);
        expire(&room, false).await;
    } else {
        let peer = std::env::var("WA_TEST_MATRIX_PEER").ok().filter(|_| replicated);
        if let Some(channel) = &peer {
            typescript_tab(channel, &room, "enter").await;
        }
        let third = if replicated && peer.is_none() {
            let mut admin = tab(&other, true).await;
            enter(&mut admin, &room).await;
            Some(admin)
        } else {
            None
        };
        let leave = || Message::LeaveChatRoomAreaMessage(pb::LeaveChatRoomAreaMessage { room_id: room.clone() });
        first.0.send(leave()).await.unwrap();
        // This answer travels through the same queue as the preceding leave.
        enter(&mut first, &barrier).await;
        assert!(joined().await, "the first exit removed the second tab");
        if let Some(channel) = &peer {
            assert_eq!(power().await, 50, "TypeScript moderator is still present");
            typescript_tab(channel, &room, "leave").await;
            assert_eq!(power().await, 0, "TypeScript must restore the Rust grant");
            assert!(joined().await);
            typescript_tab(channel, &room, "enter").await;
            assert_eq!(power().await, 50, "TypeScript must grant moderation");
            let mut admin = tab(&other, true).await;
            enter(&mut admin, &room).await;
            typescript_tab(channel, &room, "close").await;
            assert_eq!(power().await, 50, "Rust moderator is still present");
            admin.0.send(leave()).await.unwrap();
            enter(&mut admin, &barrier).await;
            admin.0.close().await;
        }
        if let Some(mut admin) = third {
            assert_eq!(power().await, 50, "another moderator is still present");
            admin.0.send(leave()).await.unwrap();
            enter(&mut admin, &barrier).await;
            admin.0.close().await;
        }
        assert_eq!(power().await, 0, "the remaining tab is not a moderator");
        second.0.close().await;
    }
    tokio::time::timeout(WAIT * 2, async {
        while joined().await {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    first.0.close().await;
    matrix.delete_room(&room).await.unwrap();
    matrix.delete_room(&barrier).await.unwrap();
    std::fs::remove_dir_all(storage).unwrap();
}
