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
        room_url: "http://play.test/area".into(),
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
    let port: u16 = std::env::var("WA_TEST_SYNAPSE_PORT").unwrap().parse().unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("MATRIX_DOMAIN", "matrix.test"),
        ("MATRIX_API_URI", &base),
        ("MATRIX_ADMIN_USER", "admin"),
        ("MATRIX_ADMIN_PASSWORD", "area-fixture"),
    ])
    .await;
    let matrix = state.matrix.unwrap();
    let room = matrix.create_room_for_area().await.unwrap();
    let barrier = matrix.create_room_for_area().await.unwrap();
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
    let mut second = tab(&server, false).await;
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
    first
        .0
        .send(Message::LeaveChatRoomAreaMessage(pb::LeaveChatRoomAreaMessage { room_id: room.clone() }))
        .await
        .unwrap();
    // This answer travels through the same queue as the preceding leave.
    enter(&mut first, &barrier).await;
    assert!(joined().await, "the first exit removed the second tab");
    assert_eq!(power().await, 0, "the remaining tab is not a moderator");
    second.0.close().await;
    tokio::time::timeout(WAIT, async {
        while joined().await {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    first.0.close().await;
    matrix.delete_room(&room).await.unwrap();
    matrix.delete_room(&barrier).await.unwrap();
}
