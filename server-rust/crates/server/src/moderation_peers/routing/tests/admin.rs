use super::*;
use crate::room_actor::RoomCmd;
use futures_util::SinkExt;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
const WAIT: Duration = Duration::from_secs(5);

async fn pair(bans: bool, limit: usize) -> (AppState, AppState, Socket) {
    let config = |pod| {
        let mut cfg = (*app(pod).unwrap().config).clone();
        cfg.raw.insert("ADMIN_SOCKETS_TOKEN".into(), "fixture-admin".into());
        if bans {
            cfg.moderation.as_mut().unwrap().ban_token = crate::moderation_peers::credential("ban-fixture".into());
        }
        cfg
    };
    let mut owner = config("play-1");
    owner.admin_ws_max_backpressure_bytes = limit;
    let owner = AppState::new(owner);
    let peer = serve(crate::moderation_peers::listener(&owner).unwrap().1).await;
    let mut gateway = config("play-0");
    gateway.moderation.as_mut().unwrap().routing.as_mut().unwrap().test_peer = Some(peer);
    let gateway = AppState::new(gateway);
    let address = serve(crate::router(gateway.clone())).await;
    let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}/ws/admin/rooms")).await.unwrap();
    (gateway, owner, socket)
}

fn remote(owner: &AppState, world: &str) -> String {
    let routing = router_of(owner);
    (0..100).map(|i| format!("http://play.test/@/team/{world}/{i}")).find(|key| routing.owner(key) == 1).unwrap()
}

fn signed(ids: &[&str]) -> String {
    crate::jwt::sign("fixture-admin", &json!({"authorizedRoomIds":ids}))
}

async fn listen(socket: &mut Socket, id: &str) {
    let request = json!({"event":"listen","roomIds":[id,id],"jwt":signed(&[id])});
    socket.send(WsMessage::Text(request.to_string().into())).await.unwrap();
}

async fn frame(socket: &mut Socket) -> WsMessage {
    timeout(WAIT, socket.next()).await.unwrap().unwrap().unwrap()
}

async fn subscription(rx: &mut mpsc::Receiver<RoomCmd>) -> crate::admin_socket::AdminListener {
    let Some(RoomCmd::AdminListen(listener)) = timeout(WAIT, rx.recv()).await.unwrap() else {
        panic!("missing admin subscription")
    };
    listener
}

#[tokio::test]
async fn refresh_reuses_the_owner_listener_and_idle_disconnect_releases_the_room() {
    let (gateway, owner, mut socket) = pair(false, 4096).await;
    let id = remote(&owner, "world");
    let (tx, mut rx) = mpsc::channel(4);
    let handle = owner.rooms.get_or_spawn(&id, || tx);
    listen(&mut socket, &id).await;
    let first = subscription(&mut rx).await;
    assert!(first.send("first".into()));
    assert_eq!(frame(&mut socket).await, WsMessage::Text("first".into()));
    listen(&mut socket, &id).await;
    let refreshed = subscription(&mut rx).await;
    assert!(refreshed.send("refreshed".into()));
    assert_eq!(frame(&mut socket).await, WsMessage::Text("refreshed".into()));
    assert!(!first.is_other_active_socket(&refreshed));
    assert!(rx.try_recv().is_err());
    assert_eq!(gateway.rooms.count(), 0);
    drop(handle);
    socket.close(None).await.unwrap();
    assert!(timeout(WAIT, rx.recv()).await.unwrap().is_none());
    assert!(!refreshed.send("stale".into()));
}

#[tokio::test]
async fn losing_the_remote_room_closes_the_admin_socket() {
    let (_, owner, mut socket) = pair(false, 4096).await;
    let id = remote(&owner, "world");
    let (tx, mut rx) = mpsc::channel(1);
    let _handle = owner.rooms.get_or_spawn(&id, || tx);
    listen(&mut socket, &id).await;
    let _listener = subscription(&mut rx).await;
    drop(rx);
    assert!(matches!(frame(&mut socket).await, WsMessage::Close(Some(f)) if u16::from(f.code) == 1011));
}

#[tokio::test]
async fn a_remote_ban_needs_its_own_credential_and_only_reaches_the_signed_world() {
    for enabled in [false, true] {
        let (_, owner, mut socket) = pair(enabled, 4096).await;
        let id = remote(&owner, "world");
        let other = remote(&owner, "other");
        let (tx, mut rx) = mpsc::channel(1);
        let (tx2, mut rx2) = mpsc::channel(1);
        let _room = owner.rooms.get_or_spawn(&id, || tx);
        let _other = owner.rooms.get_or_spawn(&other, || tx2);
        let command = json!({"event":"banned","world":"world","message":{"userUuid":"bob","message":"reason"},"jwt":signed(&[&id,&other])});
        socket.send(WsMessage::Text(command.to_string().into())).await.unwrap();
        if enabled {
            assert!(
                matches!(timeout(WAIT,rx.recv()).await.unwrap(), Some(RoomCmd::Kick { uuid, reason, banned: true }) if uuid == "bob" && reason == "reason")
            );
            listen(&mut socket, &id).await;
            let _barrier = subscription(&mut rx).await;
        } else {
            assert!(matches!(frame(&mut socket).await, WsMessage::Text(t) if t.contains("Error")));
            assert!(matches!(frame(&mut socket).await, WsMessage::Close(Some(f)) if u16::from(f.code) == 1011));
            assert!(rx.try_recv().is_err());
        }
        assert!(rx2.try_recv().is_err());
    }
}

#[tokio::test]
async fn overflowing_the_owner_queue_requires_a_fresh_snapshot() {
    let (_, owner, mut socket) = pair(false, 4).await;
    let id = remote(&owner, "world");
    let (tx, mut rx) = mpsc::channel(1);
    let _room = owner.rooms.get_or_spawn(&id, || tx);
    listen(&mut socket, &id).await;
    let listener = subscription(&mut rx).await;
    assert!(listener.send("first".into()));
    assert!(!listener.send("too large".into()));
    loop {
        match frame(&mut socket).await {
            WsMessage::Close(Some(f)) => {
                assert_eq!(u16::from(f.code), 1013);
                break;
            }
            WsMessage::Text(_) => {}
            _ => panic!("expected a snapshot or a close frame"),
        }
    }
}

#[tokio::test]
async fn a_full_room_cannot_cancel_bans_in_other_rooms() {
    let (gateway, owner, mut socket) = pair(true, 4096).await;
    let route = router_of(&owner);
    let rooms = (0..100).map(|i| format!("http://play.test/@/team/world/{i}"));
    let local = rooms.clone().find(|id| route.owner(id) == 0).unwrap();
    let mut remote = rooms.filter(|id| route.owner(id) == 1);
    let slow = remote.next().unwrap();
    let fast = remote.next().unwrap();
    let (blocked, _inbox) = mpsc::channel(1);
    blocked.try_send(RoomCmd::Refresh).unwrap();
    let _busy = owner.rooms.get_or_spawn(&slow, || blocked);
    let (tx, mut rx) = mpsc::channel(1);
    let _fast = owner.rooms.get_or_spawn(&fast, || tx);
    let (tx, mut local_rx) = mpsc::channel(1);
    let _local = gateway.rooms.get_or_spawn(&local, || tx);
    let command = json!({"event":"banned","world":"world","message":{"userUuid":"bob","message":"reason"},"jwt":signed(&[&slow,&fast,&local])});
    socket.send(WsMessage::Text(command.to_string().into())).await.unwrap();
    assert!(matches!(frame(&mut socket).await, WsMessage::Text(t) if t.contains("Error")));
    assert!(matches!(rx.try_recv(), Ok(RoomCmd::Kick { banned: true, .. })));
    assert!(matches!(local_rx.try_recv(), Ok(RoomCmd::Kick { banned: true, .. })));
    assert!(matches!(frame(&mut socket).await, WsMessage::Close(Some(f)) if u16::from(f.code) == 1011));
}

#[tokio::test]
async fn private_watch_rejects_reader_tokens_and_mixed_owner_batches_before_dispatch() {
    use wa_proto::replica::{WatchRooms, admin_replica_client::AdminReplicaClient};
    let (gateway, owner, _socket) = pair(false, 4096).await;
    let address = router_of(&gateway).test_peer.unwrap();
    let endpoint = tonic::transport::Endpoint::from_shared(format!("http://{address}")).unwrap();
    let mut client = AdminReplicaClient::new(endpoint.connect().await.unwrap());
    let other = (0..100).map(|n| format!("room-{n}")).find(|id| router_of(&owner).owner(id) == 0).unwrap();
    let batch = WatchRooms { room_ids: vec![remote(&owner, "world"), other] };
    let mut request = tonic::Request::new(futures_util::stream::iter([batch.clone()]));
    request.metadata_mut().insert("authorization", "reader".parse().unwrap());
    assert_eq!(client.watch(request).await.unwrap_err().code(), tonic::Code::Unauthenticated);
    let mut verified = grpc::admin_peer(&gateway, 1).await.unwrap();
    let mut replies = verified.watch(futures_util::stream::iter([batch])).await.unwrap().into_inner();
    assert_eq!(replies.message().await.unwrap_err().code(), tonic::Code::Unavailable);
    assert_eq!(owner.rooms.count(), 0);
}
