//! Which Matrix rooms a player may enter through an area, and what is left when an entry does not finish.
use crate::harness::{SCREEN, WAIT, answer_to, edit, edit_echo, start_state};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wa_bot::{Bot, Inbox, Options};
use wa_proto::messages::{self as pb, answer_message::Answer, client_to_server_message::Message};
use wa_server::jwt::{Claims, create};
use wa_server::wire::{json_from, json_to};

type AreaEdit = pb::edit_map_message::Message;
type Calls = Arc<parking_lot::Mutex<Vec<String>>>;

/// A map whose areas each hold one chat room, readable by the given tags (everyone when empty).
pub(crate) fn chat_map(rooms: &[(&str, &[&str])]) -> String {
    let areas: Vec<Value> = rooms
        .iter()
        .enumerate()
        .map(|(n, (room, tags))| {
            json!({"id":format!("a{n}"),"name":"","x":0,"y":0,"width":320,"height":320,"visible":true,"properties":[
                {"id":format!("c{n}"),"type":"matrixRoomPropertyData","shouldOpenAutomatically":false,
                 "displayName":"Lobby","serverData":{"matrixRoomId":room}},
                {"id":format!("r{n}"),"type":"restrictedRightsPropertyData","readTags":tags,"writeTags":[]}]})
        })
        .collect();
    json!({"version":"1.0.0","mapUrl":"./t.tmj","entities":{},"entityCollections":[],"areas":areas}).to_string()
}

pub(crate) fn storage(maps: &[(&str, String)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wa-chat-areas-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, map) in maps {
        std::fs::write(dir.join(name), map).unwrap();
    }
    dir
}

/// Synapse with one outcome per room: `!hang:d` never answers an invitation, `!lost:d` loses the answer, and
/// `!refused:d` refuses it. Nobody is a member of the last two.
async fn synapse(domain: &str) -> (String, Calls) {
    let calls = Calls::default();
    let log = calls.clone();
    let domain = domain.to_owned();
    let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let log = log.clone();
        let domain = domain.clone();
        async move {
            let call = format!("{} {}", request.method(), request.uri().path());
            let body = axum::body::to_bytes(request.into_body(), 1 << 20).await.unwrap();
            log.lock().push(format!("{call} {}", String::from_utf8_lossy(&body)));
            if call.ends_with("!hang:d/invite") {
                std::future::pending::<()>().await;
            }
            let (status, answer) = match call.as_str() {
                c if c.contains("/directory/room/") => (200, json!({"room_id":"!folder:d"})),
                c if c.ends_with("/m.space.child/!removed:d") => (200, json!({"sender":"@admin:d","content":{}})),
                c if c.ends_with("/m.space.child/!foreign:d") => {
                    (200, json!({"sender":"@else:d","content":{"via":["d"]}}))
                }
                c if c.contains("/m.space.child/") => {
                    (200, json!({"sender":format!("@admin:{domain}"),"content":{"via":[domain]}}))
                }
                c if c.ends_with("!lost:d/invite") => (502, json!({})),
                c if c.ends_with("!lost:d/kick") || c.ends_with("!refused:d/invite") => {
                    (403, json!({"errcode":"M_FORBIDDEN"}))
                }
                c if c.contains("/state/m.room.member/") => (404, json!({"errcode":"M_NOT_FOUND"})),
                c if c.ends_with("/m.room.power_levels") => (200, json!({"users":{"@admin:d":100}})),
                _ => (200, json!({})),
            };
            (axum::http::StatusCode::from_u16(status).unwrap(), axum::Json(answer))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, calls)
}

async fn server(synapse: &str, storage: &std::path::Path, extra: &[(&str, &str)]) -> String {
    let mut settings = vec![
        ("SECRET_KEY", "test"),
        ("MATRIX_API_URI", synapse),
        ("MATRIX_ADMIN_USER", "admin"),
        ("MATRIX_ADMIN_ACCESS_TOKEN", "fixture"),
        ("MATRIX_DOMAIN", "d"),
        ("STORAGE_DIRECTORY", storage.to_str().unwrap()),
    ];
    settings.extend(extra);
    start_state(&settings).await.0
}

async fn player(server: &str, map: &str, chat_id: &str, tags: &[&str]) -> (Bot, Inbox) {
    let claims = Claims {
        identifier: format!("{chat_id}@test"),
        tags: Some(tags.iter().map(|tag| (*tag).to_owned()).collect()),
        ..Default::default()
    };
    let options = Options {
        server: server.into(),
        room_url: format!("http://play.test/~/{map}"),
        name: "Alice".into(),
        x: 100,
        y: 100,
        viewport: SCREEN,
        availability: 1,
        token: Some(create("test", claims)),
        tab_id: None,
        connection_id: None,
    };
    let (bot, stream) = Bot::connect_with_chat_id(options, chat_id).await.unwrap();
    (bot, Inbox::spawn(stream))
}

async fn request(bot: &mut Bot, room: &str) -> i32 {
    bot.query(pb::query_message::Query::EnterChatRoomAreaQuery(pb::EnterChatRoomAreaQuery { room_id: room.into() }))
        .await
        .unwrap()
}

/// Whether the server let the player in.
async fn enters((bot, inbox): &mut (Bot, Inbox), room: &str) -> bool {
    let query = request(bot, room).await;
    match inbox.expect(WAIT, answer_to(query)).await.unwrap() {
        Answer::EnterChatRoomAreaAnswer(_) => true,
        Answer::Error(_) => false,
        other => panic!("{other:?}"),
    }
}

async fn eventually(what: &str, mut done: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(WAIT * 2, async {
        while !done().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

fn sent(calls: &Calls, request: &str) -> usize {
    calls.lock().iter().filter(|call| call.contains(request)).count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn area_entries_require_a_current_link_from_the_server_account() {
    let (synapse, calls) = synapse("d").await;
    let storage = storage(&[("here.wam", chat_map(&[("!removed:d", &[]), ("!foreign:d", &[])]))]);
    let server = server(&synapse, &storage, &[]).await;
    let mut visitor = player(&server, "here.wam", "@visitor:d", &[]).await;
    for room in ["!removed:d", "!foreign:d"] {
        assert!(!enters(&mut visitor, room).await);
    }
    assert_eq!(sent(&calls, "/invite"), 0);
    std::fs::remove_dir_all(storage).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn players_enter_only_the_chat_rooms_of_areas_they_can_access_on_their_map() {
    let (synapse, calls) = synapse("d").await;
    let storage = storage(&[
        ("here.wam", chat_map(&[("!open:d", &[]), ("!staff:d", &["staff"])])),
        ("there.wam", chat_map(&[("!there:d", &[])])),
    ]);
    let server = server(&synapse, &storage, &[]).await;
    let mut visitor = player(&server, "here.wam", "@visitor:d", &["admin"]).await;
    assert!(enters(&mut visitor, "!open:d").await);
    for room in ["!staff:d", "!there:d", "!undeclared:d", ""] {
        assert!(!enters(&mut visitor, room).await, "{room}");
    }
    let rooms = calls.lock().iter().filter(|call| call.contains("/rooms/") && !call.contains("!open:d")).count();
    assert_eq!(rooms, 0, "{:?}", calls.lock());

    let mut staff = player(&server, "here.wam", "@staff:d", &["staff"]).await;
    assert!(enters(&mut staff, "!staff:d").await);
    // A refused room leaves the rooms already entered alone.
    assert!(!enters(&mut staff, "!there:d").await);
    assert_eq!(sent(&calls, "/kick"), 0);
    visitor.0.close().await;
    staff.0.close().await;
    std::fs::remove_dir_all(storage).unwrap();
}

/// Sends a map edit and returns the area properties and server data flag that everyone gets back.
async fn edit_area((bot, inbox): &mut (Bot, Inbox), id: &str, message: AreaEdit) -> (Vec<Value>, Option<bool>) {
    bot.send(edit(id, message)).await.unwrap();
    let echo = inbox.expect(WAIT, |m| edit_echo(m).filter(|command| command.id == id).cloned()).await.unwrap();
    let (properties, flag) = match echo.edit_map_message.unwrap().message.unwrap() {
        AreaEdit::CreateAreaMessage(area) => (area.properties, area.modify_server_data),
        AreaEdit::ModifyAreaMessage(area) => (area.properties, area.modify_server_data),
        other => panic!("{other:?}"),
    };
    (properties.iter().map(json_from).collect(), flag)
}

fn create_area(id: &str, properties: &[Value]) -> AreaEdit {
    AreaEdit::CreateAreaMessage(pb::CreateAreaMessage {
        id: id.into(),
        width: 32,
        height: 32,
        properties: properties.iter().map(json_to).collect(),
        ..Default::default()
    })
}

fn modify_area(id: &str, properties: &[Value]) -> AreaEdit {
    AreaEdit::ModifyAreaMessage(pb::ModifyAreaMessage {
        id: id.into(),
        modify_properties: Some(true),
        properties: properties.iter().map(json_to).collect(),
        ..Default::default()
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_map_edit_keeps_the_chat_rooms_the_server_assigned() {
    let (synapse, calls) = synapse("d").await;
    let hook = "http://play.test/roomArea";
    let mut map: Value =
        serde_json::from_str(&chat_map(&[("!plain:d", &[]), ("!hooked:d", &[]), ("!moved:d", &[])])).unwrap();
    for area in [1, 2] {
        map["areas"][area]["properties"][0]["resourceUrl"] = hook.into();
    }
    let storage = storage(&[("here.wam", map.to_string())]);
    let extra =
        [("ENABLE_MAP_EDITOR", "true"), ("MAP_EDITOR_ALLOW_ALL_USERS", "true"), ("PUSHER_URL", "http://play.test")];
    let server = server(&synapse, &storage, &extra).await;
    let mut editor = player(&server, "here.wam", "@editor:d", &["admin"]).await;
    let chat = |id: &str, room: &str| {
        json!({"id":id,"type":"matrixRoomPropertyData","shouldOpenAutomatically":false,
            "displayName":"Lobby","serverData":{"matrixRoomId":room}})
    };
    let (mut opened, mut flags) = (Vec::new(), Vec::new());

    // A new area gets its room from the hook only.
    let mut blank = chat("n1", "!blank:d");
    blank["resourceUrl"] = "".into();
    for (id, property) in [("new", chat("n0", "!new:d")), ("blank", blank)] {
        let (properties, changed) = edit_area(&mut editor, id, create_area(id, &[property])).await;
        flags.push(changed);
        if !properties[0]["serverData"]["matrixRoomId"].is_null() {
            opened.push(id);
        }
    }
    // An existing property keeps its own room, with or without a hook, and even when nothing else changes.
    let mut hooked = chat("c1", "!renamed:d");
    hooked["resourceUrl"] = hook.into();
    hooked["displayName"] = "Hall".into();
    for (area, property, room) in [("a0", chat("c0", "!other:d"), "!plain:d"), ("a1", hooked, "!hooked:d")] {
        let (properties, changed) = edit_area(&mut editor, area, modify_area(area, &[property])).await;
        flags.push(changed);
        if properties[0]["serverData"]["matrixRoomId"] != room {
            opened.push(area);
        }
    }
    // A property that is new to the area, or that leaves its hook, has no room to keep.
    let placeholder = json!({"id":"s","type":"silent","serverData":{"matrixRoomId":"!typed:d"}});
    edit_area(&mut editor, "placeholder", modify_area("new", &[placeholder])).await;
    for (step, area, property) in [
        ("typed", "new", chat("s", "!typed:d")),
        ("added", "blank", chat("n2", "!added:d")),
        ("moved", "a2", chat("c2", "!elsewhere:d")),
    ] {
        let (properties, _) = edit_area(&mut editor, step, modify_area(area, &[property])).await;
        if !properties[0]["serverData"]["matrixRoomId"].is_null() {
            opened.push(step);
        }
    }
    assert!(opened.is_empty(), "edits assigned a chat room: {opened:?}");
    // The editor needs to know that its own copy is out of date.
    assert_eq!(flags, [Some(true); 4]);

    for room in ["!new:d", "!blank:d", "!other:d", "!renamed:d", "!typed:d", "!added:d", "!elsewhere:d"] {
        assert!(!enters(&mut editor, room).await, "{room}");
        assert_eq!(sent(&calls, room), 0, "{:?}", calls.lock());
    }
    for room in ["!plain:d", "!hooked:d"] {
        assert!(enters(&mut editor, room).await, "{room}");
    }
    assert_eq!(sent(&calls, r#"!hooked:d/state/m.room.name {"name":"Hall"}"#), 1, "{:?}", calls.lock());
    editor.0.close().await;
    std::fs::remove_dir_all(storage).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_server_account_never_enters_or_leaves_an_area_room_as_a_player() {
    let (synapse, calls) = synapse("d").await;
    let storage = storage(&[("here.wam", chat_map(&[("!open:d", &[]), ("!next:d", &[])]))]);
    let server = server(&synapse, &storage, &[]).await;
    let mut player = player(&server, "here.wam", "@admin:d", &[]).await;
    let leave = || Message::LeaveChatRoomAreaMessage(pb::LeaveChatRoomAreaMessage { room_id: "!open:d".into() });
    let account = |chat_id: &str| {
        Message::UpdateChatIdMessage(pb::UpdateChatIdMessage { email: String::new(), chat_id: chat_id.into() })
    };
    assert!(!enters(&mut player, "!open:d").await);
    player.0.send(leave()).await.unwrap();
    // The same socket works again once it declares a player account.
    player.0.send(account("@alice:d")).await.unwrap();
    assert!(enters(&mut player, "!open:d").await);
    player.0.send(account("@admin:d")).await.unwrap();
    assert!(!enters(&mut player, "!open:d").await);
    player.0.send(leave()).await.unwrap();
    assert!(!enters(&mut player, "!next:d").await);
    assert_eq!(sent(&calls, r#""user_id":"@admin:d""#), 0, "{:?}", calls.lock());
    player.0.close().await;
    std::fs::remove_dir_all(storage).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invitation_without_an_answer_is_withdrawn() {
    let (synapse, calls) = synapse("d").await;
    let storage = storage(&[("here.wam", chat_map(&[("!lost:d", &[]), ("!refused:d", &[])]))]);
    let server = server(&synapse, &storage, &[]).await;
    let mut player = player(&server, "here.wam", "@alice:d", &[]).await;
    assert!(!enters(&mut player, "!refused:d").await);
    assert!(!enters(&mut player, "!lost:d").await);
    eventually("the unconfirmed invitation was left behind", async || sent(&calls, "!lost:d/kick") == 1).await;
    // Synapse then says the player is not a member, so there is nothing more to withdraw.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(sent(&calls, "!lost:d/kick"), 1);
    assert_eq!(sent(&calls, "!refused:d/kick"), 0);
    player.0.close().await;
    std::fs::remove_dir_all(storage).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
async fn an_interrupted_entry_is_cleaned_up_by_another_replica() {
    use redis::AsyncCommands;
    let port = std::env::var("WA_TEST_REDIS_PORT").unwrap();
    let mut redis =
        redis::Client::open(format!("redis://127.0.0.1:{port}")).unwrap().get_connection_manager().await.unwrap();
    // Each run owns its keys: they are scoped by Matrix domain.
    let domain = uuid::Uuid::new_v4().to_string();
    let prefix = format!("wa:matrix:v1:{{{domain}}}");
    let extra = [("REDIS_HOST", "127.0.0.1"), ("REDIS_PORT", port.as_str()), ("MATRIX_DOMAIN", domain.as_str())];
    let (synapse, calls) = synapse(&domain).await;
    let storage = storage(&[("here.wam", chat_map(&[("!hang:d", &[]), ("!lost:d", &[]), ("!refused:d", &[])]))]);
    let first = server(&synapse, &storage, &extra).await;
    let _second = server(&synapse, &storage, &extra).await;

    let mut player_a = player(&first, "here.wam", "@alice:d", &[]).await;
    assert!(!enters(&mut player_a, "!refused:d").await);
    assert!(!redis.exists::<_, bool>(format!("{prefix}:room:!refused:d")).await.unwrap());
    assert!(!enters(&mut player_a, "!lost:d").await);
    eventually("the unconfirmed invitation was left behind", async || sent(&calls, "!lost:d/kick") == 1).await;
    let lost = format!("{prefix}:room:!lost:d");
    eventually("the withdrawn invitation stays pending", async || !redis.exists::<_, bool>(&lost).await.unwrap()).await;

    // The replica stops while Synapse handles the invitation, then its lock expires.
    request(&mut player_a.0, "!hang:d").await;
    eventually("no invitation", async || sent(&calls, "!hang:d/invite") == 1).await;
    redis.del::<_, ()>(format!("{prefix}:lock:!hang:d")).await.unwrap();
    eventually("the interrupted invitation was left behind", async || sent(&calls, "!hang:d/kick") >= 1).await;
    player_a.0.close().await;
    std::fs::remove_dir_all(storage).unwrap();
}
