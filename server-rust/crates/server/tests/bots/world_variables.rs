//! PlayerVariables through authenticated WebSockets, a local admin, and a dedicated Redis.
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::extract::Query;
use axum::routing::get;
use axum::{Json, Router};
use redis::AsyncCommands;
use serde_json::json;
use wa_bot::{Bot, Incoming, Options, Sub, Top};
use wa_proto::messages::{self as pb, set_player_variable_message::Scope};
use wa_server::config::{Config, Env};
use wa_server::jwt::{Claims, create};
use wa_server::room_actor::{self, PlayerVariableScope, RoomCmd, RoomHandle};
use wa_server::{AppState, redis_store, router};

use super::harness::{SCREEN, WAIT, bot, bot_with_ids, start_with, storage_with};

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// A server without an admin whose storage holds these WAMs.
async fn stored_server(wams: &[&str]) -> String {
    start_with(&[("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", &storage_with(wams))]).await.0
}

fn config() -> Config {
    config_with_ttl("-1")
}

fn config_with_ttl(cap: &str) -> Config {
    let port = std::env::var("WA_TEST_REDIS_PORT").unwrap().parse::<u16>().unwrap();
    Config::load(Env::new(HashMap::from([
        ("SECRET_KEY".into(), "test".into()),
        ("REDIS_HOST".into(), "127.0.0.1".into()),
        ("REDIS_PORT".into(), port.to_string()),
        ("PLAYER_VARIABLES_MAX_TTL".into(), cap.into()),
        (
            "STORAGE_DIRECTORY".into(),
            storage_with(&["maps/t.wam", "other/next.wam", "alias.json", "other/default-port.wam", "mixed.wam"]),
        ),
    ])))
    .unwrap()
}

async fn save(bot: &mut Bot, scope: Scope, name: &str, value: &str) {
    bot.send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
        set_variable: Some(pb::SetPlayerVariableMessage {
            scope: scope as i32,
            name: name.into(),
            value: value.into(),
            persist: true,
            ..Default::default()
        }),
        ..Default::default()
    }))
    .await
    .unwrap();
}

async fn persisted(redis: &mut redis::aio::ConnectionManager, key: &str, name: &str, value: &str) {
    tokio::time::timeout(WAIT, async {
        loop {
            let raw: Option<String> = redis.hget(key, name).await.unwrap();
            if let Some(raw) = raw {
                assert_eq!(raw, format!(":0:{value}"));
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing Redis field {key} {name}"));
}

fn value<'a>(bot: &'a Bot, name: &str) -> Option<&'a str> {
    bot.joined.player_variable.iter().find(|v| v.name == name).map(|v| v.value.as_str())
}

fn access_for(id: &str) -> serde_json::Value {
    json!({
        "status":"ok", "email":null, "userUuid":id,"tags":[],"visitCardUrl":null,
        "isCharacterTexturesValid":true, "characterTextures":[{"id":"body","url":"/body.png"}],
        "isCompanionTextureValid":true,"world":"transport-world","userRoomToken":"t","canEdit":false
    })
}

async fn scope(actor: &RoomHandle) -> PlayerVariableScope {
    let (reply, result) = tokio::sync::oneshot::channel();
    assert!(actor.send(RoomCmd::PlayerVariableGroup(reply)).await.is_ok());
    result.await.unwrap()
}

#[tokio::test]
async fn an_external_wam_allows_entry_but_requires_verified_room_variable_rules() {
    let admin = Router::new()
        .route("/api/room/access", get(|| async { Json(access_for("account")) }))
        .route("/api/map", get(|| async { Json(json!({"group":"office","wamUrl":"https://external.test/a.wam"})) }));
    let config = Config::load(Env::new(HashMap::from([
        ("SECRET_KEY".into(), "test".into()),
        ("PUBLIC_MAP_STORAGE_URL".into(), "https://maps.test/storage".into()),
    ])))
    .unwrap();
    let mut state = AppState::new(config);
    state.admin =
        Some(wa_server::admin_api::AdminApi::with(&serve(admin).await, "test", json!({}), reqwest::Client::new()));
    let room = "http://play.test/@/org/world/lobby";
    let server = serve(router(state.clone())).await;
    let (mut alice, mut inbox) = bot(&server, room, "Alice", 50, 50).await;
    let actor = state.rooms.get(room).unwrap();
    let (reply, response) = tokio::sync::oneshot::channel();
    let save = room_actor::RoomApiCmd::Save { room: actor.clone(), name: "door".into(), value: "true".into(), reply };
    assert!(actor.send(RoomCmd::Api(save)).await.is_ok());
    let reason = response.await.unwrap().unwrap_err();
    assert!(reason.contains("read-only"));
    alice
        .send(pb::client_to_server_message::Message::VariableMessage(pb::VariableMessage {
            name: "door".into(),
            value: "true".into(),
        }))
        .await
        .unwrap();
    inbox
        .expect(WAIT, |m| matches!(m, Incoming::Top(Top::ErrorMessage(error)) if error.message == reason).then_some(()))
        .await
        .unwrap();
}

#[tokio::test]
async fn failed_admin_lookup_refuses_connection_until_the_room_recovers() {
    let ready = Arc::new(AtomicBool::new(false));
    let available = ready.clone();
    let admin = Router::new().route("/api/room/access", get(|| async { Json(access_for("account")) })).route(
        "/api/map",
        get(move |Query(query): Query<HashMap<String, String>>| async move {
            if query["playUri"].ends_with("/ungrouped") {
                Json(json!({"group":null,"mapUrl":"http://127.0.0.1/m.tmj"}))
            } else if available.load(Ordering::SeqCst) {
                Json(json!({"group":"office","mapUrl":"http://127.0.0.1/m.tmj"}))
            } else {
                Json(json!({"redirectUrl":"http://play.test/other"}))
            }
        }),
    );
    let config = Config::load(Env::new(HashMap::from([("SECRET_KEY".into(), "test".into())]))).unwrap();
    let mut state = AppState::new(config);
    state.admin =
        Some(wa_server::admin_api::AdminApi::with(&serve(admin).await, "test", json!({}), reqwest::Client::new()));
    let room = "http://play.test/@/org/world/lobby";
    // A Room API listener can keep an actor alive across failed connections.
    let actor = room_actor::get_or_spawn(&state, room);
    let ungrouped = room_actor::get_or_spawn(&state, "http://play.test/@/org/world/ungrouped");
    let server = serve(router(state)).await;
    assert_eq!(tokio::time::timeout(WAIT, scope(&ungrouped)).await.unwrap(), PlayerVariableScope::Room);
    assert_eq!(tokio::time::timeout(WAIT, scope(&actor)).await.unwrap(), PlayerVariableScope::Unresolved);
    ready.store(true, Ordering::SeqCst);
    let attempt = Bot::connect(Options {
        server: server.clone(),
        room_url: room.into(),
        name: "Alice".into(),
        x: 50,
        y: 50,
        viewport: SCREEN,
        availability: 1,
        token: None,
        tab_id: None,
        connection_id: None,
    });
    let Err(error) = tokio::time::timeout(WAIT, attempt).await.unwrap() else {
        panic!("a connection was admitted before map details were available");
    };
    assert!(error.0.starts_with("closed"), "{error:?}");
    tokio::time::timeout(WAIT, async {
        while scope(&actor).await == PlayerVariableScope::Unresolved {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(scope(&actor).await, PlayerVariableScope::World("office".into()));
    let (_joined, _) = bot(&server, room, "Alice", 50, 50).await;
}

async fn guest_server() -> String {
    let admin =
        Router::new()
            .route(
                "/api/room/access",
                get(|Query(query): Query<HashMap<String, String>>| async move {
                    Json(access_for(&query["userIdentifier"]))
                }),
            )
            .route(
                "/api/map",
                get(|Query(query): Query<HashMap<String, String>>| async move {
                    let group = query["playUri"].ends_with("/lobby").then_some("office");
                    Json(json!({"group":group,"mapUrl":"http://127.0.0.1/m.tmj"}))
                }),
            );
    let config = Config::load(Env::new(HashMap::from([("SECRET_KEY".into(), "test".into())]))).unwrap();
    let mut state = AppState::new(config);
    state.admin =
        Some(wa_server::admin_api::AdminApi::with(&serve(admin).await, "test", json!({}), reqwest::Client::new()));
    serve(router(state)).await
}

#[tokio::test]
async fn guest_world_updates_reach_siblings_without_replacing_a_tab_local_room_value() {
    let server = guest_server().await;
    let token = create("test", Claims { identifier: "guest".into(), ..Default::default() });
    let (mut a, _) = bot_with_ids(&server, LOBBY, "First", 50, 50, token.clone(), "a", "first").await;
    let (b, mut sibling) = bot_with_ids(&server, LOBBY, "Second", 180, 50, token, "b", "second").await;
    let (_watcher, mut live) = bot(&server, LOBBY, "Watcher", 350, 50).await;
    let update = |id| {
        move |m: &Incoming| match m {
            Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) if d.user_id == id => {
                d.details.as_ref()?.set_variable.clone().filter(|v| v.name == "badge")
            }
            _ => None,
        }
    };
    for (scope, value, persist) in [(Scope::Room, "3", false), (Scope::World, "8", true)] {
        a.send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "badge".into(),
                value: value.into(),
                scope: scope as i32,
                public: true,
                persist,
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();
    }
    let received = sibling.expect(WAIT, update(b.user_id)).await.unwrap();
    assert!(received.persist);
    assert_eq!(received.scope, Scope::World as i32);
    assert_eq!(received.value, "8");
    assert_eq!(live.expect(WAIT, update(a.user_id)).await.unwrap().value, "3");
    assert_eq!(live.expect(WAIT, update(b.user_id)).await.unwrap().value, "8");
    let (_late, mut snapshot) = bot(&server, LOBBY, "Late", 400, 50).await;
    for (id, expected) in [(a.user_id, "3"), (b.user_id, "8")] {
        let visible = snapshot
            .expect(WAIT, |m| match m {
                Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == id => u.variables.get("badge").cloned(),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(visible, expected);
    }
}

#[tokio::test]
async fn guest_tabs_restore_their_own_public_world_values_after_a_shared_room_deletion() {
    let server = guest_server().await;
    let token = create("test", Claims { identifier: "guest".into(), ..Default::default() });
    let (mut a, _) = bot_with_ids(&server, LOBBY, "First", 50, 50, token.clone(), "a", "first").await;
    let (mut b, mut sibling) = bot_with_ids(&server, LOBBY, "Second", 180, 50, token, "b", "second").await;
    let (_watcher, mut live) = bot(&server, LOBBY, "Watcher", 350, 50).await;
    let publish = |scope: Scope, value: &str| {
        pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: "badge".into(),
                value: value.into(),
                public: true,
                scope: scope as i32,
                persist: false,
                ..Default::default()
            }),
            ..Default::default()
        })
    };
    let update = |id, expected: &'static str| {
        move |m: &Incoming| match m {
            Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) if d.user_id == id => {
                let var = d.details.as_ref()?.set_variable.as_ref()?;
                (var.name == "badge" && var.value == expected).then_some(var.clone())
            }
            _ => None,
        }
    };
    for tab in [&mut a, &mut b] {
        tab.send(publish(Scope::Room, "3")).await.unwrap();
        assert!(live.expect(WAIT, update(tab.user_id, "3")).await.unwrap().public);
    }
    a.send(publish(Scope::World, "7")).await.unwrap();
    save(&mut a, Scope::Room, "badge", "").await;
    let deletion = sibling.expect(WAIT, update(b.user_id, "")).await.unwrap();
    assert!(deletion.persist);
    assert_eq!(deletion.scope(), Scope::Room);
    // As in PlayerVariablesManager, the sibling reveals its own fallback without writing it to other tabs.
    b.send(publish(Scope::World, "8")).await.unwrap();
    for (id, expected) in [(a.user_id, "7"), (b.user_id, "8")] {
        let visible = live.expect(WAIT, update(id, expected)).await.unwrap();
        assert!(visible.public);
        assert_eq!(visible.scope(), Scope::World);
        assert!(!visible.persist);
        assert_eq!(visible.ttl, None);
    }
    let (_late, mut late) = bot(&server, LOBBY, "Late", 550, 50).await;
    for (id, expected) in [(a.user_id, "7"), (b.user_id, "8")] {
        let snapshot = late
            .expect(WAIT, |m| match m {
                Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == id => Some(u.variables.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(snapshot["badge"], expected);
    }
}

#[tokio::test]
async fn guest_room_overrides_hide_world_updates_only_in_grouped_rooms() {
    let admin = guest_server().await;
    let local = stored_server(&["guest.wam"]).await;
    for (server, room, grouped) in [
        (&admin, LOBBY, true),
        (&admin, "http://play.test/@/org/world/ungrouped", false),
        (&local, "http://play.test/~/guest.wam", true),
        (&local, "http://play.test/_/global/127.0.0.1:1/guest.tmj", false),
    ] {
        let (mut guest, _) = bot(server, room, "Guest", 50, 50).await;
        let (_watcher, mut live) = bot(server, room, "Watcher", 200, 50).await;
        for (name, public, color) in [("badge", false, 101), ("theme", true, 102)] {
            for (scope, public, value) in [(Scope::Room, public, "3"), (Scope::World, true, "7")] {
                guest
                    .send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
                        set_variable: Some(pb::SetPlayerVariableMessage {
                            scope: scope as i32,
                            name: name.into(),
                            value: value.into(),
                            public,
                            persist: true,
                            ..Default::default()
                        }),
                        // The outline acknowledges even a suppressed WORLD update.
                        outline_color: (scope == Scope::World).then_some(color),
                        ..Default::default()
                    }))
                    .await
                    .unwrap();
            }
            let update = live
                .expect(WAIT, |m| match m {
                    Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) if d.user_id == guest.user_id => {
                        d.details.clone().filter(|details| details.outline_color == Some(color))
                    }
                    _ => None,
                })
                .await
                .unwrap();
            assert_eq!(update.set_variable.as_ref().map(|v| v.value.as_str()), (!grouped).then_some("7"));
        }
        let (_late, mut late) = bot(server, room, "Late", 350, 50).await;
        let visible = late
            .expect(WAIT, |m| match m {
                Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == guest.user_id => Some(u.variables.clone()),
                _ => None,
            })
            .await
            .unwrap();
        assert_eq!(visible.get("badge").map(String::as_str), (!grouped).then_some("7"));
        assert_eq!(visible["theme"], if grouped { "3" } else { "7" });
    }
}

#[tokio::test]
async fn persisted_player_visibility_follows_each_tab_for_current_and_late_observers() {
    let server = stored_server(&["maps/tabs.wam"]).await;
    let room = "http://play.test/~/maps/tabs.wam";
    let token = create("test", Claims { identifier: "same-player".into(), ..Default::default() });
    let (mut first, _) = bot_with_ids(&server, room, "First", 50, 50, token.clone(), "a", "first").await;
    let (second, mut sibling) = bot_with_ids(&server, room, "Second", 180, 50, token, "b", "second").await;
    let (_watcher, mut live) = bot(&server, room, "Watcher", 350, 50).await;
    for (public, value, visible) in [(true, "7", Some("7")), (false, "9", None)] {
        first
            .send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
                set_variable: Some(pb::SetPlayerVariableMessage {
                    name: "badge".into(),
                    value: value.into(),
                    public,
                    persist: true,
                    ..Default::default()
                }),
                ..Default::default()
            }))
            .await
            .unwrap();
        let update = |id, expected: &'static str| {
            move |m: &Incoming| match m {
                Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) if d.user_id == id => {
                    let var = d.details.as_ref()?.set_variable.as_ref()?;
                    (var.name == "badge" && var.value == expected).then_some(var.public)
                }
                _ => None,
            }
        };
        assert_eq!(sibling.expect(WAIT, update(second.user_id, value)).await.unwrap(), public);
        let (_late, mut late) = bot(&server, room, if public { "Before" } else { "After" }, 550, 50).await;
        for id in [first.user_id, second.user_id] {
            let snapshot = late
                .expect(WAIT, |m| match m {
                    Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == id => {
                        Some(u.variables.get("badge").cloned())
                    }
                    _ => None,
                })
                .await
                .unwrap();
            assert_eq!(snapshot.as_deref(), visible);
            assert!(live.expect(WAIT, update(id, visible.unwrap_or_default())).await.unwrap());
        }
        assert!(!live.seen().iter().any(|m| matches!(m,Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d))
            if d.details.as_ref().and_then(|d|d.set_variable.as_ref()).is_some_and(|v|v.value=="9"))));
    }
}

#[tokio::test]
async fn hidden_or_unknown_variables_do_not_suppress_public_player_changes() {
    let server = stored_server(&["maps/scope.wam"]).await;
    let room = "http://play.test/~/maps/scope.wam";
    let (mut alice, _) = bot(&server, room, "Alice", 50, 50).await;
    let (_bob, mut inbox) = bot(&server, room, "Bob", 150, 150).await;
    for (scope, public, color) in [(99, true, 1234), (Scope::Room as i32, false, 4321)] {
        alice
            .send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
                set_variable: Some(pb::SetPlayerVariableMessage {
                    name: "unknown".into(),
                    value: "1".into(),
                    scope,
                    public,
                    persist: true,
                    ..Default::default()
                }),
                outline_color: Some(color),
                ..Default::default()
            }))
            .await
            .unwrap();
        let update = inbox
            .expect(WAIT, |message| match message {
                Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(update)) if update.user_id == alice.user_id => {
                    update.details.clone().filter(|d| d.outline_color == Some(color))
                }
                _ => None,
            })
            .await
            .unwrap();
        assert!(update.set_variable.is_none());
    }
}

const LOBBY: &str = "http://play.test/@/org/world/lobby";

struct PlayerFixture {
    redis: redis::aio::ConnectionManager,
    state: AppState,
    server: String,
    token: String,
    world_key: String,
    room_key: String,
    changed: Arc<AtomicBool>,
}

async fn player_fixture() -> PlayerFixture {
    player_fixture_with_config(config()).await
}

async fn player_fixture_with_config(settings: Config) -> PlayerFixture {
    let id = uuid::Uuid::new_v4().to_string();
    let changed = Arc::new(AtomicBool::new(false));
    let next = changed.clone();
    let access = access_for(&id);
    let admin = Router::new()
        .route(
            "/api/room/access",
            get(move |Query(query): Query<HashMap<String, String>>| async move {
                if query["userIdentifier"] == "observer" { Json(access_for("observer")) } else { Json(access) }
            }),
        )
        .route(
            "/api/map",
            get(move |Query(query): Query<HashMap<String, String>>| async move {
                let group = if query["playUri"].ends_with("/other") || next.load(Ordering::SeqCst) {
                    "other"
                } else {
                    "office"
                };
                Json(json!({"group":group, "mapUrl":"http://127.0.0.1/office.tmj"}))
            }),
        );
    let mut state = AppState::new(settings);
    state.admin =
        Some(wa_server::admin_api::AdminApi::with(&serve(admin).await, "test", json!({}), reqwest::Client::new()));
    let redis = redis_store::connect(&state.config, None).unwrap();
    let server = serve(router(state.clone())).await;
    let token = create(
        "test",
        Claims { identifier: "account".into(), access_token: Some("fixture".into()), ..Default::default() },
    );
    let world_key = format!("pw_{id}_|@|_office");
    let room_key = format!("pr_{id}_|@|_{LOBBY}");
    PlayerFixture { redis, state, server, token, world_key, room_key, changed }
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn scripted_avatar_state_reaches_observers_and_survives_a_fresh_login() {
    let PlayerFixture { mut redis, state, server, token, room_key, .. } = player_fixture().await;
    let (mut alice, _) = bot_with_ids(&server, LOBBY, "Alice", 50, 50, token.clone(), "a", "first").await;
    let observer = create("test", Claims { identifier: "observer".into(), ..Default::default() });
    let (_bob, mut live) = bot_with_ids(&server, LOBBY, "Bob", 150, 50, observer.clone(), "b", "watch").await;
    let name = "workadventure.avatar";
    let blue = r#""blue""#;
    alice
        .send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: name.into(),
                value: blue.into(),
                scope: Scope::Room as i32,
                persist: true,
                public: true,
                ..Default::default()
            }),
            ..Default::default()
        }))
        .await
        .unwrap();
    live.expect(WAIT, |message| {
        let Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(change)) = message else { return None };
        let variable = change.details.as_ref()?.set_variable.as_ref()?;
        (change.user_id == alice.user_id && variable.name == name && variable.value == blue).then_some(())
    })
    .await
    .unwrap();
    let (_late, mut late) = bot_with_ids(&server, LOBBY, "Late", 250, 50, observer, "c", "late").await;
    late.expect(WAIT, |message| {
        let Incoming::Sub(Sub::UserJoinedMessage(user)) = message else { return None };
        (user.user_id == alice.user_id && user.variables.get(name)?.as_str() == blue).then_some(())
    })
    .await
    .unwrap();
    tokio::time::timeout(WAIT, state.redis.drain()).await.unwrap();
    assert_eq!(redis.hget::<_, _, String>(&room_key, name).await.unwrap(), format!(":1:{blue}"));
    alice.close().await;
    let (fresh, _) = bot_with_ids(&server, LOBBY, "Alice", 50, 50, token, "d", "fresh").await;
    assert_eq!(value(&fresh, name), Some(blue));
    redis.del::<_, ()>(&room_key).await.unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn authenticated_tabs_receive_their_effective_variables_without_leaking_private_values() {
    let PlayerFixture { mut redis, state, server, token, world_key, room_key, .. } = player_fixture().await;
    redis.hset::<_, _, _, ()>(&world_key, "badge", ":1:7").await.unwrap();
    redis.hset::<_, _, _, ()>(&room_key, "badge", ":0:3").await.unwrap();
    let (mut a, mut first) = bot_with_ids(&server, LOBBY, "A", 50, 50, token.clone(), "a", "first").await;
    let (mut b, mut second) = bot_with_ids(&server, LOBBY, "B", 180, 50, token.clone(), "b", "second").await;
    let observer = create("test", Claims { identifier: "observer".into(), ..Default::default() });
    let (_viewer, mut live) = bot_with_ids(&server, LOBBY, "Watcher", 280, 50, observer.clone(), "c", "watch").await;
    let update = |id| {
        move |m: &Incoming| match m {
            Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) if d.user_id == id => {
                let variable = d.details.as_ref()?.set_variable.as_ref()?;
                (variable.name == "badge").then_some((variable.value.clone(), variable.public, variable.scope()))
            }
            _ => None,
        }
    };
    assert_eq!(value(&a, "badge"), Some("3"));
    assert_eq!(value(&b, "badge"), Some("3"));
    save(&mut a, Scope::Room, "badge", "").await;
    for (id, inbox) in [(b.user_id, &mut second), (a.user_id, &mut first)] {
        assert_eq!(inbox.expect(WAIT, update(id)).await.unwrap(), ("7".to_owned(), true, Scope::World));
        assert_eq!(live.expect(WAIT, update(id)).await.unwrap(), ("7".to_owned(), true, Scope::World));
        inbox.clear();
    }
    live.clear();
    b.send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
        set_variable: Some(pb::SetPlayerVariableMessage {
            name: "badge".into(),
            value: "5".into(),
            scope: Scope::Room as i32,
            ..Default::default()
        }),
        ..Default::default()
    }))
    .await
    .unwrap();
    assert_eq!(live.expect(WAIT, update(b.user_id)).await.unwrap(), (String::new(), true, Scope::Room));
    live.clear();
    save(&mut a, Scope::World, "badge", "9").await;
    assert_eq!(live.expect(WAIT, update(a.user_id)).await.unwrap(), (String::new(), true, Scope::World));
    // A barrier in the same mailbox makes any incorrect preceding update observable.
    save(&mut a, Scope::Room, "barrier", "1").await;
    second.expect(WAIT,|m| matches!(m,Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) if d.user_id==b.user_id && d.details.as_ref()?.set_variable.as_ref()?.name=="barrier").then_some(())).await.unwrap();
    assert!(second.seen().iter().all(|m| update(b.user_id)(m).is_none()));
    second.clear();
    save(&mut b, Scope::Room, "badge", "").await;
    assert_eq!(second.expect(WAIT, update(b.user_id)).await.unwrap(), ("9".into(), false, Scope::World));
    tokio::time::timeout(WAIT, state.redis.drain()).await.unwrap();
    let (fresh, _) = bot_with_ids(&server, LOBBY, "Fresh", 400, 50, token, "d", "new").await;
    assert_eq!(value(&fresh, "badge"), Some("9"));
    let (_late, mut late) = bot_with_ids(&server, LOBBY, "Late", 500, 50, observer, "e", "late").await;
    for id in [a.user_id, b.user_id, fresh.user_id] {
        late.expect(WAIT, |m| {
            matches!(m, Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id==id && !u.variables.contains_key("badge"))
                .then_some(())
        })
        .await
        .unwrap();
    }
    live.expect(WAIT, |m| {
        matches!(m,Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id==fresh.user_id).then_some(())
    })
    .await
    .unwrap();
    assert!(live.seen().iter().all(|m| !matches!(m,Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) if d.details.as_ref().and_then(|d| d.set_variable.as_ref()).is_some_and(|v| !v.public || v.value=="9" || v.value=="5"))));
    assert!(!redis.hexists::<_, _, bool>(&room_key, "badge").await.unwrap());
    assert_eq!(redis.hget::<_, _, String>(&world_key, "badge").await.unwrap(), ":0:9");
    redis.del::<_, ()>(&[room_key, world_key]).await.unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn a_world_write_under_a_shared_room_override_corrects_the_author_and_survives_deletion_from_another_tab() {
    let PlayerFixture { mut redis, state, server, token, world_key, room_key, .. } = player_fixture().await;
    redis.hset::<_, _, _, ()>(&room_key, "badge", ":0:3").await.unwrap();
    let (mut a, mut first) = bot_with_ids(&server, LOBBY, "A", 50, 50, token.clone(), "a", "first").await;
    let (mut b, mut second) = bot_with_ids(&server, LOBBY, "B", 180, 50, token, "b", "second").await;
    let badge = |id| {
        move |m: &Incoming| {
            let Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) = m else { return None };
            let variable = d.details.as_ref()?.set_variable.as_ref()?;
            (d.user_id == id && variable.name == "badge").then(|| (variable.value.clone(), variable.scope))
        }
    };
    save(&mut a, Scope::World, "badge", "11").await;
    assert_eq!(first.expect(WAIT, badge(a.user_id)).await.unwrap(), ("3".into(), Scope::Room as i32));
    first.clear();
    save(&mut b, Scope::Room, "badge", "").await;
    for (id, inbox) in [(a.user_id, &mut first), (b.user_id, &mut second)] {
        assert_eq!(inbox.expect(WAIT, badge(id)).await.unwrap(), ("11".into(), Scope::World as i32));
    }
    tokio::time::timeout(WAIT, state.redis.drain()).await.unwrap();
    assert!(!redis.hexists::<_, _, bool>(&room_key, "badge").await.unwrap());
    assert_eq!(redis.hget::<_, _, String>(&world_key, "badge").await.unwrap(), ":0:11");
    redis.del::<_, ()>(&[room_key, world_key]).await.unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn incomplete_player_reads_refuse_join_until_both_scopes_recover() {
    let PlayerFixture { mut redis, server, token, world_key, room_key, .. } = player_fixture().await;
    let _: usize = redis.hset(&world_key, "theme", ":1:2").await.unwrap();
    let _: usize = redis.hset(&room_key, "theme", ":0:3").await.unwrap();
    for (key, original) in [(&room_key, ":0:3"), (&world_key, ":1:2")] {
        // WRONGTYPE makes only one HGETALL fail. A missing room override would expose the public world value.
        let _: () = redis.set(key, "wrong type").await.unwrap();
        let attempt = Bot::connect(Options {
            server: server.clone(),
            room_url: LOBBY.into(),
            name: "Alice".into(),
            x: 50,
            y: 50,
            viewport: SCREEN,
            availability: 1,
            token: Some(token.clone()),
            tab_id: None,
            connection_id: None,
        });
        let Err(error) = tokio::time::timeout(WAIT, attempt).await.unwrap() else {
            panic!("admitted a player with an unreadable hash {key}");
        };
        assert!(error.0.starts_with("closed"), "{error:?}");
        let _: usize = redis.del(key).await.unwrap();
        let _: usize = redis.hset(key, "theme", original).await.unwrap();
    }
    let (joined, _) = bot_with_ids(&server, LOBBY, "Alice", 50, 50, token, "one", "first").await;
    assert_eq!(value(&joined, "theme"), Some("3"));
    let _: usize = redis.del(&[world_key, room_key]).await.unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn join_removes_expired_player_fields_and_preserves_live_values_in_both_scopes() {
    let PlayerFixture { mut redis, server, token, world_key, room_key, .. } = player_fixture().await;
    let _: usize = redis.hset(&world_key, "theme", ":1:2").await.unwrap();
    let _: usize = redis.hset(&world_key, "obsolete", "1:1:42").await.unwrap();
    let _: usize = redis.hset(&room_key, "theme", "1:0:3").await.unwrap();
    let _: usize = redis.hset(&room_key, "private", ":0:4").await.unwrap();

    let (joined, _) = bot_with_ids(&server, LOBBY, "Alice", 50, 50, token, "one", "first").await;
    assert_eq!(value(&joined, "theme"), Some("2"));
    assert_eq!(value(&joined, "private"), Some("4"));
    assert_eq!(value(&joined, "obsolete"), None);
    for (key, expired, live, raw) in
        [(&world_key, "obsolete", "theme", ":1:2"), (&room_key, "theme", "private", ":0:4")]
    {
        tokio::time::timeout(WAIT, async {
            loop {
                let fields: HashMap<String, String> = redis.hgetall(key).await.unwrap();
                assert_eq!(fields.get(live).map(String::as_str), Some(raw));
                if !fields.contains_key(expired) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("expired field {expired} survived in {key}"));
    }
    let _: usize = redis.del(&[world_key, room_key]).await.unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn map_group_shares_player_variables_across_rooms_and_stays_bound_until_the_room_closes() {
    let PlayerFixture { mut redis, state, server, token, world_key, room_key, changed } = player_fixture().await;
    let room = LOBBY;
    let (mut author, mut inbox) = bot_with_ids(&server, room, "Alice", 50, 50, token.clone(), "one", "first").await;
    save(&mut author, Scope::World, "shared", "1").await;
    save(&mut author, Scope::World, "theme", "2").await;
    save(&mut author, Scope::Room, "theme", "3").await;
    persisted(&mut redis, &world_key, "shared", "1").await;
    persisted(&mut redis, &world_key, "theme", "2").await;
    persisted(&mut redis, &room_key, "theme", "3").await;

    let (peer, _) =
        bot_with_ids(&server, "http://play.test/@/org/world/desk", "Alice", 50, 50, token.clone(), "two", "second")
            .await;
    assert_eq!(value(&peer, "shared"), Some("1"));
    assert_eq!(value(&peer, "theme"), Some("2"));
    let (other, _) =
        bot_with_ids(&server, "http://play.test/@/org/world/other", "Alice", 50, 50, token.clone(), "three", "third")
            .await;
    assert_eq!(value(&other, "shared"), None);

    changed.store(true, Ordering::SeqCst);
    assert!(state.rooms.get(room).unwrap().send(RoomCmd::Refresh).await.is_ok());
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
    let (rejoined, _) = bot_with_ids(&server, room, "Alice", 50, 50, token, "four", "fourth").await;
    assert_eq!(value(&rejoined, "shared"), Some("1"));
    assert_eq!(value(&rejoined, "theme"), Some("3"));
    assert_eq!(rejoined.joined.player_variable.len(), 2);
    let _: usize = redis.del(&[world_key, room_key]).await.unwrap();
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn local_wam_world_variables_follow_the_player_only_within_the_storage_origin() {
    let id = uuid::Uuid::new_v4().to_string();
    let state = AppState::new(config());
    let mut redis = redis_store::connect(&state.config, None).unwrap();
    let server = serve(router(state)).await;
    let token =
        create("test", Claims { identifier: id.clone(), access_token: Some("fixture".into()), ..Default::default() });
    let room = "http://play.test/~/maps/t.wam";
    let (mut author, _) = bot_with_ids(&server, room, "Alice", 50, 50, token.clone(), "one", "first").await;
    save(&mut author, Scope::World, "shared", "1").await;
    save(&mut author, Scope::Room, "shared", "2").await;
    let room_key = format!("pr_{id}_|@|_{room}");
    let world_key = format!("pw_{id}_|@|_http://play.test");
    persisted(&mut redis, &room_key, "shared", "2").await;
    persisted(&mut redis, &world_key, "shared", "1").await;

    // Pre-upgrade room hashes do not carry a scope marker. Never promote their fields.
    let _: usize = redis.hset(&room_key, "legacy", ":0:4").await.unwrap();
    let fresh = serve(router(AppState::new(config()))).await;
    let external = "http://play.test/_/global/127.0.0.1:1/external.tmj";
    for (index, (url, expected)) in [
        (room, Some("2")),
        ("http://play.test/~/other/next.wam", Some("1")),
        ("http://play.test/~/alias.json", Some("1")),
        ("http://play.test:80/~/other/default-port.wam", Some("1")),
        ("http://play.test:8080/~/maps/t.wam", None),
        ("http://other.test/~/maps/t.wam", None),
        ("https://play.test/~/maps/t.wam", None),
        (external, None),
        ("http://play.test/_/global/127.0.0.1:1/~/nested.wam", None),
    ]
    .into_iter()
    .enumerate()
    {
        let tab = format!("tab-{index}");
        let (peer, _) = bot_with_ids(&fresh, url, "Alice", 50, 50, token.clone(), &tab, &tab).await;
        assert_eq!(value(&peer, "shared"), expected, "{url}");
        assert_eq!(value(&peer, "legacy"), (url == room).then_some("4"), "{url}");
        peer.close().await;
    }
    let (mut visitor, _) = bot_with_ids(&fresh, external, "Alice", 50, 50, token, "outside", "outside").await;
    save(&mut visitor, Scope::World, "shared", "3").await;
    let external_key = format!("pr_{id}_|@|_{external}");
    persisted(&mut redis, &external_key, "shared", "3").await;
    persisted(&mut redis, &world_key, "shared", "1").await;
    let _: usize = redis.del(&[room_key, world_key, external_key]).await.unwrap();
    if let Ok(peer) = std::env::var("WA_TEST_PLAYER_PEER") {
        check_typescript_player_session(&mut redis, &peer).await;
    }
}

async fn check_typescript_player_session(redis: &mut redis::aio::ConnectionManager, id: &str) {
    let room = "http://play.test/~/mixed.wam";
    let key = format!("pr_{id}_|@|_{room}");
    let world = format!("pw_{id}_|@|_http://play.test");
    let token =
        create("test", Claims { identifier: id.into(), access_token: Some("fixture".into()), ..Default::default() });
    let login = |tab: &'static str| {
        let token = token.clone();
        async move {
            let server = serve(router(AppState::new(config()))).await;
            bot_with_ids(&server, room, "Alice", 50, 50, token, tab, tab).await
        }
    };

    // Each marker is written last so neither peer depends on startup order or fixed sleeps.
    wait_for_peer_field(redis, &world, "badge", ":1:\"café:7\"").await;
    let (mut first, _) = login("first").await;
    assert_eq!(value(&first, "badge"), Some("3"));
    save(&mut first, Scope::Room, "permanent", "\"Rust:✓\"").await;
    persisted(redis, &key, "permanent", "\"Rust:✓\"").await;
    first.close().await;
    redis.rpush::<_, _, ()>(id, "permanent").await.unwrap();

    wait_for_peer_field(redis, &world, "badge", ":1:8").await;
    let (mut returning, _) = login("returning").await;
    assert_eq!(value(&returning, "badge"), Some("8"));
    assert_eq!(value(&returning, "permanent"), Some("\"Rust:✓\""));
    assert_eq!(redis.pttl::<_, i64>(&key).await.unwrap(), -1);
    save(&mut returning, Scope::World, "receipt", "9").await;
    persisted(redis, &world, "receipt", "9").await;
    returning.close().await;
    redis.rpush::<_, _, ()>(id, "receipt").await.unwrap();
}

async fn wait_for_peer_field(redis: &mut redis::aio::ConnectionManager, key: &str, field: &str, expected: &str) {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if redis.hget::<_, _, Option<String>>(key, field).await.unwrap().as_deref() == Some(expected) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("TypeScript player write timed out");
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn fractional_ttl_caps_both_scopes_on_a_fresh_login() {
    let PlayerFixture { mut redis, server, token, world_key, room_key, .. } =
        player_fixture_with_config(config_with_ttl("1.5")).await;
    let (mut author, _inbox) = bot_with_ids(&server, LOBBY, "Alice", 50, 50, token.clone(), "one", "first").await;
    save(&mut author, Scope::World, "shared", "1").await;
    save(&mut author, Scope::Room, "local", "2").await;
    for key in [&world_key, &room_key] {
        tokio::time::timeout(WAIT, async {
            while redis.pttl::<_, i64>(key).await.unwrap() == -2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let remaining: i64 = redis.pttl(key).await.unwrap();
            assert!((0..=1500).contains(&remaining), "unexpected TTL {remaining}");
        })
        .await
        .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(1550)).await;
    let (peer, _) = bot_with_ids(&server, LOBBY, "Alice", 50, 50, token, "two", "second").await;
    assert_eq!(value(&peer, "shared"), None);
    assert_eq!(value(&peer, "local"), None);
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn a_world_write_replaces_an_expired_room_override_without_reconnecting() {
    let PlayerFixture { mut redis, state, server, token, world_key, room_key, .. } =
        player_fixture_with_config(config_with_ttl("0.5")).await;
    redis.hset::<_, _, _, ()>(&world_key, "badge", ":1:2").await.unwrap();
    let (mut a, mut first) = bot_with_ids(&server, LOBBY, "A", 50, 50, token.clone(), "a", "first").await;
    let (b, mut second) = bot_with_ids(&server, LOBBY, "B", 180, 50, token, "b", "second").await;
    let observer = create("test", Claims { identifier: "observer".into(), ..Default::default() });
    let (_viewer, mut live) = bot_with_ids(&server, LOBBY, "Watcher", 280, 50, observer, "c", "watch").await;
    let badge = |id| {
        move |m: &Incoming| {
            let Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) = m else { return None };
            let variable = d.details.as_ref()?.set_variable.as_ref()?;
            (d.user_id == id && variable.name == "badge").then(|| variable.value.clone())
        }
    };
    save(&mut a, Scope::Room, "badge", "3").await;
    for (id, inbox) in [(b.user_id, &mut second), (a.user_id, &mut first)] {
        assert_eq!(inbox.expect(WAIT, badge(id)).await.unwrap(), "3");
        assert_eq!(live.expect(WAIT, badge(id)).await.unwrap(), "");
        inbox.clear();
    }
    live.clear();
    tokio::time::timeout(WAIT, state.redis.drain()).await.unwrap();
    tokio::time::timeout(WAIT, async {
        while redis.hexists::<_, _, bool>(&room_key, "badge").await.unwrap() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    a.send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
        set_variable: Some(pb::SetPlayerVariableMessage {
            scope: Scope::World as i32,
            name: "badge".into(),
            value: "7".into(),
            public: true,
            persist: true,
            ..Default::default()
        }),
        ..Default::default()
    }))
    .await
    .unwrap();
    for (id, inbox) in [(a.user_id, &mut first), (b.user_id, &mut second)] {
        assert_eq!(inbox.expect(WAIT, badge(id)).await.unwrap(), "7");
        assert_eq!(live.expect(WAIT, badge(id)).await.unwrap(), "7");
    }
}

#[tokio::test]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn deleting_a_room_override_never_republishes_an_expired_world_value() {
    let PlayerFixture { mut redis, state, server, token, world_key, room_key, .. } =
        player_fixture_with_config(config_with_ttl("0.5")).await;
    redis.hset::<_, _, _, ()>(&room_key, "badge", ":0:3").await.unwrap();
    let (mut a, mut first) = bot_with_ids(&server, LOBBY, "A", 50, 50, token.clone(), "a", "first").await;
    let (mut b, mut second) = bot_with_ids(&server, LOBBY, "B", 180, 50, token, "b", "second").await;
    let observer = create("test", Claims { identifier: "observer".into(), ..Default::default() });
    let (_watcher, mut live) = bot_with_ids(&server, LOBBY, "Watcher", 280, 50, observer.clone(), "c", "watch").await;
    let badge = |id| {
        move |m: &Incoming| {
            let Incoming::Sub(Sub::PlayerDetailsUpdatedMessage(d)) = m else { return None };
            let variable = d.details.as_ref()?.set_variable.as_ref()?;
            (d.user_id == id && variable.name == "badge").then(|| variable.value.clone())
        }
    };
    a.send(pb::client_to_server_message::Message::SetPlayerDetailsMessage(pb::SetPlayerDetailsMessage {
        set_variable: Some(pb::SetPlayerVariableMessage {
            scope: Scope::World as i32,
            name: "badge".into(),
            value: "7".into(),
            public: true,
            persist: true,
            ttl: Some(60),
        }),
        ..Default::default()
    }))
    .await
    .unwrap();
    assert_eq!(first.expect(WAIT, badge(a.user_id)).await.unwrap(), "3");
    first.clear();
    tokio::time::timeout(WAIT, state.redis.drain()).await.unwrap();
    assert!(redis.hget::<_, _, String>(&world_key, "badge").await.unwrap().ends_with(":1:7"));
    tokio::time::timeout(WAIT, async {
        while redis.hexists::<_, _, bool>(&world_key, "badge").await.unwrap() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    save(&mut b, Scope::Room, "badge", "").await;
    for (id, inbox) in [(a.user_id, &mut first), (b.user_id, &mut second)] {
        assert_eq!(inbox.expect(WAIT, badge(id)).await.unwrap(), "");
    }
    let (late_player, mut late) = bot_with_ids(&server, LOBBY, "Late", 500, 50, observer, "e", "late").await;
    for id in [a.user_id, b.user_id] {
        late.expect(WAIT, |m| {
            matches!(m, Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id==id && !u.variables.contains_key("badge"))
                .then_some(())
        })
        .await
        .unwrap();
    }
    live.expect(WAIT, |m| {
        matches!(m, Incoming::Sub(Sub::UserJoinedMessage(u)) if u.user_id == late_player.user_id).then_some(())
    })
    .await
    .unwrap();
    assert!(live.seen().iter().all(|m| badge(a.user_id)(m).is_none() && badge(b.user_id)(m).is_none()));
}
