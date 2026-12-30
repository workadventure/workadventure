use super::*;
use crate::config::{Config, Env};
use axum::Router;
use futures_util::StreamExt;
use pb::{answer_message::Answer, query_message::Query};
use prost::Message;
use tokio_tungstenite::tungstenite::{Message as WsMessage, client::IntoClientRequest};
use wa_bot::{Bot, Inbox, Incoming, Options, Sub, Top};
use wa_proto::messages as pb;

fn app(pod: &str) -> Result<AppState, String> {
    configured_app(pod, "public")
}

fn configured_app(pod: &str, api_key: &str) -> Result<AppState, String> {
    let vars = [
        ("SECRET_KEY", "fixture"),
        ("ROOM_API_SECRET_KEY", api_key),
        ("FRONT_URL", "http://play.test/"),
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
fn room_api_clients_cannot_share_the_private_routing_credential() {
    assert!(configured_app("play-0", "route").is_err());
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

#[tokio::test]
async fn private_rpc_requires_a_verified_owner_and_releases_an_idle_listener() {
    use wa_proto::room_api::{EventRequest, room_api_client::RoomApiClient};
    let state = app("play-1").unwrap();
    let owner = router_of(&state);
    let gateway = router_of(&app("play-0").unwrap());
    let (_, router) = crate::moderation_peers::listener(&state).unwrap();
    let address = serve(router).await;
    let event = |slot| {
        let room = (0..100)
            .map(|i| format!("http://play.test/_/global/maps.test/room{i}.json"))
            .find(|key| owner.owner(key) == slot)
            .unwrap();
        EventRequest { room, name: "meeting".into() }
    };
    let endpoint = tonic::transport::Endpoint::from_shared(format!("http://{address}")).unwrap();
    let mut public = RoomApiClient::new(endpoint.connect().await.unwrap());
    let mut call = tonic::Request::new(event(1));
    call.metadata_mut().insert("x-api-key", "public".parse().unwrap());
    assert_eq!(public.listen_to_event(call).await.unwrap_err().code(), tonic::Code::Unauthenticated);
    let limit = state.config.grpc_max_message_size;
    assert!(grpc::connect(&gateway, 0, address, limit).await.is_none());
    let mut client = grpc::connect(&gateway, 1, address, limit).await.unwrap();
    assert_eq!(client.listen_to_event(event(0)).await.unwrap_err().code(), tonic::Code::Unavailable);
    assert_eq!(state.rooms.count(), 0);
    let stream = client.listen_to_event(event(1)).await.unwrap().into_inner();
    drop(client);
    assert_eq!(state.rooms.count(), 1);
    drop(stream);
    timeout(Duration::from_secs(5), async {
        while state.rooms.count() != 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("idle listener kept the owner alive");
}

#[tokio::test]
async fn a_verified_but_stalled_owner_cannot_hold_an_rpc_past_its_deadline() {
    use wa_proto::room_api::EventRequest;
    let owner = router_of(&app("play-1").unwrap());
    let router = Router::new()
        .route(IDENTITY, head(identity))
        .with_state(owner.clone())
        .fallback(|| async { std::future::pending::<StatusCode>().await });
    let address = serve(router).await;
    let client = grpc::connect(&owner, 1, address, 1024).await.unwrap();
    let mut incoming = tonic::Request::new(EventRequest::default());
    incoming.set_timeout(Duration::from_millis(150));
    incoming.metadata_mut().insert("x-api-key", "public".parse().unwrap());
    let mut relay = grpc::Relay { client, deadline: grpc::deadline(&incoming) };
    let request = relay.request(incoming);
    assert!(request.metadata().get("x-api-key").is_none());
    assert!(request.metadata().get("grpc-timeout").is_some());
    let call = grpc::within(relay.deadline, relay.client.listen_to_event(request));
    let err = timeout(Duration::from_secs(2), call).await.unwrap().unwrap_err();
    assert_eq!(err.code(), tonic::Code::DeadlineExceeded);
}

async fn space_replicas() -> (AppState, AppState) {
    let storage = std::env::temp_dir().join(format!("wa-space-replicas-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&storage).unwrap();
    for room in ["room A.wam", "room C.wam"] {
        std::fs::write(storage.join(room), wa_core::wam::Wam::fresh("./map.tmj", b"{}").to_json()).unwrap();
    }
    let make = |pod| {
        let mut config = (*app(pod).unwrap().config).clone();
        config.raw.insert("API_VERSION_HASH".into(), "dev".into());
        config.storage_directory = storage.to_str().unwrap().to_owned();
        config
    };
    let owner = AppState::new(make("play-1"));
    let address = serve(crate::moderation_peers::listener(&owner).unwrap().1).await;
    let mut config = make("play-0");
    config.moderation.as_mut().unwrap().routing.as_mut().unwrap().test_peer = Some(address);
    let gateway = AppState::new(config);
    (gateway, owner)
}

async fn connect(state: &AppState, room: &str, name: &str, token: Option<String>) -> (Bot, Inbox) {
    let address = serve(crate::router(state.clone())).await;
    let (bot, stream) = Bot::connect(Options {
        server: format!("http://{address}"),
        room_url: room.into(),
        name: name.into(),
        x: 100,
        y: 100,
        viewport: (0, 0, 1000, 1000),
        availability: 1,
        token,
        tab_id: None,
        connection_id: None,
    })
    .await
    .unwrap();
    (bot, Inbox::spawn(stream))
}

fn answer(id: i32) -> impl Fn(&Incoming) -> Option<Answer> {
    move |m: &Incoming| match m {
        Incoming::Top(Top::AnswerMessage(a)) if a.id == id => a.answer.clone(),
        _ => None,
    }
}

#[tokio::test]
async fn remote_rejoin_does_not_wait_for_a_late_recording_reply() {
    use crate::{
        space_actor::{self, SpaceCmd},
        wire,
    };
    let wait = Duration::from_secs(3);
    let (mut gateway, owner) = space_replicas().await;
    let config = std::sync::Arc::make_mut(&mut gateway.config);
    config.recording_webhook_url = Some("https://play.test/livekit/egress/webhook".parse().unwrap());
    config.raw.insert("LIVEKIT_HOST".into(), "wss://livekit.test".into());
    config.raw.insert("LIVEKIT_API_KEY".into(), "fixture".into());
    config.raw.insert("LIVEKIT_API_SECRET".into(), "fixture".into());
    for key in ["BUCKET", "REGION", "ACCESS_KEY", "SECRET_KEY"] {
        config.raw.insert(format!("LIVEKIT_RECORDING_S3_{key}"), "fixture".into());
    }
    config.raw.insert("LIVEKIT_RECORDING_S3_ENDPOINT".into(), "http://store.test".into());
    let token = crate::jwt::create(
        "fixture",
        crate::jwt::Claims { identifier: "alice".into(), access_token: Some("fixture".into()), ..Default::default() },
    );
    let name = "meeting.hall1";
    let key = "http://play.test.meeting.hall1";
    // Hold just the recording reply at the owner. All other commands reach the actor.
    let actor_state = AppState::new((*owner.config).clone());
    let actor = space_actor::get_or_spawn(&actor_state, key, name);
    let (tx, mut rx) = tokio::sync::mpsc::channel(space_actor::MAILBOX);
    let _handle = owner.spaces.get_or_spawn(key, || tx);
    let (held, mut replies) = tokio::sync::mpsc::channel(1);
    tokio::spawn(async move {
        while let Some(cmd) = rx.recv().await {
            if let SpaceCmd::Relayed { session, command, .. } = &cmd
                && let SpaceCmd::StateQuery {
                    query_id,
                    query: Some(pb::space_state_query::Query::StopRecording(_)),
                    ..
                } = &**command
            {
                held.send((session.clone(), *query_id)).await.unwrap();
                continue;
            }
            actor.send(cmd).await.unwrap();
        }
    });
    let (mut a, mut ia) = connect(&gateway, "http://play.test/~/room%20A.wam", "Alice", Some(token)).await;
    let (mut b, mut ib) = connect(&owner, "http://play.test/~/room%20C.wam", "Bob", None).await;
    for (bot, inbox) in [(&mut a, &mut ia), (&mut b, &mut ib)] {
        let join = bot.join_space(name, &[]).await.unwrap();
        assert!(matches!(inbox.expect(wait, answer(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    }
    let stop = a
        .query(Query::SpaceStateQuery(pb::SpaceStateQueryFrontToPusher {
            space_name: name.into(),
            query: Some(pb::SpaceStateQuery {
                query: Some(pb::space_state_query::Query::StopRecording(Default::default())),
            }),
        }))
        .await
        .unwrap();
    let (recipient, id) = timeout(wait, replies.recv()).await.unwrap().unwrap();
    assert_eq!(id, stop);
    let leave = a.query(Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: name.into() })).await.unwrap();
    let join = a.join_space(name, &[]).await.unwrap();
    assert!(matches!(ia.expect(wait, answer(leave)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
    assert!(matches!(ia.expect(wait, answer(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    assert!(ia.seen().iter().find_map(answer(stop)).is_none());
    recipient.push(wire::answer_error(stop, "delayed stop"));
    assert!(matches!(ia.expect(wait, answer(stop)).await.unwrap(), Answer::Error(e) if e.message == "delayed stop"));
    a.watch_space(name).await.unwrap();
    let count = ia
        .expect(wait, |m| match m {
            Incoming::Sub(Sub::InitSpaceUsersMessage(s)) => Some(s.users.len()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(ia.seen().iter().filter_map(answer(stop)).count(), 1);
    a.close().await;
    b.close().await;
}

#[tokio::test]
async fn distinct_room_owners_share_one_space_and_order_immediate_rejoins() {
    let wait = Duration::from_secs(5);
    let (gateway, owner) = space_replicas().await;
    let key = "http://play.test.meeting.hall1";
    let room_a = "http://play.test/~/room%20A.wam";
    let room_c = "http://play.test/~/room%20C.wam";
    let route = router_of(&owner);
    assert_eq!((route.owner(room_a), route.owner(room_c), route.owner(key)), (0, 1, 1));
    let (mut a, mut ia) = connect(&gateway, room_a, "Alice", None).await;
    let (mut b, mut ib) = connect(&owner, room_c, "Bob", None).await;
    let name = "meeting.hall1";
    for (bot, inbox) in [(&mut a, &mut ia), (&mut b, &mut ib)] {
        let join = bot.join_space(name, &[]).await.unwrap();
        assert!(matches!(inbox.expect(wait, answer(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    }
    assert_eq!(gateway.spaces.count(), 0);
    assert_eq!(owner.spaces.count(), 1);
    a.watch_space(name).await.unwrap();
    let snapshot = ia
        .expect(wait, |m| match m {
            Incoming::Sub(Sub::InitSpaceUsersMessage(s)) => Some(s.users.len()),
            _ => None,
        })
        .await
        .unwrap();
    assert_eq!(snapshot, 2);
    for _ in 0..3 {
        let leave = a.query(Query::LeaveSpaceQuery(pb::LeaveSpaceQuery { space_name: name.into() })).await.unwrap();
        let join = a.join_space(name, &[]).await.unwrap();
        assert!(matches!(ia.expect(wait, answer(leave)).await.unwrap(), Answer::LeaveSpaceAnswer(_)));
        assert!(matches!(ia.expect(wait, answer(join)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    }
    let status = crate::space_actor::relay::control::close(&gateway, key).await;
    assert_eq!(status, StatusCode::OK);
    for inbox in [&mut ia, &mut ib] {
        let closed = inbox
            .expect(wait, |m| match m {
                Incoming::Sub(Sub::SpaceDestroyedMessage(d)) => Some(d.space_name.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(closed, name);
    }
    a.close().await;
    b.close().await;
}

/// Alice's room and the space have different owners. Bob's room and the space share one.
async fn join_across_replicas(filter: i32) -> (AppState, (Bot, Inbox), (Bot, Inbox)) {
    let (gateway, owner) = space_replicas().await;
    let mut alice = connect(&gateway, "http://play.test/~/room%20A.wam", "Alice", None).await;
    let mut bob = connect(&owner, "http://play.test/~/room%20C.wam", "Bob", None).await;
    for (bot, inbox) in [&mut alice, &mut bob] {
        let join = pb::JoinSpaceQuery { space_name: SHARED.into(), filter_type: filter, properties_to_sync: vec![] };
        let id = bot.query(Query::JoinSpaceQuery(join)).await.unwrap();
        assert!(matches!(inbox.expect(WAIT, answer(id)).await.unwrap(), Answer::JoinSpaceAnswer(_)));
    }
    assert_eq!((gateway.spaces.count(), owner.spaces.count()), (0, 1));
    (owner, alice, bob)
}

const SHARED: &str = "meeting.hall1";
const WAIT: Duration = Duration::from_secs(5);

fn is_destroyed(m: &Incoming) -> bool {
    matches!(m, Incoming::Sub(Sub::SpaceDestroyedMessage(_)))
}

fn typing() -> pb::client_to_server_message::Message {
    pb::client_to_server_message::Message::PublicEvent(pb::PublicEventFrontToPusher {
        space_name: SHARED.into(),
        space_event: Some(pb::SpaceEvent {
            event: Some(pb::space_event::Event::SpaceIsTyping(pb::SpaceIsTyping {
                is_typing: true,
                ..Default::default()
            })),
        }),
    })
}

#[tokio::test]
async fn a_remote_speaker_stays_when_a_large_audience_appears_and_disappears() {
    use crate::space_actor::{JoinAttempts, Recipient, SpaceCmd};
    use wa_core::space::{FilterType, SpaceUser};

    struct Attendee;
    impl Recipient for Attendee {
        fn push(&self, _: crate::outbox::Frame) {}
    }

    const AUDIENCE: usize = 300;
    let (owner, (mut alice, mut inbox), (bob, _bob_inbox)) = join_across_replicas(2).await;
    let space = owner.spaces.get("http://play.test.meeting.hall1").unwrap();
    for i in 0..AUDIENCE {
        let attempts = JoinAttempts::default();
        attempts.start(0, || space.clone()).unwrap();
        let user = SpaceUser { space_user_id: format!("attendee-{i}"), attendees_state: true, ..Default::default() };
        let join = SpaceCmd::Join {
            session: std::sync::Arc::new(Attendee),
            user,
            filter: FilterType::LiveStreamingUsersWithFeedback,
            properties_to_sync: vec![],
            attempts,
            query_id: 0,
        };
        space.send(join).await.unwrap();
    }
    alice.watch_space(SHARED).await.unwrap();
    inbox.expect(WAIT, |m| matches!(m, Incoming::Sub(Sub::InitSpaceUsersMessage(_))).then_some(())).await.unwrap();

    for on_air in [true, false] {
        inbox.clear();
        alice
            .send(pb::client_to_server_message::Message::UpdateSpaceUserMessage(pb::UpdateSpaceUserMessage {
                space_name: SHARED.into(),
                user: Some(pb::SpaceUser { megaphone_state: on_air, ..Default::default() }),
                update_mask: Some(prost_types::FieldMask { paths: vec!["megaphoneState".into()] }),
            }))
            .await
            .unwrap();
        let mut attendees = 0;
        let kept = inbox
            .expect(WAIT, |m| {
                let id = match m {
                    Incoming::Sub(Sub::AddSpaceUserMessage(a)) if on_air => &a.user.as_ref()?.space_user_id,
                    Incoming::Sub(Sub::RemoveSpaceUserMessage(r)) if !on_air => &r.space_user_id,
                    m => return is_destroyed(m).then_some(false),
                };
                attendees += usize::from(id.starts_with("attendee-"));
                (attendees == AUDIENCE).then_some(true)
            })
            .await
            .unwrap();
        assert!(kept, "the speaker lost the space after {attendees} of {AUDIENCE} attendees (on air: {on_air})");
    }
    alice.close().await;
    bob.close().await;
}

#[tokio::test]
async fn a_remote_member_that_keeps_up_stays_when_other_sessions_fill_the_shared_budget() {
    let (owner, (alice, mut inbox), (mut bob, _bob_inbox)) = join_across_replicas(0).await;
    owner.budgets.outboxes.add(owner.config.outbox_budget);
    bob.send(typing()).await.unwrap();
    let kept = inbox
        .expect(WAIT, |m| match m {
            Incoming::Sub(Sub::PublicEvent(_)) => Some(true),
            m => is_destroyed(m).then_some(false),
        })
        .await
        .unwrap();
    assert!(kept, "the member lost the space because of the backlog of other sessions");
    owner.budgets.outboxes.sub(owner.config.outbox_budget);
    alice.close().await;
    bob.close().await;
}

#[tokio::test]
async fn delayed_egress_reaches_the_space_owner_with_its_original_signature_once() {
    use crate::{jwt, livekit, space_actor};
    use base64::Engine;
    use wa_core::space::{FilterType, MediaConfig, Space, SpaceEvent, SpaceSink, SpaceUser};
    struct Sink;
    impl SpaceSink for Sink {
        fn emit(&mut self, _: &[&str], _: SpaceEvent<'_>) {}
    }
    struct Clock;
    impl wa_core::room::Clock for Clock {
        fn now_ms(&self) -> u64 {
            1_760_000_000_000
        }
    }
    let (notify, mut events) = tokio::sync::mpsc::channel(4);
    let admin = serve(Router::new().route(
        "/api/recordings/events",
        axum::routing::post(move || async move {
            notify.send(()).await.unwrap();
            StatusCode::NO_CONTENT
        }),
    ))
    .await;
    let mut owner = app("play-1").unwrap();
    owner.admin = Some(crate::admin_api::AdminApi::with(
        &format!("http://{admin}"),
        "fixture",
        serde_json::json!({"api/recordings/events":"v1"}),
        reqwest::Client::new(),
    ));
    let address = serve(crate::moderation_peers::listener(&owner).unwrap().1).await;
    let mut config = (*app("play-0").unwrap().config).clone();
    config.moderation.as_mut().unwrap().routing.as_mut().unwrap().test_peer = Some(address);
    let gateway = AppState::new(config);
    let key = "http://play.test.meeting.hall1";
    let lk = livekit::Livekit { host: "https://lk.test".into(), key: "fixture".into(), secret: "s".repeat(32) };
    let mut space = Space::new(key.into(), FilterType::AllUsers, vec!["cameraState".into()], "instance".into());
    space.configure_media(MediaConfig { livekit: true, ..Default::default() }, Box::new(Clock));
    space
        .join(
            FilterType::AllUsers,
            SpaceUser { space_user_id: "a".into(), uuid: "alice".into(), camera_state: true, ..Default::default() },
            &mut Sink,
        )
        .unwrap();
    space.after_join("a", &mut Sink);
    space.start_recording("a", "session".into(), &mut Sink).unwrap();
    space_actor::retain_pending_recording(&owner, key, &space, Some(&lk));
    drop(space);
    let body=serde_json::to_vec_pretty(&serde_json::json!({"event":"egress_ended","egressInfo":{"egressId":"EG_1","roomName":livekit::room_name(key)}})).unwrap();
    let sha = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(&body));
    let token = jwt::sign(
        &lk.secret,
        &serde_json::json!({"iss":"fixture","sha256":sha,"exp":jwt::now_secs()+60,"nbf":jwt::now_secs()}),
    );
    let endpoint = serve(crate::router(gateway)).await;
    let post = async |bytes: Vec<u8>| {
        reqwest::Client::new()
            .post(format!("http://{endpoint}/livekit/egress/webhook"))
            .query(&[("space", key), ("recordingSessionId", "session")])
            .header("content-type", "application/webhook+json")
            .bearer_auth(&token)
            .body(bytes)
            .send()
            .await
            .unwrap()
            .status()
    };
    assert_eq!(post(b"{}".to_vec()).await, StatusCode::UNAUTHORIZED);
    assert_eq!(post(body.clone()).await, StatusCode::NO_CONTENT);
    assert_eq!(post(body).await, StatusCode::NO_CONTENT);
    owner.drain_recordings().await;
    assert_eq!(events.try_recv(), Ok(()));
    assert!(events.try_recv().is_err());
}

/// Room 0 belongs to this replica and room 1 to a replica that stays unreachable.
#[tokio::test]
async fn admin_commands_without_a_relay_credential_fail_when_another_replica_owns_the_room() {
    let mut config = (*app("play-0").unwrap().config).clone();
    config.raw.insert("ADMIN_API_TOKEN".into(), "fixture-admin".into());
    let state = AppState::new(config);
    let routing = router_of(&state);
    let owned_by = |slot| {
        (0..100).map(|i| format!("http://play.test/~/room{i}.wam")).find(|key| routing.owner(key) == slot).unwrap()
    };
    let (local, remote) = (owned_by(0), owned_by(1));
    let endpoint = serve(crate::router(state)).await;
    let post = async |path: &str, body: serde_json::Value| {
        let request = reqwest::Client::new().post(format!("http://{endpoint}{path}")).json(&body);
        let response = request.header("Authorization", "fixture-admin").send().await.unwrap();
        (response.status().as_u16(), response.text().await.unwrap())
    };
    let refresh = |room: &str| serde_json::json!({ "roomId": room });
    let module = |room: &str| serde_json::json!({"data": {"roomId": room, "moduleId": "m", "recipientUuid": "u", "message": {}}});
    let message = |kind: &str, rooms: &[&str]| serde_json::json!({"text": "Notice", "type": kind, "targets": rooms});
    let ok = (200, "ok".to_owned());
    let undelivered = (503, "Replica delivery failed. Some targets may have received the command.".to_owned());

    assert_eq!(post("/room/refresh", refresh(&local)).await, ok);
    assert_eq!(post("/external-module/event", module(&local)).await, ok);
    assert_eq!(post("/message", message("message", &[&local])).await, ok);
    assert_eq!(post("/message", message("capacity", &[])).await, ok);
    // Global events are best effort, with or without a relay.
    assert_eq!(post("/global/event", serde_json::json!({"name": "notice"})).await, ok);

    let rejected = (500, r#"{"cause":"External module delivery incomplete"}"#.to_owned());
    let actual = [
        post("/room/refresh", refresh(&remote)).await,
        post("/external-module/event", module(&remote)).await,
        post("/message", message("message", &[&local, &remote])).await,
        post("/message", message("capacity", &[&remote])).await,
    ];
    assert_eq!(actual, [undelivered.clone(), rejected, undelivered.clone(), undelivered]);
}

#[tokio::test]
async fn a_refusal_by_the_owner_keeps_its_retry_delay_and_is_not_reported() {
    let mut config = (*app("play-1").unwrap().config).clone();
    config.max_connections = Some(0);
    let owner = AppState::new(config);
    let address = serve(super::super::listener(&owner).unwrap().1).await;
    let (sink, mut reports) = tokio::sync::mpsc::unbounded_channel();
    let sentry =
        serve(Router::new().route(
            "/api/42/envelope/",
            axum::routing::post(move |body: String| async move { sink.send(body).unwrap() }),
        ))
        .await;
    let mut config = (*app("play-0").unwrap().config).clone();
    config.moderation.as_mut().unwrap().routing.as_mut().unwrap().test_peer = Some(address);
    config.raw.insert("SENTRY_DSN_PUSHER".into(), format!("http://fixture@{sentry}/42"));
    let gateway = AppState::new(config);
    let routing = router_of(&gateway);
    let room = (0..100).map(|n| format!("http://play.test/~/map-{n}.wam")).find(|key| routing.owner(key) == 1).unwrap();
    let endpoint = serve(crate::router(gateway.clone())).await;
    let malformed = reqwest::get(format!("http://{endpoint}/ws/room?roomId={room}")).await.unwrap();
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    let error = tokio_tungstenite::connect_async(format!("ws://{endpoint}/ws/room?roomId={room}")).await.unwrap_err();
    let tokio_tungstenite::tungstenite::Error::Http(response) = error else { panic!("{error}") };
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers().get(header::RETRY_AFTER).map(HeaderValue::as_bytes), Some(&b"5"[..]));
    gateway.observability.flush().await;
    assert!(reports.try_recv().is_err());
}

mod admin;
