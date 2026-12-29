use super::*;
use crate::config::{Config, Env};
use axum::Router;
use futures_util::StreamExt;
use prost::Message;
use tokio_tungstenite::tungstenite::{Message as WsMessage, client::IntoClientRequest};
use wa_proto::messages as pb;

fn app(pod: &str) -> Result<AppState, String> {
    let vars = [
        ("SECRET_KEY", "fixture"),
        ("API_VERSION_HASH", "expected-version"),
        ("SERVER_MODERATION_TOKEN", "reader"),
        ("SERVER_ROOM_ROUTING_TOKEN", "route"),
        ("SERVER_ROOM_ROUTING_POD", pod),
        ("SERVER_MODERATION_SERVICE", "server.test"),
        ("SERVER_MODERATION_POD_IP", "127.0.0.1"),
        ("SERVER_MODERATION_REPLICAS", "2"),
    ];
    Config::load(Env::new(vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect()))
        .map(AppState::new)
        .map_err(|_| "invalid config".into())
}

fn router_of(state: &AppState) -> RoomRouting {
    state.config.moderation.as_ref().unwrap().routing.clone().unwrap()
}

#[test]
fn routing_rejects_missing_or_out_of_range_pod_names() {
    for name in ["", "play", "play-2", "play-01", "play-+1", "-1", "bad/name-1"] {
        assert!(app(name).is_err(), "{name}");
    }
}

#[tokio::test]
async fn routing_uses_the_decoded_actor_key_independently_of_the_pod_ip() {
    let a = router_of(&app("play-0").unwrap());
    let mut b = router_of(&app("play-1").unwrap());
    b.discovery.local = "127.0.0.2".parse().unwrap();
    let key = |query: &str| room_id(&Request::builder().uri(format!("/ws/room?{query}")).body(Body::empty()).unwrap());
    let room = key("roomId=https%3A%2F%2Fplay.test%2F%7E%2FA%2520B.wam&tabId=a").unwrap();
    let resumed = key("connectionId=b&roomId=https://play.test/~/A%2520B.wam&lastReceivedNonce=9").unwrap();
    assert_eq!(room, "https://play.test/~/A%20B.wam");
    assert_eq!(resumed, room);
    assert_eq!(a.owner(&room), b.owner(&resumed));
    assert_eq!(key("roomId=a&roomId=b"), None);
    assert_eq!(key("tabId=a"), None);
}

async fn serve(router: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    address
}

#[tokio::test]
async fn a_wrong_slot_or_wrong_secret_never_receives_the_browser_upgrade() {
    let owner = router_of(&app("play-1").unwrap());
    let probe = Router::new().route(IDENTITY, head(identity)).with_state(owner.clone());
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let address = serve(probe.route(
        PRIVATE,
        get(move || async move {
            tx.send(()).await.unwrap();
            StatusCode::FORBIDDEN
        }),
    ))
    .await;
    let mut wrong = owner.clone();
    wrong.token = super::super::credential("wrong".into()).unwrap();
    for (slot, routing) in [(0, &owner), (1, &wrong)] {
        let req = Request::builder().uri("/ws/room?roomId=sample").body(Body::empty()).unwrap();
        assert!(forward(req, slot, routing, address).await.is_none());
        assert!(rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn gateway_shutdown_cancels_an_in_flight_upgrade() {
    let (shutdown, _) = tokio::sync::watch::channel(false);
    let (started, waiting) = tokio::sync::oneshot::channel();
    let (release, gate) = tokio::sync::oneshot::channel();
    let handshake = during_admission(&shutdown, async {
        started.send(()).unwrap();
        gate.await.unwrap();
        Some(StatusCode::SWITCHING_PROTOCOLS.into_response())
    });
    let (response, ()) = tokio::join!(handshake, async {
        waiting.await.unwrap();
        shutdown.send_replace(true);
    });
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(release.send(()).is_err());
}

#[tokio::test]
async fn forwarded_socket_keeps_browser_protocol_rejection_nonce_and_close_code() {
    let state = app("play-1").unwrap();
    let owner = router_of(&state);
    let address = serve(super::super::listener(&state).unwrap().1).await;
    let room = (0..100).map(|n| format!("http://play.test/~/map-{n}.wam")).find(|key| owner.owner(key) == 1).unwrap();
    let gateway = serve(Router::new().route(
        "/ws/room",
        get(move |request: Request| async move { forward(request, 1, &owner, address).await.unwrap() }),
    ))
    .await;
    let mut req = format!("ws://{gateway}/ws/room?roomId={room}&version=old&chatID=&roomName=r&cameraState=true&microphoneState=true&tabId=t&lastReceivedNonce=13&connectionId=gone")
        .into_client_request().unwrap();
    req.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL, "fixture".parse().unwrap());
    let (mut socket, reply) = tokio_tungstenite::connect_async(req).await.unwrap();
    assert_eq!(reply.headers()[header::SEC_WEBSOCKET_PROTOCOL], "fixture");
    let WsMessage::Binary(bytes) = timeout(Duration::from_secs(5), socket.next()).await.unwrap().unwrap().unwrap()
    else {
        panic!("expected a binary error frame");
    };
    let frame = pb::PusherToFrontWebSocketMessage::decode(bytes).unwrap();
    assert_eq!(frame.nonce, 14);
    let Some(pb::server_to_client_message::Message::ErrorScreenMessage(error)) = frame.message.and_then(|m| m.message)
    else {
        panic!("expected error screen")
    };
    assert_eq!(error.code.as_deref(), Some("NEW_VERSION"));
    let close = timeout(Duration::from_secs(5), socket.next()).await.unwrap().unwrap().unwrap();
    assert!(matches!(close,WsMessage::Close(Some(c)) if u16::from(c.code)==1000));
}
