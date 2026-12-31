//! Exercise signaling against an isolated livekit-server --dev on loopback.
#[path = "support/signaling.rs"]
mod signaling;

use livekit_api::services::room::RoomClient;
use wa_server::livekit::{Livekit, room_name};

#[tokio::test]
#[ignore = "requires a disposable LiveKit dev server on WA_TEST_LIVEKIT_PORT"]
async fn livekit_accepts_the_participant_and_preserves_the_room_and_identity() {
    let port: u16 = std::env::var("WA_TEST_LIVEKIT_PORT").unwrap().parse().unwrap();
    let lk = Livekit { host: format!("http://127.0.0.1:{port}"), key: "devkey".into(), secret: "secret".into() };
    let name = format!("{}-{}", uuid::Uuid::new_v4(), "é".repeat(109));
    let room = room_name(&name);
    assert_eq!(room, name);
    assert_eq!(room_name(&format!("{room}é")).len(), 64);
    lk.create_room(&room).await.unwrap();
    lk.create_room(&room).await.unwrap();
    let client = RoomClient::with_api_key(&lk.host, &lk.key, &lk.secret);
    let rooms = || client.list_rooms(vec![room.clone()]);
    assert_eq!(rooms().await.unwrap().len(), 1);

    let token = lk.participant_token(&room, "room_7", "Alice", "u-1");
    let join = signaling::join(&lk.server_url(), &token).await;
    assert_eq!(join.room.unwrap().name, room);
    let participant = join.participant.unwrap();
    assert_eq!(participant.identity, "room_7");
    assert_eq!(participant.name, "Alice");
    let metadata: serde_json::Value = serde_json::from_str(&participant.metadata).unwrap();
    assert_eq!(metadata, serde_json::json!({"userId":"room_7","uuid":"u-1"}));
    lk.delete_room(&room).await.unwrap();
    assert!(rooms().await.unwrap().is_empty());
}
