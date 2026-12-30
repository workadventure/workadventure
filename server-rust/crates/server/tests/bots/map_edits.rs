use crate::harness::*;
use std::time::Duration;
use wa_bot::{Incoming, Sub, Top};
use wa_proto::messages as pb;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn map_edits_reach_the_room_and_the_file_and_only_replaced_wams_refresh() {
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-maps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let wam = r#"{"version":"1.0.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(dir.join("maps/t.wam"), wam).unwrap();
    std::fs::write(dir.join("maps/u.wam"), wam).unwrap();
    std::fs::write(dir.join("maps/old.png"), "x").unwrap();
    let (server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("ENABLE_BASIC_AUTHENTICATION", "true"),
        ("AUTHENTICATION_USER", "john"),
        ("AUTHENTICATION_PASSWORD", "pw"),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut ib) = bot(&server, room, "Bob", 3000, 3000).await;

    // A created area comes back to everyone, the sender included, under its id.
    let area = pb::CreateAreaMessage {
        id: "area-1".into(),
        x: 32,
        y: 64,
        width: 96,
        height: 64,
        name: String::new(),
        properties: vec![],
        modify_server_data: None,
    };
    alice.send(edit("cmd-1", E::CreateAreaMessage(area.clone()))).await.unwrap();
    for inbox in [&mut ia, &mut ib] {
        inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "cmd-1").map(|_| ())).await.unwrap();
    }
    // A refused command (the area exists): an error, to the sender only.
    alice.send(edit("cmd-2", E::CreateAreaMessage(area))).await.unwrap();
    let error = ia
        .expect(WAIT, |m| {
            edit_echo(m).filter(|c| c.id == "cmd-2").and_then(|c| {
                match c.edit_map_message.as_ref()?.message.as_ref()? {
                    E::ErrorCommandMessage(e) => Some(e.reason.clone()),
                    _ => None,
                }
            })
        })
        .await
        .unwrap();
    assert!(error.contains("Could not execute CreateArea"), "{error}");
    assert!(ib.seen().iter().all(|m| edit_echo(m).is_none_or(|c| c.id != "cmd-2")));

    // The file is saved, migrated, with the area; served with CORS, a missing one is a 404.
    let http = reqwest::Client::new();
    let mut saved = serde_json::Value::Null;
    for _ in 0..50 {
        let r = http.get(format!("{maps}/maps/t.wam")).send().await.unwrap();
        assert_eq!(r.headers()["access-control-allow-origin"], "*");
        saved = r.json().await.unwrap();
        if saved["lastCommandId"] == "cmd-1" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(saved["version"], "2.1.0");
    assert_eq!(saved["areas"][0]["id"], "area-1");
    assert_eq!(saved["areas"][0]["visible"], true);
    let missing = http.get(format!("{maps}/maps/nope.wam")).send().await.unwrap();
    assert_eq!(missing.status(), 404);

    // Both rooms are active, but only u.wam is present in the ZIP.
    let (_owner, mut replaced) = bot(&server, "http://play.test/~/maps//%75.wam", "Chris", 100, 100).await;
    let zip = zip_of(&[("maps/t.tmj", TILED_MAP), ("maps/u.wam", wam), ("maps/assets/module.wasm", EMPTY_WASM)]);
    let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
    body.extend_from_slice(&zip);
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    let post = |auth: bool| {
        let request = http
            .post(format!("{maps}/upload"))
            .header("content-type", "multipart/form-data; boundary=XyZ")
            .body(body.clone());
        if auth { request.basic_auth("john", Some("pw")) } else { request }
    };
    assert_eq!(post(false).send().await.unwrap().status(), 401);
    let uploaded = post(true).send().await.unwrap();
    assert_eq!(uploaded.status(), 200, "{:?}", uploaded.text().await);
    replaced.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
    // An edit echo is a barrier for earlier room notifications. Reuse the existing area to avoid a new write.
    let duplicate = pb::CreateAreaMessage { id: "area-1".into(), width: 32, height: 32, ..Default::default() };
    alice.send(edit("cmd-after-zip", E::CreateAreaMessage(duplicate))).await.unwrap();
    ia.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "cmd-after-zip").map(|_| ())).await.unwrap();
    assert!(!ia.seen().iter().any(|m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_)))));
    assert!(!dir.join("maps/old.png").exists());
    assert!(dir.join("maps/u.wam").exists());
    let module = format!("{maps}/maps/assets/module.wasm");
    let get = http.get(&module).send().await.unwrap().error_for_status().unwrap();
    assert_eq!(get.headers()["content-type"], "application/wasm");
    assert_eq!(get.bytes().await.unwrap().as_ref(), EMPTY_WASM.as_bytes());
    let head = http.head(module).send().await.unwrap().error_for_status().unwrap();
    assert_eq!(head.headers()["content-type"], "application/wasm");
    // The TMJ-only update preserves t.wam and its edits.
    let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("maps/t.wam")).unwrap()).unwrap();
    assert_eq!(kept["areas"][0]["id"], "area-1");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_visitor_claims_a_legacy_desk_and_peers_receive_the_stored_properties() {
    use pb::edit_map_message::Message as E;
    use serde_json::json;
    use wa_server::jwt::{Claims, create};
    let dir = std::env::temp_dir().join(format!("wa-claim-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut personal = json!({"id":"p","type":"personalAreaPropertyData","accessClaimMode":"dynamic","ownerId":null});
    let lock = json!({"id":"lock","type":"lockableAreaPropertyData","allowedTags":["staff"],"locked":false});
    let map = json!({
        "version":"2.1.0","mapUrl":"./room.tmj","entities":{},"entityCollections":[],
        "areas":[{"id":"desk","x":0,"y":0,"width":100,"height":100,"visible":true,"name":"Desk","properties":[personal,lock]}]
    });
    let path = dir.join("room.wam");
    std::fs::write(&path, map.to_string()).unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
    ])
    .await;
    let room = "http://play.test/~/room.wam";
    let token = create("test", Claims { identifier: "alice".into(), ..Default::default() });
    let (mut alice, mut sender) = bot_with_ids(&server, room, "Alice", 50, 50, token, "desk", "first").await;
    let (_bob, mut peer) = bot(&server, room, "Bob", 500, 500).await;
    personal["ownerId"] = json!("alice");
    let mut normalized = lock.clone();
    normalized.as_object_mut().unwrap().remove("locked");
    let update = pb::ModifyAreaMessage {
        id: "desk".into(),
        name: Some("Alice's desk".into()),
        modify_properties: Some(true),
        properties: [&personal, &normalized].into_iter().map(wa_server::wire::json_to).collect(),
        ..Default::default()
    };
    alice.send(edit("claim", E::ModifyAreaMessage(update))).await.unwrap();
    for inbox in [&mut sender, &mut peer] {
        let echo = inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "claim").cloned()).await.unwrap();
        let Some(E::ModifyAreaMessage(area)) = echo.edit_map_message.and_then(|m| m.message) else {
            panic!("expected a successful desk claim");
        };
        assert_eq!(area.name.as_deref(), Some("Alice's desk"));
        assert_eq!(wa_server::wire::json_from(&area.properties[0])["ownerId"], "alice");
        assert_eq!(wa_server::wire::json_from(&area.properties[1]), lock);
    }
    tokio::time::timeout(WAIT, async {
        loop {
            let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            if saved["lastCommandId"] == "claim" {
                assert_eq!(saved["areas"][0]["properties"][0]["ownerId"], "alice");
                assert_eq!(saved["areas"][0]["properties"][1], lock);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn migrated_lock_ids_survive_an_edit_and_address_the_same_lock_for_late_joiners() {
    use pb::edit_map_message::Message as E;
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("wa-legacy-lock-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let properties = json!([
        {"id":"call-lock-2","type":"silent"},
        {"id":"call","type":"livekitRoomProperty","roomName":"meeting"},
        {"id":"call-lock","type":"start"}
    ]);
    let map = json!({
        "version":"2.0.0","mapUrl":"./room.tmj","entities":{},"entityCollections":[],
        "areas":[{"id":"a","x":0,"y":0,"width":100,"height":100,"visible":true,"name":"A","properties":properties}]
    });
    std::fs::write(dir.join("maps/room.wam"), map.to_string()).unwrap();
    let (server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let room = "http://play.test/~/maps/room.wam";
    let (mut editor, mut inbox) = bot(&server, room, "Editor", 50, 50).await;
    let rename = pb::ModifyAreaMessage { id: "a".into(), name: Some("Office".into()), ..Default::default() };
    editor.send(edit("rename", E::ModifyAreaMessage(rename))).await.unwrap();
    inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "rename").map(|_| ())).await.unwrap();
    let http = reqwest::Client::new();
    let saved = tokio::time::timeout(WAIT, async {
        loop {
            let doc = http
                .get(format!("{maps}/maps/room.wam"))
                .send()
                .await
                .unwrap()
                .json::<serde_json::Value>()
                .await
                .unwrap();
            if doc["lastCommandId"] == "rename" {
                break doc;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let mut expected = properties;
    expected.as_array_mut().unwrap().push(json!({"id":"call-lock-3","type":"lockableAreaPropertyData"}));
    assert_eq!(saved["areas"][0]["properties"], expected);
    editor
        .send(pb::client_to_server_message::Message::SetAreaPropertyVariableMessage(
            pb::SetAreaPropertyVariableMessage {
                area_id: "a".into(),
                property_id: "call-lock-3".into(),
                key: "lock".into(),
                value: "true".into(),
            },
        ))
        .await
        .unwrap();
    inbox
        .expect(WAIT, |m| match m {
            Incoming::Sub(Sub::AreaPropertyVariableMessage(v))
                if v.property_id == "call-lock-3" && v.value == "true" =>
            {
                Some(())
            }
            _ => None,
        })
        .await
        .unwrap();
    let (late, _) = bot(&server, room, "Late", 400, 400).await;
    assert!(
        late.joined
            .area_property_variable
            .iter()
            .any(|v| v.area_id == "a" && v.property_id == "call-lock-3" && v.key == "lock" && v.value == "true")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn deleting_a_locked_area_unlocks_live_clients_and_undo_starts_without_a_stale_lock() {
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-lock-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let map = wa_core::wam::Wam::fresh("./t.tmj", b"{}");
    std::fs::write(dir.join("maps/t.wam"), map.to_json()).unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut editor, _) = bot(&server, room, "Editor", 50, 50).await;
    let (mut observer, mut inbox) = bot(&server, room, "Observer", 400, 400).await;
    let area = pb::CreateAreaMessage {
        id: "office".into(),
        width: 100,
        height: 100,
        properties: vec![wa_server::wire::json_to(&serde_json::json!({"id":"door","type":"lockableAreaPropertyData"}))],
        ..Default::default()
    };
    let created = |id: &'static str| {
        move |m: &Incoming| {
            let echo = edit_echo(m)?;
            (echo.id == id && matches!(echo.edit_map_message.as_ref()?.message.as_ref()?, E::CreateAreaMessage(_)))
                .then_some(())
        }
    };
    let lock = |m: &Incoming| match m {
        Incoming::Sub(Sub::AreaPropertyVariableMessage(v))
            if v.area_id == "office" && v.property_id == "door" && v.key == "lock" =>
        {
            Some(v.value.clone())
        }
        _ => None,
    };
    editor.send(edit("create", E::CreateAreaMessage(area.clone()))).await.unwrap();
    inbox.expect(WAIT, created("create")).await.unwrap();
    let lock_door = || {
        pb::client_to_server_message::Message::SetAreaPropertyVariableMessage(pb::SetAreaPropertyVariableMessage {
            area_id: "office".into(),
            property_id: "door".into(),
            key: "lock".into(),
            value: "true".into(),
        })
    };
    editor.send(lock_door()).await.unwrap();
    assert_eq!(inbox.expect(WAIT, lock).await.unwrap(), "true");
    inbox.clear();

    // Replace the editor with the observer in one move. The headcount stays at one.
    let moved = pb::ModifyAreaMessage { id: "office".into(), x: Some(350), y: Some(350), ..Default::default() };
    editor.send(edit("move", E::ModifyAreaMessage(moved))).await.unwrap();
    assert_eq!(inbox.expect(WAIT, lock).await.unwrap(), "false");
    inbox.clear();
    observer.send(lock_door()).await.unwrap();
    assert_eq!(inbox.expect(WAIT, lock).await.unwrap(), "true");
    inbox.clear();
    editor.send(edit("delete", E::DeleteAreaMessage(pb::DeleteAreaMessage { id: "office".into() }))).await.unwrap();
    assert_eq!(inbox.expect(WAIT, lock).await.unwrap(), "false");
    editor.move_to(300, 300, false, (0, 0, 640, 480)).await.unwrap();
    editor.send(edit("undo", E::CreateAreaMessage(area))).await.unwrap();
    inbox.expect(WAIT, created("undo")).await.unwrap();
    let (late, _) = bot(&server, room, "Late", 500, 500).await;
    assert!(late.joined.area_property_variable.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn the_room_goes_on_during_a_slow_upload_and_the_edits_keep_their_order() {
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-slow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let map = wa_core::wam::Wam::fresh("./t.tmj", b"{}");
    std::fs::write(dir.join("maps/t.wam"), map.to_json()).unwrap();
    let (server, _maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut alice, _ia) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut ib) = bot(&server, room, "Bob", 200, 200).await;
    let a = alice.user_id;

    let office = pb::CreateAreaMessage {
        id: "office".into(),
        x: 50,
        y: 50,
        width: 100,
        height: 100,
        properties: vec![wa_server::wire::json_to(&serde_json::json!({"id":"door","type":"lockableAreaPropertyData"}))],
        ..Default::default()
    };
    alice.send(edit("office", E::CreateAreaMessage(office))).await.unwrap();
    ib.expect(WAIT, |m| (edit_echo(m)?.id == "office").then_some(())).await.unwrap();
    let lock = |m: &Incoming| match m {
        Incoming::Sub(Sub::AreaPropertyVariableMessage(v))
            if v.area_id == "office" && v.property_id == "door" && v.key == "lock" =>
        {
            Some(v.value.clone())
        }
        _ => None,
    };
    alice
        .send(pb::client_to_server_message::Message::SetAreaPropertyVariableMessage(
            pb::SetAreaPropertyVariableMessage {
                area_id: "office".into(),
                property_id: "door".into(),
                key: "lock".into(),
                value: "true".into(),
            },
        ))
        .await
        .unwrap();
    assert_eq!(ib.expect(WAIT, lock).await.unwrap(), "true");
    ib.clear();

    // The disk hangs: the custom entity cannot be written.
    let disk = state.storage.hold_writes().await;
    let upload = pb::UploadEntityMessage {
        file: vec![1, 2, 3].into(),
        id: "entity-1".into(),
        name: "Lamp".into(),
        image_path: "lamp.png".into(),
        ..Default::default()
    };
    alice.send(edit("cmd-upload", E::UploadEntityMessage(upload))).await.unwrap();
    let area = pb::CreateAreaMessage { id: "area-1".into(), x: 0, y: 0, width: 32, height: 32, ..Default::default() };
    alice.send(edit("cmd-area", E::CreateAreaMessage(area))).await.unwrap();
    // The office is temporarily vacant between the two queued edits.
    for (id, x) in [("away", 400), ("back", 50)] {
        let moved = pb::ModifyAreaMessage { id: "office".into(), x: Some(x), ..Default::default() };
        alice.send(edit(id, E::ModifyAreaMessage(moved))).await.unwrap();
    }
    // Meanwhile the room still delivers moves.
    alice.move_to(130, 100, true, SCREEN).await.unwrap();
    ib.expect(WAIT, |m| match m {
        Incoming::Sub(Sub::UserMovedMessage(u)) if u.user_id == a && u.position.as_ref()?.x == 130 => Some(()),
        _ => None,
    })
    .await
    .unwrap();
    assert!(ib.seen().iter().all(|m| edit_echo(m).is_none()), "no edit may pass the one waiting for the disk");

    // The disk comes back: the upload, then the area, in that order, owner set by the server.
    drop(disk);
    let ids = ib
        .expect(WAIT, {
            let mut ids = Vec::new();
            move |m| {
                ids.extend(edit_echo(m).map(|c| c.id.clone()));
                (ids.len() == 4).then(|| ids.clone())
            }
        })
        .await
        .unwrap();
    assert_eq!(ids, ["cmd-upload", "cmd-area", "away", "back"]);
    assert_eq!(ib.seen().iter().filter_map(lock).collect::<Vec<_>>(), ["false"]);
    let (late, _) = bot(&server, room, "Late", 500, 500).await;
    assert!(
        late.joined
            .area_property_variable
            .iter()
            .any(|v| v.area_id == "office" && v.property_id == "door" && v.key == "lock" && v.value == "false")
    );
    let owner = ib.seen().iter().find_map(|m| match edit_echo(m)?.edit_map_message.as_ref()?.message.as_ref()? {
        E::UploadEntityMessage(u) => u.owner_id.clone(),
        _ => None,
    });
    assert!(owner.is_some_and(|o| !o.is_empty()));
    assert!(dir.join("assets/entities/lamp.png").exists());
    // The asset upload advances the replay cursor even though it does not rewrite the WAM.
    let upload = pb::UploadEntityMessage {
        file: vec![4, 5, 6].into(),
        id: "entity-2".into(),
        name: "Desk".into(),
        image_path: "desk.png".into(),
        ..Default::default()
    };
    alice.send(edit("cmd-desk", E::UploadEntityMessage(upload))).await.unwrap();
    let echoed = ib.expect(WAIT, |m| edit_echo(m).filter(|cmd| cmd.id == "cmd-desk").cloned()).await.unwrap();
    assert_eq!(replay_edits(&server, room, Some("back")).await, [echoed]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn live_edits_apply_editor_defaults_before_delivery_replay_and_save() {
    use pb::edit_map_message::Message as E;
    use serde_json::json;
    use wa_server::wire::{json_from, json_to};

    // The resource receives resolved defaults but returns only its own changes and required fields.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let resource = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(|axum::Json(property): axum::Json<serde_json::Value>| async move {
            axum::Json(json!({
                "type":"listenerMegaphone", "id":"listen", "speakerZoneName":"host",
                "serverData":{"hand":property["raiseHandEnabled"]}
            }))
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = std::env::temp_dir().join(format!("wa-defaults-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let path = dir.join("maps/t.wam");
    std::fs::write(&path, wa_core::wam::Wam::fresh("./t.tmj", b"{}").to_json()).unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "true"),
        ("WHITELISTED_RESOURCE_URLS", &resource),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut alice, mut a) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut b) = bot(&server, room, "Bob", 200, 100).await;
    let area = E::CreateAreaMessage(pb::CreateAreaMessage {
        id: "stage".into(),
        width: 32,
        height: 32,
        properties: vec![json_to(
            &json!({"type":"listenerMegaphone","id":"listen","speakerZoneName":"host","resourceUrl":format!("{resource}/hook")}),
        )],
        ..Default::default()
    });
    let desk = E::CreateEntityMessage(pb::CreateEntityMessage {
        id: "desk".into(),
        prefab_id: "desk".into(),
        collection_name: "office".into(),
        properties: vec![json_to(&json!({"type":"openWebsite","id":"link","link":null,"newTab":true}))],
        ..Default::default()
    });
    let update = E::ModifyEntityMessage(pb::ModifyEntityMessage {
        id: "desk".into(),
        modify_properties: Some(true),
        properties: vec![json_to(&json!({"type":"livekitRoomProperty","id":"call","roomName":"desk",
          "livekitRoomConfig":{"startWithAudioMuted":true,"startWithVideoMuted":false,"raiseHandEnabled":false}}))],
        ..Default::default()
    });
    let listener = json!({"type":"listenerMegaphone","id":"listen","speakerZoneName":"host","chatEnabled":false,"allowTalking":false,"raiseHandEnabled":true,"serverData":{"hand":true}});
    let website = json!({"type":"openWebsite","id":"link","link":null,"newTab":true,"application":"website","forceNewTab":false,"hideUrl":false});
    let call = json!({"type":"livekitRoomProperty","id":"call","roomName":"desk",
        "livekitRoomConfig":{"startWithAudioMuted":true,"startWithVideoMuted":false,"raiseHandEnabled":false,"disableChat":false}});
    let mut history = Vec::new();
    for (id, message, expected) in [("area", area, &listener), ("desk", desk, &website), ("call", update, &call)] {
        alice.send(edit(id, message)).await.unwrap();
        let echo = |m: &Incoming| edit_echo(m).filter(|cmd| cmd.id == id).cloned();
        let command = a.expect(WAIT, echo).await.unwrap();
        assert_eq!(b.expect(WAIT, echo).await.unwrap(), command);
        let properties = match command.edit_map_message.as_ref().unwrap().message.as_ref().unwrap() {
            E::CreateAreaMessage(m) => {
                assert_eq!(m.modify_server_data, Some(true));
                &m.properties
            }
            E::CreateEntityMessage(m) => {
                assert_eq!(m.modify_server_data, Some(true));
                &m.properties
            }
            E::ModifyEntityMessage(m) => &m.properties,
            other => panic!("unexpected edit {other:?}"),
        };
        assert_eq!(&json_from(&properties[0]), expected);
        history.push(command);
    }
    assert_eq!(replay_edits(&server, room, None).await, history);
    tokio::time::timeout(WAIT, async {
        loop {
            let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            if doc["lastCommandId"] == "call" {
                assert_eq!(doc["areas"][0]["properties"][0], listener);
                assert_eq!(doc["entities"]["desk"]["properties"][0], call);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn redo_replays_another_editors_entity_before_its_move() {
    use pb::edit_map_message::Message as E;

    let dir = std::env::temp_dir().join(format!("wa-redo-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(dir.join("maps/t.wam"), wa_core::wam::Wam::fresh("./t.tmj", b"{}").to_json()).unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "true"),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut alice, mut a) = bot(&server, room, "Alice", 100, 100).await;
    let (mut bob, mut b) = bot(&server, room, "Bob", 200, 100).await;
    let area =
        E::CreateAreaMessage(pb::CreateAreaMessage { id: "lobby".into(), width: 32, height: 32, ..Default::default() });
    alice.send(edit("area", area.clone())).await.unwrap();
    alice.send(edit("undo", E::DeleteAreaMessage(pb::DeleteAreaMessage { id: "lobby".into() }))).await.unwrap();
    b.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "undo").map(|_| ())).await.unwrap();

    let desk = E::CreateEntityMessage(pb::CreateEntityMessage {
        id: "desk".into(),
        prefab_id: "desk".into(),
        collection_name: "office".into(),
        ..Default::default()
    });
    bob.send(edit("desk", desk)).await.unwrap();
    a.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "desk").map(|_| ())).await.unwrap();

    // Redo resends the original command, including its id.
    alice.send(edit("area", area)).await.unwrap();
    let moved = E::ModifyEntityMessage(pb::ModifyEntityMessage { id: "desk".into(), x: 64, ..Default::default() });
    alice.send(edit("move", moved)).await.unwrap();
    b.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "move").map(|_| ())).await.unwrap();
    let replay = replay_edits(&server, room, Some("area")).await;
    assert_eq!(replay.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["undo", "desk", "area", "move"]);
    alice.close().await;
    bob.close().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn private_documents_follow_the_public_mount_and_tenant_read_tags() {
    let root = std::env::temp_dir().join(format!("wa-docs-{}", uuid::Uuid::new_v4()));
    let team = root.join("team.test");
    std::fs::create_dir_all(team.join("private/files")).unwrap();
    std::fs::write(team.join("private/files/team notes.pdf"), b"team notes").unwrap();
    let wam = serde_json::json!({"areas":[{"properties":[
        {"type":"openFile","link":"https://team.test/storage/private/files/team%20notes.pdf"},
        {"type":"restrictedRightsPropertyData","readTags":["member"]}
    ]}]});
    std::fs::write(team.join("main.wam"), wam.to_string()).unwrap();
    let client = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    for prefix in ["/storage", "/%73torage", ""] {
        let (_, maps) = start_with(&[
            ("SECRET_KEY", "test"),
            ("STORAGE_DIRECTORY", root.to_str().unwrap()),
            ("USE_DOMAIN_NAME_IN_PATH", "true"),
            ("PATH_PREFIX", prefix),
            ("PUBLIC_MAP_STORAGE_URL", "https://team.test/storage"),
        ])
        .await;
        let get = |mount: &str, domain: &str, tag: &str| {
            let token = wa_server::jwt::sign(
                "test",
                &serde_json::json!({
                    "wamUrl":"https://team.test/storage/main.wam","tags":[tag],"exp":wa_server::jwt::now_secs()+60
                }),
            );
            client
                .get(format!("{maps}{mount}/private/files/team%20notes.pdf"))
                .header("x-forwarded-host", domain)
                .query(&[("token", token)])
                .send()
        };
        for mount in ["", prefix] {
            let response = get(mount, "team.test", "member").await.unwrap();
            assert_eq!(response.status(), reqwest::StatusCode::OK);
            assert_eq!(response.bytes().await.unwrap().as_ref(), b"team notes");
        }
        for (domain, tag) in [("team.test", "guest"), ("other.test", "member")] {
            assert_eq!(get("", domain, tag).await.unwrap().status(), reqwest::StatusCode::FORBIDDEN);
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn post_to_a_private_file_requires_authentication() {
    let dir = std::env::temp_dir().join(format!("wa-rust-private-post-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("private/files")).unwrap();
    std::fs::write(dir.join("private/files/secret.pdf"), b"private document").unwrap();
    let (_server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "expected-token"),
    ])
    .await;

    let response = reqwest::Client::new().post(format!("{maps}/private/files/secret.pdf")).send().await.unwrap();
    assert_eq!(response.status(), 401);

    let encoded = reqwest::Client::new().post(format!("{maps}/%70rivate/files/secret.pdf")).send().await.unwrap();
    assert_eq!(encoded.status(), 401);

    let allowed = reqwest::Client::new()
        .post(format!("{maps}/private/files/secret.pdf"))
        .bearer_auth("expected-token")
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), 405);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_upload_without_editor_access_is_refused_to_its_sender_only_and_writes_nothing() {
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-upload-rights-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let wam = r#"{"version":"1.0.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(dir.join("maps/t.wam"), wam).unwrap();
    let (server, _maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut vera, mut iv) = bot(&server, room, "Vera", 100, 100).await;
    let (_bob, mut ib) = bot(&server, room, "Bob", 200, 200).await;
    let refusal = |id: &'static str| {
        move |m: &Incoming| {
            edit_echo(m).filter(|c| c.id == id).and_then(|c| match c.edit_map_message.as_ref()?.message.as_ref()? {
                E::ErrorCommandMessage(e) => Some(e.reason.clone()),
                _ => None,
            })
        }
    };

    let entity = pb::UploadEntityMessage {
        file: vec![1, 2, 3].into(),
        id: "entity-1".into(),
        name: "Lamp".into(),
        image_path: "lamp.png".into(),
        ..Default::default()
    };
    vera.send(edit("cmd-entity", E::UploadEntityMessage(entity))).await.unwrap();
    let file = pb::UploadFileMessage {
        id: "file-1".into(),
        name: "doc.pdf".into(),
        property_id: "p".into(),
        file: vec![1].into(),
        ..Default::default()
    };
    vera.send(edit("cmd-file", E::UploadFileMessage(file))).await.unwrap();
    for id in ["cmd-entity", "cmd-file"] {
        let reason = iv.expect(WAIT, refusal(id)).await.unwrap();
        assert!(reason.contains("not allowed to upload"), "{reason}");
    }
    // The delete of an entity already gone still goes to everyone; the uploads before it reached nobody but her.
    vera.send(edit("cmd-delete", E::DeleteEntityMessage(pb::DeleteEntityMessage { id: "none".into() }))).await.unwrap();
    ib.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "cmd-delete").map(|_| ())).await.unwrap();
    assert!(ib.seen().iter().all(|m| edit_echo(m).is_none_or(|c| c.id == "cmd-delete")));
    assert!(!dir.join("assets/entities/lamp.png").exists());
    assert!(!dir.join("private/files/doc-p.pdf").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unauthorized_area_edit_does_not_call_its_resource_url() {
    rejected_area_edit_has_no_side_effects(false).await;
}

#[tokio::test]
async fn an_invalid_area_edit_neither_calls_its_resource_url_nor_copies_files() {
    rejected_area_edit_has_no_side_effects(true).await;
}

async fn rejected_area_edit_has_no_side_effects(can_edit: bool) {
    use pb::edit_map_message::Message as E;

    let calls = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let seen = calls.clone();
    let app = axum::Router::new().fallback(
        move |axum::extract::OriginalUri(uri): axum::extract::OriginalUri, request: axum::extract::Request| {
            let seen = seen.clone();
            async move {
                seen.lock().push(format!("{} {}", request.method(), uri.path()));
                axum::Json(serde_json::json!({}))
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let resource_base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let dir = std::env::temp_dir().join(format!("wa-rust-area-rights-{}", uuid::Uuid::new_v4()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::create_dir_all(dir.join("private/files")).unwrap();
    std::fs::write(dir.join("private/files/doc-original.pdf"), b"original").unwrap();
    std::fs::write(
        dir.join("maps/t.wam"),
        r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", if can_edit { "true" } else { "false" }),
        ("WHITELISTED_RESOURCE_URLS", &resource_base),
    ])
    .await;
    let (mut alice, mut inbox) = bot(&server, "http://play.test/~/maps/t.wam", "Alice", 100, 100).await;
    let property = serde_json::json!({
        "id": "room",
        "type": "matrixRoomPropertyData",
        "shouldOpenAutomatically": true,
        "displayName": "Private room",
        "resourceUrl": format!("{resource_base}/roomArea"),
        "serverData": {}
    });
    let copied_file = serde_json::json!({
        "id": "copy",
        "type": "openFile",
        "name": "doc.pdf",
        "link": "http://maps.test/private/files/doc-original.pdf",
        "newTab": true
    });
    let mut properties = vec![wa_server::wire::json_to(&property), wa_server::wire::json_to(&copied_file)];
    if can_edit {
        properties.push(wa_server::wire::json_to(&serde_json::json!({"id":"invalid","type":"unknownProperty"})));
    }
    let area = pb::CreateAreaMessage { id: "rejected-area".into(), properties, ..Default::default() };

    alice.send(edit("cmd-denied-area", E::CreateAreaMessage(area))).await.unwrap();
    let reason = inbox
        .expect(WAIT, |message| {
            edit_echo(message).filter(|command| command.id == "cmd-denied-area").and_then(|command| {
                match command.edit_map_message.as_ref()?.message.as_ref()? {
                    E::ErrorCommandMessage(error) => Some(error.reason.clone()),
                    _ => None,
                }
            })
        })
        .await
        .unwrap();
    if can_edit {
        assert!(reason.contains("properties"), "{reason}");
    } else {
        assert!(reason.contains("not allowed to edit the map"), "{reason}");
    }
    let copied = dir.join("private/files/doc-copy.pdf").exists();
    let requests = calls.lock().clone();
    assert!(!copied && requests.is_empty(), "file copied: {copied}, external requests: {requests:?}");
    assert!(replay_edits(&server, "http://play.test/~/maps/t.wam", None).await.is_empty());

    alice.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_update_to_a_missing_area_is_not_replayed_or_call_its_resource_url() {
    use pb::edit_map_message::Message as E;
    let (resource_server, calls) = fake_synapse().await;
    let dir = std::env::temp_dir().join(format!("wa-rust-missing-area-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/t.wam"),
        r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
        ("WHITELISTED_RESOURCE_URLS", &resource_server),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut alice, mut inbox) = bot(&server, room, "Alice", 100, 100).await;
    let property = serde_json::json!({
        "id": "room",
        "type": "matrixRoomPropertyData",
        "shouldOpenAutomatically": true,
        "displayName": "Orphan room",
        "resourceUrl": format!("{resource_server}/roomArea"),
        "serverData": {}
    });
    let update = pb::ModifyAreaMessage {
        id: "missing-area".into(),
        properties: vec![wa_server::wire::json_to(&property)],
        modify_properties: Some(true),
        ..Default::default()
    };

    alice.send(edit("cmd-missing-area", E::ModifyAreaMessage(update))).await.unwrap();
    let refusal = inbox
        .expect(WAIT, |message| {
            edit_echo(message).filter(|command| command.id == "cmd-missing-area").and_then(|command| {
                match command.edit_map_message.as_ref()?.message.as_ref()? {
                    E::ErrorCommandMessage(error) => Some(error.reason.clone()),
                    _ => None,
                }
            })
        })
        .await
        .unwrap();
    assert!(refusal.ends_with("is not allowed to edit the map"), "unexpected refusal: {refusal}");
    assert!(calls.lock().is_empty(), "external resource calls: {:?}", *calls.lock());

    let replayed = replay_edits(&server, room, None).await;
    assert!(
        replayed.iter().all(|command| command.id != "cmd-missing-area"),
        "a refused missing-area edit must not appear in replay history"
    );

    alice.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn map_directories_reject_nested_destinations_before_writing() {
    let dir = std::env::temp_dir().join(format!("wa-relocate-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("office")).unwrap();
    let wam = serde_json::json!({"version":"2.1.0","mapUrl":"./a.tmj","areas":[],"entities":{},"entityCollections":[],
        "metadata":{"thumbnail":"image.png"},"vendor":{"tags":["team"]}});
    std::fs::write(dir.join("office/a.wam"), wam.to_string()).unwrap();
    std::fs::write(dir.join("office/image.png"), "image").unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let http = reqwest::Client::new();
    let relocate = |operation: &str, destination: &str| {
        http.post(format!("{maps}/{operation}"))
            .bearer_auth("t")
            .json(&serde_json::json!({"source": "/office/", "destination": destination}))
    };
    for operation in ["move", "copy"] {
        assert_eq!(relocate(operation, "office/./backup/sub").send().await.unwrap().status(), 400);
        assert!(!dir.join("office/backup").exists());
        assert_eq!(std::fs::read_to_string(dir.join("office/a.wam")).unwrap(), wam.to_string());
    }
    assert_eq!(relocate("copy", "office-copy").send().await.unwrap().status(), 201);
    assert_eq!(std::fs::read(dir.join("office-copy/image.png")).unwrap(), b"image");
    let mut invalid = wam;
    invalid["metadata"]["thumbnail"] = 42.into();
    std::fs::write(dir.join("broken.wam"), invalid.to_string()).unwrap();
    let list: serde_json::Value = http.get(format!("{maps}/maps")).send().await.unwrap().json().await.unwrap();
    assert_eq!(list["maps"].as_object().unwrap().len(), 2);
    assert_eq!(list["maps"]["office-copy/a.wam"]["metadata"]["thumbnail"], "image.png");
    assert_eq!(list["maps"]["office/a.wam"]["vendor"]["tags"][0], "team");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn deleting_a_directory_notifies_nested_rooms_and_cleans_up_only_removed_resources() {
    let (tx, mut rooms) = tokio::sync::mpsc::unbounded_channel();
    let hook = axum::Router::new().route(
        "/hook",
        axum::routing::delete(move |axum::Json(p): axum::Json<serde_json::Value>| {
            tx.send(p["serverData"]["matrixRoomId"].clone()).unwrap();
            async { axum::http::StatusCode::NO_CONTENT }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, hook).await.unwrap() });
    let dir = std::env::temp_dir().join(format!("wa-delete-{}", uuid::Uuid::new_v4()));
    for (folder, room) in [("office/nested", "!gone:d"), ("office/other", "!shared:d"), ("office2", "!shared:d")] {
        let mut wam = wa_core::wam::Wam::fresh("./a.tmj", b"{}").into_document();
        wam["areas"] = serde_json::json!([{"id":"area","name":"","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":[{
            "id":"chat","type":"matrixRoomPropertyData","displayName":"","shouldOpenAutomatically":false,"resourceUrl":format!("{endpoint}/hook"),
            "serverData":{"matrixRoomId":room}
        }]}]);
        std::fs::create_dir_all(dir.join(folder)).unwrap();
        std::fs::write(dir.join(folder).join("a.wam"), wam.to_string()).unwrap();
        std::fs::write(dir.join(folder).join("a.tmj"), r#"{"properties":[]}"#).unwrap();
    }
    let (server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
        ("WHITELISTED_RESOURCE_URLS", &endpoint),
    ])
    .await;
    let (_bot, mut inbox) = bot(&server, "http://play.test/~/office/nested/a.wam", "Alice", 100, 100).await;
    let delete = |path: &str| reqwest::Client::new().delete(format!("{maps}/{path}")).bearer_auth("t");
    assert_eq!(delete("office/").send().await.unwrap().status(), 204);
    assert_eq!(rooms.try_recv().unwrap(), "!gone:d");
    assert!(rooms.try_recv().is_err());
    let shared = std::fs::read(dir.join("office2/a.wam")).unwrap();
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::DeleteMapMessage(_))).then_some(())).await.unwrap();
    assert_eq!(delete("").send().await.unwrap().status(), 204);
    assert_eq!(rooms.try_recv().unwrap(), "!shared:d");
    assert!(rooms.try_recv().is_err());
    assert!(dir.is_dir());

    // The remaining WAM may also use the room. A corrupt document cannot disprove that.
    std::fs::write(dir.join("removed.wam"), shared).unwrap();
    std::fs::write(dir.join("survivor.wam"), b"{").unwrap();
    assert_eq!(delete("removed.wam").send().await.unwrap().status(), 204);
    assert!(!dir.join("removed.wam").exists());
    assert!(rooms.try_recv().is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moving_a_wam_ends_source_rooms_and_refreshes_destination_rooms() {
    let dir = std::env::temp_dir().join(format!("wa-rust-move-wam-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/source.wam"),
        r#"{"version":"2.1.0","mapUrl":"./source.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    // The destination is open when its file disappears from the storage.
    std::fs::copy(dir.join("maps/source.wam"), dir.join("maps/destination.wam")).unwrap();
    std::fs::write(dir.join("maps/source.tmj"), r#"{"properties":[]}"#).unwrap();
    let (server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let (_source, mut source_inbox) = bot(&server, "http://play.test/~/maps/source.wam", "Source", 100, 100).await;
    let (_destination, mut destination_inbox) =
        bot(&server, "http://play.test/~/maps/destination.wam", "Destination", 100, 100).await;
    std::fs::remove_file(dir.join("maps/destination.wam")).unwrap();
    let moved = reqwest::Client::new()
        .post(format!("{maps}/move"))
        .bearer_auth("t")
        .json(&serde_json::json!({"source": "maps/source.wam", "destination": "maps/destination.wam"}))
        .send()
        .await
        .unwrap();
    assert_eq!(moved.status(), 200);
    source_inbox
        .expect(WAIT, |message| matches!(message, Incoming::Top(Top::DeleteMapMessage(_))).then_some(()))
        .await
        .unwrap();
    destination_inbox
        .expect(WAIT, |message| matches!(message, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(()))
        .await
        .unwrap();

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn copying_a_wam_refreshes_an_active_destination_room() {
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-copy-wam-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/source.wam"),
        r#"{"version":"2.1.0","mapUrl":"./source.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    // The destination is open when its file disappears from the storage.
    std::fs::copy(dir.join("maps/source.wam"), dir.join("maps/destination.wam")).unwrap();
    std::fs::write(dir.join("maps/source.tmj"), r#"{"properties":[]}"#).unwrap();
    let (server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let (mut source, mut source_inbox) = bot(&server, "http://play.test/~/maps/source.wam", "Source", 100, 100).await;
    let (destination, mut destination_inbox) =
        bot(&server, "http://play.test/~/maps/destination.wam", "Destination", 100, 100).await;
    std::fs::remove_file(dir.join("maps/destination.wam")).unwrap();
    let copied = reqwest::Client::new()
        .post(format!("{maps}/copy"))
        .bearer_auth("t")
        .json(&serde_json::json!({"source": "maps/source.wam", "destination": "maps/destination.wam"}))
        .send()
        .await
        .unwrap();
    assert_eq!(copied.status(), 201);
    destination_inbox
        .expect(WAIT, |message| matches!(message, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(()))
        .await
        .unwrap();

    let area = pb::CreateAreaMessage { id: "source-area".into(), width: 32, height: 32, ..Default::default() };
    source.send(edit("cmd-source-after-copy", E::CreateAreaMessage(area))).await.unwrap();
    source_inbox
        .expect(WAIT, |message| edit_echo(message).filter(|command| command.id == "cmd-source-after-copy").map(|_| ()))
        .await
        .unwrap();
    let source_path = dir.join("maps/source.wam");
    tokio::time::timeout(WAIT, async {
        loop {
            let wam: serde_json::Value = serde_json::from_slice(&std::fs::read(&source_path).unwrap()).unwrap();
            if wam["areas"].as_array().is_some_and(|areas| areas.iter().any(|area| area["id"] == "source-area")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    source.close().await;
    destination.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_url_reopen_uses_cached_wam_while_its_save_is_pending() {
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-wam-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/t.wam"),
        r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let room = "http://play.test/~/maps/t.wam";
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let (mut alice, mut inbox) = bot(&server, room, "Alice", 100, 100).await;
    let alias = "http://play.test/~/maps/t.wam?tenant=one";
    let (observer, _) = bot(&server, alias, "Observer", 3000, 3000).await;
    let held = state.storage.hold_writes().await;

    let area = pb::CreateAreaMessage { id: "area-cache".into(), width: 32, height: 32, ..Default::default() };
    alice.send(edit("cmd-cache", E::CreateAreaMessage(area))).await.unwrap();
    let echoed = inbox
        .expect(WAIT, |message| edit_echo(message).filter(|command| command.id == "cmd-cache").cloned())
        .await
        .unwrap();
    assert_eq!(replay_edits(&server, alias, None).await, [echoed]);
    observer.close().await;
    alice.close().await;
    tokio::time::timeout(WAIT, async {
        while state.rooms.get(room).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    let (reopened, _) = tokio::time::timeout(Duration::from_millis(500), bot(&server, room, "Alice again", 100, 100))
        .await
        .expect("same-URL reopen should use the in-memory map while disk save is held");
    drop(held);
    reopened.close().await;
    let wam_path = dir.join("maps/t.wam");
    tokio::time::timeout(WAIT, async {
        loop {
            let wam: serde_json::Value = serde_json::from_slice(&std::fs::read(&wam_path).unwrap()).unwrap();
            if wam["areas"].as_array().is_some_and(|areas| areas.iter().any(|area| area["id"] == "area-cache")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reconnect_replays_recent_edits_after_the_last_room_and_idle_map_slot_are_gone() {
    use pb::edit_map_message::Message as E;
    use wa_server::map_storage::MapRef;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("t.wam"), wa_core::wam::Wam::fresh("./t.tmj", b"{}").to_json()).unwrap();
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.path().to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let room = "http://play.test/~/t.wam";
    let (mut editor, mut inbox) = bot(&server, room, "Alice", 100, 100).await;
    for id in ["base", "latest"] {
        let area = pb::CreateAreaMessage { id: id.into(), width: 32, height: 32, ..Default::default() };
        editor.send(edit(id, E::CreateAreaMessage(area))).await.unwrap();
        inbox
            .expect(WAIT, |message| {
                let cmd = edit_echo(message)?;
                (cmd.id == id && matches!(cmd.edit_map_message.as_ref()?.message, Some(E::CreateAreaMessage(_))))
                    .then_some(())
            })
            .await
            .unwrap();
    }
    editor.close().await;
    tokio::time::timeout(WAIT, async {
        while state.rooms.get(room).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    for i in 0..1_025 {
        let path = format!("maps/{i}.wam");
        state.storage.map_slot(&MapRef { room_url: format!("http://play.test/~/{path}"), path: path.clone() });
        state.storage.generation(&path);
    }
    let commands = replay_edits(&server, room, Some("base")).await;
    assert_eq!(commands.iter().map(|cmd| cmd.id.as_str()).collect::<Vec<_>>(), ["latest"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_local_url_edits_are_refused_and_reloaded_from_the_shared_file() {
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-stale-wam-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/t.wam"),
        r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let (mut alice, mut ia) = bot(&server, "http://play.test/~/maps/t.wam", "Alice", 100, 100).await;
    let (mut bob, mut ib) = bot(&server, "http://play.test/~/maps/t.wam?tenant=one", "Bob", 100, 100).await;
    let area =
        |id: &str| pb::CreateAreaMessage { id: id.into(), x: 32, y: 64, width: 96, height: 64, ..Default::default() };

    let held = state.storage.hold_writes().await;
    alice.send(edit("cmd-base-area", E::CreateAreaMessage(area("area-base")))).await.unwrap();
    ia.expect(WAIT, |message| edit_echo(message).filter(|command| command.id == "cmd-base-area").map(|_| ()))
        .await
        .unwrap();
    bob.send(edit("cmd-stale-area", E::CreateAreaMessage(area("area-stale")))).await.unwrap();
    let refusal = ib
        .expect(WAIT, |message| {
            edit_echo(message).filter(|command| command.id == "cmd-stale-area").and_then(|command| {
                match command.edit_map_message.as_ref()?.message.as_ref()? {
                    E::ErrorCommandMessage(error) => Some(error.reason.clone()),
                    _ => None,
                }
            })
        })
        .await
        .unwrap();
    assert_eq!(refusal, "The map changed while you were editing it. Try again.");

    let wam_path = dir.join("maps/t.wam");
    ib.expect(WAIT, |message| matches!(message, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(()))
        .await
        .expect("a stale alias can reload the acknowledged edit before the disk write finishes");
    assert!(ib.seen().iter().all(|message| edit_echo(message).is_none_or(|cmd| cmd.id != "cmd-base-area")));

    bob.send(edit("cmd-same-room-retry", E::CreateAreaMessage(area("area-same-room-retry")))).await.unwrap();
    let retry_result = ib
        .expect(WAIT, |message| {
            edit_echo(message).filter(|command| command.id == "cmd-same-room-retry").and_then(|command| {
                command.edit_map_message.as_ref()?.message.as_ref().map(|message| match message {
                    E::ErrorCommandMessage(error) => Err(error.reason.clone()),
                    _ => Ok(()),
                })
            })
        })
        .await
        .unwrap();
    assert_eq!(retry_result, Ok(()), "a stale room should accept an edit after reloading the shared WAM");
    let before: serde_json::Value = serde_json::from_slice(&std::fs::read(&wam_path).unwrap()).unwrap();
    assert!(before["areas"].as_array().unwrap().is_empty());
    drop(held);
    let replay = replay_edits(&server, "http://play.test/~/maps/t.wam", Some("cmd-base-area")).await;
    assert_eq!(replay.iter().map(|command| command.id.as_str()).collect::<Vec<_>>(), ["cmd-same-room-retry"]);

    tokio::time::timeout(WAIT, async {
        loop {
            let wam: serde_json::Value = serde_json::from_slice(&std::fs::read(&wam_path).unwrap()).unwrap();
            let areas = wam["areas"].as_array().unwrap();
            if areas.iter().any(|area| area["id"] == "area-base")
                && areas.iter().any(|area| area["id"] == "area-same-room-retry")
            {
                assert_eq!(areas.len(), 2);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(std::fs::read_dir(dir.join("maps")).unwrap().count(), 1);

    alice.close().await;
    bob.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn distinct_local_url_hosts_and_queries_get_distinct_wam_locks() {
    let dir = std::env::temp_dir().join(format!("wa-rust-local-wam-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/t.wam"),
        r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let server = start_with(&[("SECRET_KEY", "test"), ("STORAGE_DIRECTORY", dir.to_str().unwrap())]).await.0;

    let (base, _) = bot(&server, "http://play.test/~/maps/t.wam", "Base", 100, 100).await;
    let (queried, _) = tokio::time::timeout(
        Duration::from_secs(2),
        bot(&server, "http://play.test/~/maps/t.wam?tenant=one", "Query", 100, 100),
    )
    .await
    .expect("a distinct query must not wait for the base URL's WAM lock");
    let (hosted, _) =
        tokio::time::timeout(Duration::from_secs(2), bot(&server, "http://other.test/~/maps/t.wam", "Host", 100, 100))
            .await
            .expect("a distinct host must not wait for the base URL's WAM lock");

    base.close().await;
    queried.close().await;
    hosted.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn searchable_edits_notify_the_map_list_after_the_counts_are_readable() {
    use pb::edit_map_message::Message as E;
    use serde_json::{Value, json};

    let (send, mut events) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| async move {
            send.send(body).unwrap();
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook = format!("http://{}/hook", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = std::env::temp_dir().join(format!("wa-search-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("office.wam"), wa_core::wam::Wam::fresh("./office.tmj", b"{}").to_json()).unwrap();
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("WEB_HOOK_URL", &hook),
    ])
    .await;
    let (mut player, mut inbox) = bot(&server, "http://play.test/~/office.wam", "Alice", 100, 100).await;
    let searchable = |kind| wa_server::wire::json_to(&json!({"type":kind,"id":"description","searchable":true}));
    let area = pb::CreateAreaMessage {
        id: "library".into(),
        width: 32,
        height: 32,
        properties: vec![searchable("areaDescriptionProperties")],
        ..Default::default()
    };
    let entity = pb::CreateEntityMessage {
        id: "chair".into(),
        prefab_id: "chair".into(),
        collection_name: "office".into(),
        properties: vec![searchable("entityDescriptionProperties")],
        ..Default::default()
    };
    for (id, command, areas, entities) in [
        ("area", E::CreateAreaMessage(area), 1, 0),
        ("entity", E::CreateEntityMessage(entity), 1, 1),
        (
            "hide",
            E::ModifyAreaMessage(pb::ModifyAreaMessage {
                id: "library".into(),
                modify_properties: Some(true),
                ..Default::default()
            }),
            0,
            1,
        ),
        ("remove", E::DeleteEntityMessage(pb::DeleteEntityMessage { id: "chair".into() }), 0, 0),
    ] {
        player.send(edit(id, command)).await.unwrap();
        inbox
            .expect(WAIT, |m| {
                let response = edit_echo(m).filter(|c| c.id == id)?;
                assert!(
                    !matches!(response.edit_map_message.as_ref()?.message.as_ref()?, E::ErrorCommandMessage(_)),
                    "{response:?}"
                );
                Some(())
            })
            .await
            .unwrap();
        let event = tokio::time::timeout(WAIT, events.recv())
            .await
            .unwrap_or_else(|_| panic!("missing webhook for {id}"))
            .unwrap();
        assert_eq!(event["mapPath"], "office.wam");
        let list = state.storage.wam_list("").await.unwrap();
        assert_eq!(list[0].1["metadata"]["areasSearchable"], areas);
        assert_eq!(list[0].1["metadata"]["entitiesSearchable"], entities);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn editors_can_remove_instances_after_another_map_deleted_the_shared_prefab() {
    remove_shared_prefab(false).await;
    remove_shared_prefab(true).await;
}

async fn remove_shared_prefab(coordinated: bool) {
    use pb::edit_map_message::Message as E;
    use serde_json::{Value, json};
    let dir = std::env::temp_dir().join(format!("wa-orphan-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("assets/entities")).unwrap();
    let instance =
        |id: &str| json!({"prefabRef":{"id":id,"collectionName":"custom entities"},"x":32,"y":32,"properties":[]});
    let mut lamp = instance("lamp");
    lamp["properties"] = json!([{"type":"openFile","id":"p","name":"agenda.pdf",
        "link":"http://maps.test/private/files/agenda-p.pdf","newTab":false}]);
    let mut second = instance("lamp");
    second["properties"] = json!([{"type":"playAudio","id":"s","audioName":"bell.ogg",
        "audioLink":"http://maps.test/assets/sounds/bell-s.ogg"}]);
    let files = [dir.join("private/files/agenda-p.pdf"), dir.join("assets/sounds/bell-s.ogg")];
    for path in &files {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"shared").unwrap();
    }
    let doc = json!({"version":"2.1.0","mapUrl":"./room.tmj","areas":[],"entities":{"lamp":lamp,"second":second,"desk":instance("desk")},"entityCollections":[]});
    for file in ["a.wam", "b.wam"] {
        std::fs::write(dir.join(file), doc.to_string()).unwrap();
    }
    std::fs::write(
        dir.join("assets/entities/entities.json"),
        r#"{"collection":[{"id":"lamp","imagePath":"lamp.png"}]}"#,
    )
    .unwrap();
    let mut config = vec![
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
        ("MAP_EDITOR_ALLOWED_USERS", "editor"),
    ];
    if coordinated {
        config.extend([("SERVER_MODERATION_TOKEN", "reader"), ("SERVER_MAP_CHANGE_TOKEN", "maps")]);
    }
    let (server, _, state) = start_state(&config).await;
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "editor".into(), ..Default::default() });
    for (file, editor) in [("a.wam", true), ("b.wam", false), ("b.wam", true)] {
        let room = format!("http://play.test/~/{file}");
        let (mut player, mut inbox) = if editor {
            bot_with_ids(&server, &room, "Editor", 100, 100, token.clone(), file, file).await
        } else {
            bot(&server, &room, "Guest", 100, 100).await
        };
        if file == "b.wam" {
            let path = dir.join("assets/entities/entities.json");
            // A stale rename must not even rewrite the collection with different formatting.
            let collection: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let before = serde_json::to_vec_pretty(&collection).unwrap();
            std::fs::write(&path, &before).unwrap();
            let rename = E::ModifyCustomEntityMessage(pb::ModifyCustomEntityMessage {
                id: "lamp".into(),
                name: "New name".into(),
                ..Default::default()
            });
            player.send(edit("rename", rename.clone())).await.unwrap();
            let reply = inbox
                .expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "rename")?.edit_map_message.as_ref()?.message.clone())
                .await
                .unwrap();
            if editor {
                assert_eq!(reply, rename);
            } else {
                assert!(matches!(reply, E::ErrorCommandMessage(_)));
            }
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
        let command = if editor { "delete" } else { "refused" };
        player
            .send(edit(command, E::DeleteCustomEntityMessage(pb::DeleteCustomEntityMessage { id: "lamp".into() })))
            .await
            .unwrap();
        let result = inbox
            .expect(WAIT, |m| edit_echo(m).filter(|c| c.id == command)?.edit_map_message.as_ref()?.message.clone())
            .await
            .unwrap();
        if !editor {
            assert!(matches!(result, E::ErrorCommandMessage(_)));
            continue;
        }
        assert!(matches!(result, E::DeleteCustomEntityMessage(_)), "{result:?}");
        tokio::time::timeout(WAIT, async {
            loop {
                let stored: Value = serde_json::from_slice(&std::fs::read(dir.join(file)).unwrap()).unwrap();
                if stored["lastCommandId"] == command {
                    assert_eq!(stored["entities"], json!({"desk":instance("desk")}));
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let _guard = state.storage.hold_writes().await;
        for path in &files {
            assert_eq!(path.exists(), file == "a.wam", "attachment {path:?} after editing {file}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn the_editor_files_of_a_world_stay_in_its_folder() {
    // 8bc544ce0f, and USE_DOMAIN_NAME_IN_PATH: map-storage serves a world's files from the folder of its host, so
    // the editor writes and deletes them there, never at the root shared by every world.
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-world-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let world = dir.join("acme.maps.test");
    std::fs::create_dir_all(world.join("maps")).unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(world.join("maps/t.wam"), wam).unwrap();
    let tiled = serde_json::json!({"layers":[{"type":"objectgroup","objects":[{
        "name":"tenantDoor", "class":"variable", "properties":[{"name":"default","value":false}]
    }]}]});
    std::fs::write(world.join("maps/t.tmj"), tiled.to_string()).unwrap();
    let (server, _maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("USE_DOMAIN_NAME_IN_PATH", "true"),
        ("PUBLIC_MAP_STORAGE_URL", "http://acme.maps.test/public/maps/"),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let (mut alice, mut ia) = bot(&server, "http://play.test/~/maps/t.wam", "Alice", 100, 100).await;
    let [variable] = alice.joined.variable.as_slice() else { panic!("expected the tenant map default") };
    assert_eq!((variable.name.as_str(), variable.value.as_str()), ("tenantDoor", "false"));
    let mut send = async |id: &'static str, message: E| {
        alice.send(edit(id, message)).await.unwrap();
        ia.expect(WAIT, |m| {
            edit_echo(m).filter(|c| c.id == id).map(|c| match c.edit_map_message.as_ref()?.message.as_ref()? {
                E::ErrorCommandMessage(e) => Some(e.reason.clone()),
                _ => None,
            })
        })
        .await
        .unwrap()
    };
    let file = |property_id: &str| pb::UploadFileMessage {
        id: "file".into(),
        name: "doc.pdf".into(),
        property_id: property_id.into(),
        file: vec![1].into(),
        ..Default::default()
    };
    assert_eq!(send("cmd-file", E::UploadFileMessage(file("p"))).await, None);
    let invalid_grid = wa_server::wire::json_to(&serde_json::json!([[1, "bad"]]));
    let valid_grid = wa_server::wire::json_to(&serde_json::json!([[0, 1], [1, 0]]));
    let entity = pb::UploadEntityMessage {
        file: vec![1].into(),
        id: "entity-1".into(),
        name: "Lamp".into(),
        image_path: "lamp.png".into(),
        collision_grid: Some(invalid_grid.clone()),
        ..Default::default()
    };
    let result = send("invalid-upload", E::UploadEntityMessage(entity.clone())).await;
    assert!(result.is_some_and(|reason| reason.contains("collisionGrid")));
    assert!(!world.join("assets/entities/lamp.png").exists());
    assert!(!world.join("assets/entities/entities.json").exists());
    let entity = pb::UploadEntityMessage { collision_grid: Some(valid_grid), ..entity };
    assert_eq!(send("cmd-entity", E::UploadEntityMessage(entity.clone())).await, None);
    let collection = world.join("assets/entities/entities.json");
    let before = std::fs::read(&collection).unwrap();
    let stored: serde_json::Value = serde_json::from_slice(&before).unwrap();
    let owner = stored["collection"][0]["ownerId"].as_str().unwrap();
    let (mut bob, mut ib) = bot(&server, "http://play.test/~/maps/t.wam", "Bob", 100, 100).await;
    // The wire owner is untrusted. Even an otherwise identical retry belongs to its sender.
    let duplicate = pb::UploadEntityMessage { owner_id: Some(owner.into()), ..entity };
    bob.send(edit("duplicate", E::UploadEntityMessage(duplicate))).await.unwrap();
    ib.expect(WAIT, |m| {
        let command = edit_echo(m).filter(|c| c.id == "duplicate")?;
        matches!(command.edit_map_message.as_ref()?.message.as_ref()?, E::ErrorCommandMessage(_)).then_some(())
    })
    .await
    .unwrap();
    assert_eq!(std::fs::read(&collection).unwrap(), before);
    assert_eq!(std::fs::read(world.join("assets/entities/lamp.png")).unwrap(), [1]);
    drop(bob);
    let modify = pb::ModifyCustomEntityMessage {
        id: "entity-1".into(),
        name: "Desk".into(),
        collision_grid: Some(invalid_grid),
        ..Default::default()
    };
    let result = send("invalid-modify", E::ModifyCustomEntityMessage(modify)).await;
    assert!(result.is_some_and(|reason| reason.contains("collisionGrid")));
    assert_eq!(std::fs::read(collection).unwrap(), before);
    let replay = replay_edits(&server, "http://play.test/~/maps/t.wam", None).await;
    assert_eq!(replay.iter().map(|cmd| cmd.id.as_str()).collect::<Vec<_>>(), ["cmd-file", "cmd-entity"]);
    assert!(world.join("private/files/doc-p.pdf").exists());
    assert!(world.join("assets/entities/lamp.png").exists() && world.join("assets/entities/entities.json").exists());
    assert!(!dir.join("private").exists() && !dir.join("assets").exists());

    // A property id that climbs into another world's folder is refused.
    let reason = send("cmd-escape", E::UploadFileMessage(file("/../../globex.maps.test/x"))).await;
    assert!(reason.is_some_and(|r| r.contains("Invalid property id")));
    assert!(!dir.join("globex.maps.test").exists());

    // Deleting the area that holds the file removes it from the world's folder.
    let property = serde_json::json!({"id": "p", "type": "openFile", "name": "doc.pdf", "newTab": false,
        "link": "http://acme.maps.test/private/files/doc-p.pdf"});
    let area = pb::CreateAreaMessage {
        id: "library".into(),
        width: 32,
        height: 32,
        properties: vec![wa_server::wire::json_to(&property)],
        ..Default::default()
    };
    assert_eq!(send("cmd-area", E::CreateAreaMessage(area.clone())).await, None);
    let delete = pb::DeleteAreaMessage { id: "library".into() };
    assert_eq!(send("cmd-delete", E::DeleteAreaMessage(delete)).await, None);
    let gone = async {
        while world.join("private/files/doc-p.pdf").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(WAIT, gone).await.unwrap();

    let saved = async |command: &str| {
        tokio::time::timeout(WAIT, async {
            loop {
                let _guard = state.storage.hold_writes().await;
                if std::fs::read_to_string(world.join("maps/t.wam")).unwrap().contains(command) {
                    break;
                }
                drop(_guard);
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    };
    // Another connection submitting identical properties cannot retrieve Alice's deleted bytes.
    let (mut bob, mut ib) = bot(&server, "http://play.test/~/maps/t.wam", "Bob", 100, 100).await;
    for (id, message) in [
        ("other-create", E::CreateAreaMessage(area.clone())),
        ("other-delete", E::DeleteAreaMessage(pb::DeleteAreaMessage { id: "library".into() })),
    ] {
        bob.send(edit(id, message)).await.unwrap();
        ib.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == id).map(|_| ())).await.unwrap();
        saved(id).await;
        assert!(!world.join("private/files/doc-p.pdf").exists());
    }

    // The original edit has already reached disk. Undo must restore the bytes as well as the URL.
    assert_eq!(send("undo-delete", E::CreateAreaMessage(area.clone())).await, None);
    let path = world.join("private/files/doc-p.pdf");
    tokio::time::timeout(WAIT, async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("undo should restore the uploaded document");
    assert_eq!(std::fs::read(&path).unwrap(), [1]);
    let delete = pb::DeleteAreaMessage { id: "library".into() };
    assert_eq!(send("redo-delete", E::DeleteAreaMessage(delete)).await, None);
    tokio::time::timeout(WAIT, async {
        while path.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let mut replacement = file("p");
    replacement.file = vec![2].into();
    assert_eq!(send("replace", E::UploadFileMessage(replacement)).await, None);
    assert_eq!(send("undo-again", E::CreateAreaMessage(area)).await, None);
    saved("undo-again").await;
    assert_eq!(std::fs::read(&path).unwrap(), [2]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_uploaded_sound_is_a_public_map_asset_that_firefox_can_play() {
    // 95f0b95567: "play audio" sounds go to assets/sounds, served without a token, with an audio type and ranges.
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-sounds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(dir.join("maps/t.wam"), wam).unwrap();
    let (server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let (mut alice, mut ia) = bot(&server, "http://play.test/~/maps/t.wam", "Alice", 100, 100).await;
    let mut send = async |id: &'static str, message: E| {
        alice.send(edit(id, message)).await.unwrap();
        ia.expect(WAIT, |m| {
            edit_echo(m).filter(|c| c.id == id).map(|c| match c.edit_map_message.as_ref()?.message.as_ref()? {
                E::ErrorCommandMessage(e) => Some(e.reason.clone()),
                _ => None,
            })
        })
        .await
        .unwrap()
    };
    let id = "0b8e3b9e-4f0a-4c1e-9d5b-2a6f1c7e8d90";
    let upload = |name: &str, kind: i32| pb::UploadFileMessage {
        id: "file".into(),
        name: name.into(),
        property_id: id.into(),
        kind,
        file: (0..10u8).collect::<Vec<_>>().into(),
        ..Default::default()
    };
    let (document, sound_kind) = (pb::UploadedFileKind::Document as i32, pb::UploadedFileKind::Sound as i32);
    assert_eq!(send("cmd-sound", E::UploadFileMessage(upload("test-sound.mp3", sound_kind))).await, None);
    let sound = format!("assets/sounds/test-sound-{id}.mp3");
    assert!(dir.join(&sound).exists());
    // e2c5f174df: a format the kind does not accept, and a kind this version does not know, are refused.
    for (cmd, name, kind) in [
        ("cmd-mp3-as-document", "a.mp3", document),
        ("cmd-pdf-as-sound", "a.pdf", sound_kind),
        ("cmd-unknown-kind", "a.mp3", 42),
    ] {
        let refused = send(cmd, E::UploadFileMessage(upload(name, kind))).await;
        assert!(refused.is_some_and(|r| r.contains("Unsupported file") || r.contains("Unknown kind")), "{cmd}");
    }
    assert!(!dir.join("private").exists());
    assert_eq!(std::fs::read_dir(dir.join("assets/sounds")).unwrap().count(), 1);

    // No token: a sound is played by everyone the map broadcasts it to.
    let http = reqwest::Client::new();
    let whole = http.get(format!("{maps}/{sound}")).send().await.unwrap();
    assert_eq!(whole.status(), 200);
    assert_eq!(whole.headers()["content-type"], "audio/mpeg");
    assert_eq!(whole.headers()["accept-ranges"], "bytes");
    assert_eq!(whole.bytes().await.unwrap().len(), 10);
    let part = http.get(format!("{maps}/{sound}")).header("range", "bytes=2-4").send().await.unwrap();
    assert_eq!(part.status(), 206);
    assert_eq!(part.headers()["content-range"], "bytes 2-4/10");
    assert_eq!(part.bytes().await.unwrap().as_ref(), [2, 3, 4]);
    let past = http.get(format!("{maps}/{sound}")).header("range", "bytes=10-").send().await.unwrap();
    assert_eq!(past.status(), 416);
    assert_eq!(past.headers()["content-range"], "bytes */10");

    // Swapped for a URL, the uploaded sound goes.
    let property = |name: Option<&str>| {
        let mut p =
            serde_json::json!({"id": id, "type": "playAudio", "audioLink": "https://audio.example.org/other.mp3"});
        if let Some(name) = name {
            p["audioLink"] = format!("{maps}/{sound}").into();
            p["audioName"] = name.into();
        }
        wa_server::wire::json_to(&p)
    };
    let area = |properties| pb::CreateAreaMessage {
        id: "hall".into(),
        width: 32,
        height: 32,
        properties,
        ..Default::default()
    };
    assert_eq!(send("cmd-area", E::CreateAreaMessage(area(vec![property(Some("test-sound.mp3"))]))).await, None);
    let modify = pb::ModifyAreaMessage {
        id: "hall".into(),
        properties: vec![property(None)],
        modify_properties: Some(true),
        ..Default::default()
    };
    assert_eq!(send("cmd-url", E::ModifyAreaMessage(modify)).await, None);
    let gone = async {
        while dir.join(&sound).exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(WAIT, gone).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn map_storage_serves_with_and_without_path_prefix_and_the_protocol_hash_is_exposed() {
    let (server, maps) =
        start_with(&[("SECRET_KEY", "test"), ("PATH_PREFIX", "/map-storage/"), ("API_VERSION_HASH", "d2d82672")]).await;
    let http = reqwest::Client::new();
    // The proxy usually strips the prefix (contrib/docker/tests/docker-compose.server.yaml).
    for path in ["/map-storage/ping", "/ping"] {
        let ping = http.get(format!("{maps}{path}")).send().await.unwrap();
        assert_eq!(ping.status(), 200);
        assert_eq!(ping.text().await.unwrap(), "pong");
    }
    for path in ["/", "/map-storage", "/map-storage/"] {
        assert_eq!(http.get(format!("{maps}{path}")).send().await.unwrap().status(), 401, "{path}");
    }
    for path in ["/health/live", "/map-storage/health/live"] {
        let live = http.get(format!("{maps}{path}")).send().await.unwrap();
        assert_eq!(live.status(), 200);
        assert_eq!(live.text().await.unwrap(), "ok");
    }
    let version = http.get(format!("{server}/api-version")).send().await.unwrap();
    assert_eq!(version.text().await.unwrap(), "d2d82672");
}

#[tokio::test]
async fn move_and_copy_enforce_the_json_limit_before_writing() {
    let dir = std::env::temp_dir().join(format!("wa-relocate-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("before.txt"), "source").unwrap();
    let (_server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
        ("BODY_PARSER_JSON_SIZE_LIMIT", " 1.5 KB "),
    ])
    .await;
    let http = reqwest::Client::new();
    for (operation, status) in [("copy", 201), ("move", 200)] {
        let destination = format!("{operation}.txt");
        let body = serde_json::json!({"source":"before.txt","destination":destination}).to_string();
        let post = |size: usize| {
            http.post(format!("{maps}/{operation}"))
                .bearer_auth("t")
                .header("content-type", "application/json")
                .body(format!("{body:size$}"))
                .send()
        };
        assert_eq!(post(1537).await.unwrap().status(), 413);
        assert_eq!(std::fs::read(dir.join("before.txt")).unwrap(), b"source");
        assert!(!dir.join(&destination).exists());
        assert_eq!(post(1536).await.unwrap().status(), status);
        assert_eq!(std::fs::read(dir.join(destination)).unwrap(), b"source");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn wam_put_and_patch_apply_the_json_parser_limit_only_to_json_requests() {
    let dir = std::env::temp_dir().join(format!("wa-rust-patch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (_server, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
        ("BODY_PARSER_JSON_SIZE_LIMIT", "1kb"),
    ])
    .await;
    let http = reqwest::Client::new();
    let wam = r#"{"version":"2.1.0","mapUrl":"./m.tmj","areas":[],"entities":{},"entityCollections":[],"metadata":{"name":"a"}}"#;
    let put =
        http.put(format!("{maps}/m.wam")).bearer_auth("t").header("content-type", "application/octet-stream").body(wam);
    assert!(put.send().await.unwrap().status().is_success());
    let replace = |ty: &'static str, body: String| {
        http.put(format!("{maps}/m.wam")).bearer_auth("t").header("content-type", ty).body(body).send()
    };
    let oversized = wam.replace("\"a\"", &format!("\"{}\"", "x".repeat(2048)));
    for ty in ["application/json; charset=utf-8", "application/json-patch+json"] {
        assert_eq!(replace(ty, oversized.clone()).await.unwrap().status(), 413);
    }
    let stored: serde_json::Value = http.get(format!("{maps}/m.wam")).send().await.unwrap().json().await.unwrap();
    assert_eq!(stored["metadata"]["name"], "a");
    assert_eq!(replace("application/octet-stream", oversized).await.unwrap().status(), 200);
    assert_eq!(replace("application/json", "null".into()).await.unwrap().status(), 400);
    assert_eq!(replace("application/json", wam.into()).await.unwrap().status(), 200);
    let patch = |ty: &'static str, body: String| {
        http.patch(format!("{maps}/m.wam")).bearer_auth("t").header("content-type", ty).body(body).send()
    };
    let bom = '\u{feff}';
    assert_eq!(replace("application/json", format!("{bom}{wam}")).await.unwrap().status(), 200);
    assert_eq!(replace("application/json", format!("{bom}{bom}{wam}")).await.unwrap().status(), 400);
    let at_limit = format!("{wam:1024}");
    assert_eq!(replace("application/json", at_limit.clone()).await.unwrap().status(), 200);
    assert_eq!(replace("application/json", format!("{at_limit} ")).await.unwrap().status(), 413);
    assert_eq!(replace("application/json", format!("{bom}{at_limit}")).await.unwrap().status(), 413);
    let ops = r#"[{"op":"replace","path":"/metadata/name","value":"b"}]"#.to_owned();
    assert_eq!(patch("application/json-patch+json", format!("{bom}{ops}")).await.unwrap().status(), 200);
    let stored: serde_json::Value = http.get(format!("{maps}/m.wam")).send().await.unwrap().json().await.unwrap();
    assert_eq!(stored["metadata"]["name"], "b");
    assert_eq!(patch("application/json-patch+json", ops.clone()).await.unwrap().status(), 200);
    assert_eq!(patch("application/json; charset=utf-8", ops.clone()).await.unwrap().status(), 200);
    // Another type is not read: no patch.
    assert_eq!(patch("text/plain", ops).await.unwrap().status(), 400);
    let big = format!(r#"[{{"op":"replace","path":"/metadata/name","value":"{}"}}]"#, "x".repeat(2048));
    let compressed = |encoding: &'static str, body: Vec<u8>| {
        http.patch(format!("{maps}/m.wam"))
            .bearer_auth("t")
            .header("content-type", "application/json-patch+json")
            .header("content-encoding", encoding)
            .body(body)
            .send()
    };
    use std::io::Read;
    let gzip = |input: &str| {
        let mut bytes = Vec::new();
        flate2::read::GzEncoder::new(input.as_bytes(), flate2::Compression::fast()).read_to_end(&mut bytes).unwrap();
        bytes
    };
    let rename = r#"[{"op":"replace","path":"/metadata/name","value":"compressed"}]"#;
    let embedded = rename.replace("compressed", &format!("a{bom}b"));
    assert_eq!(compressed("gzip", gzip(&format!("{bom}{embedded}"))).await.unwrap().status(), 200);
    let stored: serde_json::Value = http.get(format!("{maps}/m.wam")).send().await.unwrap().json().await.unwrap();
    assert_eq!(stored["metadata"]["name"], format!("a{bom}b"));
    assert_eq!(compressed("gzip", gzip(&format!("{rename:1024}"))).await.unwrap().status(), 200);
    assert_eq!(compressed("gzip", gzip(&format!("{rename:1025}"))).await.unwrap().status(), 413);
    assert_eq!(compressed("gzip", gzip(rename)).await.unwrap().status(), 200);
    assert_eq!(compressed("gzip", gzip(&big)).await.unwrap().status(), 413);
    assert_eq!(compressed("gzip", vec![1, 2, 3]).await.unwrap().status(), 400);
    assert_eq!(compressed("unknown", Vec::new()).await.unwrap().status(), 415);
    let stored: serde_json::Value = http.get(format!("{maps}/m.wam")).send().await.unwrap().json().await.unwrap();
    assert_eq!(stored["metadata"]["name"], "compressed");
    for (encoding, mut encoder) in [
        (
            "deflate",
            Box::new(flate2::read::ZlibEncoder::new(wam.as_bytes(), flate2::Compression::fast()))
                as Box<dyn Read + Send>,
        ),
        ("br", Box::new(brotli::CompressorReader::new(wam.as_bytes(), 4096, 4, 20))),
    ] {
        let mut bytes = Vec::new();
        encoder.read_to_end(&mut bytes).unwrap();
        let put = http
            .put(format!("{maps}/m.wam"))
            .bearer_auth("t")
            .header("content-type", "application/json")
            .header("content-encoding", encoding)
            .body(bytes);
        assert_eq!(put.send().await.unwrap().status(), 200);
        assert_eq!(std::fs::read(dir.join("m.wam")).unwrap(), wam.as_bytes());
    }
    assert_eq!(patch("application/json", big).await.unwrap().status(), 413);
    let invalid = patch("application/json", "\"a string\"".into()).await.unwrap();
    assert_eq!(invalid.status(), 400);
    assert_eq!(invalid.text().await.unwrap(), "Invalid JSON body");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn map_json_uses_the_declared_charset_and_rejects_truncated_writes() {
    let dir = std::env::temp_dir().join(format!("wa-charset-{}", uuid::Uuid::new_v4()));
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let http = reqwest::Client::new();
    let url = format!("{maps}/m.wam");
    let put = |charset: &str, bytes: Vec<u8>| {
        http.put(&url)
            .bearer_auth("t")
            .header("content-type", format!("application/json; charset=\"{charset}\""))
            .body(bytes)
            .send()
    };
    let wam = r#"{"version":"2.1.0","mapUrl":"./m.tmj","areas":[],"entities":{},"entityCollections":[],"metadata":{"name":"a"}}"#;
    let utf16be = format!("\u{feff}{wam}").encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<_>>();
    let utf16le = wam.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    let utf32be = wam.chars().flat_map(|c| (c as u32).to_be_bytes()).collect::<Vec<_>>();
    for (charset, bytes) in [("UTF-16", &utf16be), ("utf-16le", &utf16le), ("utf-32", &utf32be)] {
        assert_eq!(put(charset, bytes.clone()).await.unwrap().status(), 200, "{charset}");
    }
    let rename = r#"[{"op":"replace","path":"/metadata/name","value":"Café 🎨"}]"#;
    let wide = rename.chars().flat_map(|c| (c as u32).to_le_bytes()).collect::<Vec<_>>();
    let update = http
        .patch(&url)
        .bearer_auth("t")
        .header("content-type", "application/json-patch+json; charset=utf-32le")
        .body(wide);
    assert_eq!(update.send().await.unwrap().status(), 200);

    assert_eq!(put("iso-8859-1", wam.as_bytes().to_vec()).await.unwrap().status(), 415);
    for (charset, mut bytes) in [("utf-16be", utf16be), ("utf-32be", utf32be)] {
        bytes.push(0);
        assert_eq!(put(charset, bytes).await.unwrap().status(), 400);
    }
    let stored: serde_json::Value = http.get(&url).send().await.unwrap().json().await.unwrap();
    assert_eq!(stored["metadata"]["name"], "Café 🎨");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn invalid_patch_paths_leave_the_entire_wam_unchanged() {
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("wa-patch-path-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("floor.wam");
    let mut map = wa_core::wam::Wam::fresh("./floor.tmj", b"{}").into_document();
    map["vendor"] = json!({"items":[{"id":"one"},{"id":"two"}]});
    let original = map.to_string();
    std::fs::write(&file, &original).unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let client = reqwest::Client::new();
    for invalid in [
        json!({"op":"move","from":"/vendor/items/0","path":"/vendor/items/0/child"}),
        json!({"op":"remove","path":"/vendor/items/01"}),
        json!({"op":"add","path":"/vendor/items/+1","value":{}}),
        json!({"op":"add","path":"/vendor/bad~2key","value":true}),
        json!({"op":"copy","from":"/vendor/bad~key","path":"/vendor/copy"}),
    ] {
        let ops = json!([{"op":"add","path":"/vendor/bad~0key","value":true},invalid]);
        let response = client.patch(format!("{maps}/floor.wam")).bearer_auth("t").json(&ops).send().await.unwrap();
        assert_eq!(response.status(), 400, "{ops}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn patch_initializes_empty_vendor_data_and_keeps_existing_fields() {
    use serde_json::json;
    let dir = std::env::temp_dir().join(format!("wa-vendor-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let client = reqwest::Client::new();
    for (i, vendor) in [json!(null), json!(false), json!(0), json!(""), json!({"other":17})].into_iter().enumerate() {
        let file = dir.join(format!("{i}.wam"));
        let map = json!({"version":"2.1.0","mapUrl":"./m.tmj","areas":[],"entities":{},"entityCollections":[],"vendor":vendor});
        std::fs::write(&file, map.to_string()).unwrap();
        let response = client
            .patch(format!("{maps}/{i}.wam"))
            .bearer_auth("t")
            .json(&json!([{"op":"add","path":"/vendor/tags","value":["office"]}]))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "vendor={vendor}");
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(saved["vendor"]["tags"], json!(["office"]));
        assert_eq!(saved["vendor"].get("other"), vendor.get("other"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn zip_validation_finishes_while_storage_writes_are_held() {
    let dir = std::env::temp_dir().join(format!("wa-rust-zip-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (_server, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let held = state.storage.hold_writes().await;
    let zip = zip_of(&[("maps/bad.wam", "[]")]);
    let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
    body.extend_from_slice(&zip);
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    let response = tokio::time::timeout(
        Duration::from_millis(500),
        reqwest::Client::new()
            .post(format!("{maps}/upload"))
            .bearer_auth("t")
            .header("content-type", "multipart/form-data; boundary=XyZ")
            .body(body)
            .send(),
    )
    .await
    .expect("ZIP parsing and validation must not wait for the global storage write lock")
    .unwrap();
    assert_eq!(response.status(), 400);
    drop(held);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_wam_patches_apply_to_the_latest_file() {
    let dir = std::env::temp_dir().join(format!("wa-rust-patch-race-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (_server, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let http = reqwest::Client::new();
    let initial = r#"{"version":"2.1.0","mapUrl":"./m.tmj","areas":[],"entities":{},"entityCollections":[],"metadata":{"left":"old-left","right":"old-right"}}"#;
    assert!(
        http.put(format!("{maps}/m.wam"))
            .bearer_auth("t")
            .header("content-type", "application/octet-stream")
            .body(initial)
            .send()
            .await
            .unwrap()
            .status()
            .is_success()
    );

    let held = state.storage.hold_writes().await;
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(3));
    let send_patch = |field: &'static str, value: &'static str| {
        let barrier = barrier.clone();
        let client = http.clone();
        let url = format!("{maps}/m.wam");
        async move {
            let body = serde_json::to_vec(&serde_json::json!([
                {"op": "replace", "path": format!("/metadata/{field}"), "value": value}
            ]))
            .unwrap();
            let stream = futures_util::stream::once(async move {
                barrier.wait().await;
                Ok::<_, std::io::Error>(body)
            });
            client
                .patch(url)
                .bearer_auth("t")
                .header("content-type", "application/json")
                .body(reqwest::Body::wrap_stream(stream))
                .send()
                .await
                .unwrap()
        }
    };
    let left = tokio::spawn(send_patch("left", "updated-left"));
    let right = tokio::spawn(send_patch("right", "updated-right"));
    barrier.wait().await;
    drop(held);
    let (left, right) = tokio::join!(left, right);
    assert_eq!(left.unwrap().status(), 200);
    assert_eq!(right.unwrap().status(), 200);

    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("m.wam")).unwrap()).unwrap();
    assert_eq!(saved["metadata"]["left"], "updated-left");
    assert_eq!(saved["metadata"]["right"], "updated-right");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_an_area_keeps_attachments_referenced_by_a_copy_or_a_failed_save() {
    use pb::edit_map_message::Message as E;
    use serde_json::json;
    for fail_save in [false, true] {
        let dir = std::env::temp_dir().join(format!("wa-shared-doc-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("private/files")).unwrap();
        let path = dir.join("private/files/agenda-p.pdf");
        std::fs::write(&path, b"agenda").unwrap();
        std::fs::create_dir_all(dir.join("assets/sounds")).unwrap();
        let sound = dir.join("assets/sounds/bell-original.ogg");
        std::fs::write(&sound, b"bell").unwrap();
        let audio = json!({"type":"playAudio","id":"original","audioName":"bell.ogg",
            "audioLink":"http://maps.test/assets/sounds/bell-original.ogg"});
        let property = json!({"type":"openFile","id":"p","name":"agenda.pdf","link":"http://maps.test/private/files/agenda-p.pdf"});
        let mut doc = json!({"version":"2.1.0","mapUrl":"./t.tmj","entities":{},"entityCollections":[],
            "areas":[{"id":"desk","name":"Desk","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":[property, audio]}]});
        let source = dir.join("source.wam");
        std::fs::write(&source, doc.to_string()).unwrap();
        if fail_save {
            std::fs::create_dir(dir.join("source.wam.tmp")).unwrap();
        } else {
            doc["areas"] = json!([]);
            let mut property = property;
            property["id"] = json!("copy");
            let relative = json!({"type":"playAudio","id":"other","audioLink":"assets/sounds/bell-original.ogg"});
            doc["entities"] = json!({"chair":{"x":32,"y":32,"prefabRef":{"id":"chair","collectionName":"office"},"properties":[property, relative]}});
            std::fs::write(dir.join("copy.wam"), doc.to_string()).unwrap();
        }
        let (server, _, state) = start_state(&[
            ("SECRET_KEY", "test"),
            ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
            ("ENABLE_MAP_EDITOR", "true"),
            ("MAP_EDITOR_ALLOW_ALL_USERS", "true"),
        ])
        .await;
        let (mut editor, mut inbox) = bot(&server, "http://play.test/~/source.wam", "Alice", 100, 100).await;
        editor.send(edit("remove", E::DeleteAreaMessage(pb::DeleteAreaMessage { id: "desk".into() }))).await.unwrap();
        inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "remove").map(|_| ())).await.unwrap();
        // A later upload waits for all earlier file operations in this room.
        let upload = pb::UploadFileMessage {
            property_id: "barrier".into(),
            name: "other.pdf".into(),
            file: vec![1].into(),
            ..Default::default()
        };
        editor.send(edit("upload", E::UploadFileMessage(upload))).await.unwrap();
        inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "upload").map(|_| ())).await.unwrap();
        tokio::time::timeout(WAIT, state.storage.drain()).await.unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(source).unwrap()).unwrap();
        assert_eq!(saved["areas"].as_array().unwrap().len(), usize::from(fail_save));
        assert_eq!(std::fs::read(path).unwrap(), b"agenda");
        assert_eq!(std::fs::read(sound).unwrap(), b"bell");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
async fn a_copied_area_gets_its_own_uploaded_file() {
    use pb::edit_map_message::Message as E;
    let dir = std::env::temp_dir().join(format!("wa-rust-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::create_dir_all(dir.join("private/files")).unwrap();
    let wam = r#"{"version":"1.0.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(dir.join("maps/c.wam"), wam).unwrap();
    std::fs::write(dir.join("private/files/report-orig.pdf"), "pdf").unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
    ])
    .await;
    let (mut alice, mut ia) = bot(&server, "http://play.test/~/maps/c.wam", "Alice", 100, 100).await;
    let file = |id: &str| {
        wa_server::wire::json_to(&serde_json::json!({"id": id, "type": "openFile", "name": "report.pdf",
            "link": "http://maps.test/private/files/report-orig.pdf", "newTab": true, "hideButtonLabel": true}))
    };
    let area = pb::CreateAreaMessage {
        id: "copy".into(),
        x: 0,
        y: 0,
        width: 32,
        height: 32,
        name: String::new(),
        properties: vec![file("copied"), file("orig")],
        modify_server_data: None,
    };
    alice.send(edit("cmd-copy", E::CreateAreaMessage(area))).await.unwrap();
    let echo = ia
        .expect(WAIT, |m| {
            edit_echo(m).filter(|c| c.id == "cmd-copy").and_then(|c| {
                match c.edit_map_message.as_ref()?.message.as_ref()? {
                    E::CreateAreaMessage(a) => Some(a.clone()),
                    _ => None,
                }
            })
        })
        .await
        .unwrap();
    assert_eq!(echo.modify_server_data, Some(true));
    let links: Vec<String> = echo
        .properties
        .iter()
        .map(|p| wa_server::wire::json_from(p)["link"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        links,
        ["http://maps.test/private/files/report-copied.pdf", "http://maps.test/private/files/report-orig.pdf"]
    );
    assert_eq!(std::fs::read(dir.join("private/files/report-copied.pdf")).unwrap(), b"pdf");
    let update = pb::ModifyAreaMessage {
        id: "copy".into(),
        modify_properties: Some(true),
        properties: vec![file("added")],
        ..Default::default()
    };
    let entity = pb::CreateEntityMessage {
        id: "desk".into(),
        prefab_id: "desk".into(),
        collection_name: "office".into(),
        ..Default::default()
    };
    let modify = pb::ModifyEntityMessage {
        id: "desk".into(),
        modify_properties: Some(true),
        properties: vec![file("attached")],
        ..Default::default()
    };
    let mut expected = Vec::new();
    for (id, message) in [
        ("desk", E::CreateEntityMessage(entity.clone())),
        ("duplicate", E::CreateEntityMessage(pb::CreateEntityMessage { properties: vec![file("ignored")], ..entity })),
        ("attach", E::ModifyEntityMessage(modify)),
        ("add", E::ModifyAreaMessage(update)),
    ] {
        alice.send(edit(id, message)).await.unwrap();
        let echo = ia.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == id).cloned()).await.unwrap();
        expected.push(echo.clone());
        let (properties, suffix) = match echo.edit_map_message.unwrap().message.unwrap() {
            E::ModifyEntityMessage(e) => (e.properties, "attached"),
            E::ModifyAreaMessage(a) => {
                assert_eq!(a.modify_server_data, Some(true));
                (a.properties, "added")
            }
            E::CreateEntityMessage(_) => continue,
            _ => panic!("unexpected command"),
        };
        let path = format!("private/files/report-{suffix}.pdf");
        assert_eq!(wa_server::wire::json_from(&properties[0])["link"], format!("http://maps.test/{path}"));
        assert_eq!(std::fs::read(dir.join(&path)).unwrap(), b"pdf");
    }
    assert!(!dir.join("private/files/report-ignored.pdf").exists());
    assert_eq!(replay_edits(&server, "http://play.test/~/maps/c.wam", Some("cmd-copy")).await, expected);
    assert_eq!(std::fs::read(dir.join("private/files/report-attached.pdf")).unwrap(), b"pdf");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn edit_whose_generation_changes_during_async_io_is_refused_and_reloaded() {
    use pb::edit_map_message::Message as E;
    use tokio::sync::{Notify, Semaphore};

    let hook_started = std::sync::Arc::new(Notify::new());
    let hook_started_srv = hook_started.clone();
    let hook_release = std::sync::Arc::new(Semaphore::new(0));
    let hook_release_srv = hook_release.clone();
    let (release, mut released) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().route(
        "/roomArea",
        axum::routing::post(move |axum::Json(mut property): axum::Json<serde_json::Value>| {
            let started = hook_started_srv.clone();
            let release = hook_release_srv.clone();
            async move {
                if property["id"] == "existing" {
                    return (axum::http::StatusCode::OK, axum::Json(property));
                }
                started.notify_one();
                let permit = release.acquire().await.unwrap();
                permit.forget();
                property["serverData"] = serde_json::json!({"matrixRoomId":"!created:d"});
                (axum::http::StatusCode::CREATED, axum::Json(property))
            }
        })
        .delete(move |axum::Json(property): axum::Json<serde_json::Value>| async move {
            release.send(property["serverData"]["matrixRoomId"].clone()).unwrap();
            axum::http::StatusCode::NO_CONTENT
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let resource_base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("wa-rust-edit-gen-race-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/t.wam"),
        r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let (server, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
        ("WHITELISTED_RESOURCE_URLS", &resource_base),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut alice, mut ia) = bot(&server, room, "Alice", 100, 100).await;
    let (bob, mut ib) = bot(&server, room, "Bob", 200, 200).await;

    let property = serde_json::json!({
        "id": "room",
        "type": "matrixRoomPropertyData",
        "shouldOpenAutomatically": true,
        "displayName": "Hook room",
        "resourceUrl": format!("{resource_base}/roomArea"),
        "serverData": {}
    });
    let existing =
        serde_json::json!({"id":"existing","type":"silent","resourceUrl":format!("{resource_base}/roomArea")});
    let area = pb::CreateAreaMessage {
        id: "area-race".into(),
        width: 32,
        height: 32,
        properties: vec![wa_server::wire::json_to(&existing), wa_server::wire::json_to(&property)],
        ..Default::default()
    };
    alice.send(edit("cmd-race", E::CreateAreaMessage(area))).await.unwrap();
    tokio::time::timeout(WAIT, hook_started.notified()).await.unwrap();

    // Replace the WAM over HTTP while async Edit I/O is still running.
    let replaced_wam = r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[{"id":"area-http","name":"","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":[]}],"entities":{},"entityCollections":[]}"#;
    let put = reqwest::Client::new()
        .put(format!("{maps}/maps/t.wam"))
        .bearer_auth("t")
        .header("content-type", "application/octet-stream")
        .body(replaced_wam)
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);

    hook_release.add_permits(1);

    let race_result = ia
        .expect(WAIT, |m| {
            edit_echo(m).filter(|c| c.id == "cmd-race").and_then(|c| {
                c.edit_map_message.as_ref()?.message.as_ref().map(|msg| match msg {
                    E::ErrorCommandMessage(e) => Err(e.reason.clone()),
                    _ => Ok(()),
                })
            })
        })
        .await
        .unwrap();
    assert_eq!(race_result, Err("The map changed while you were editing it. Try again.".to_owned()));
    ib.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
    assert!(
        ib.seen().iter().all(|m| edit_echo(m).is_none_or(|c| c.id != "cmd-race")),
        "a refused stale edit must not echo to other users"
    );

    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("maps/t.wam")).unwrap()).unwrap();
    let ids: Vec<&str> = saved["areas"].as_array().unwrap().iter().filter_map(|a| a["id"].as_str()).collect();
    assert_eq!(tokio::time::timeout(WAIT, released.recv()).await.unwrap().unwrap(), "!created:d");
    assert_eq!(ids, ["area-http"]);

    let after = pb::CreateAreaMessage { id: "area-after-reload".into(), width: 32, height: 32, ..Default::default() };
    alice.send(edit("cmd-after", E::CreateAreaMessage(after))).await.unwrap();
    let after_result = ia
        .expect(WAIT, |m| {
            edit_echo(m).filter(|c| c.id == "cmd-after").and_then(|c| {
                c.edit_map_message.as_ref()?.message.as_ref().map(|msg| match msg {
                    E::ErrorCommandMessage(e) => Err(e.reason.clone()),
                    _ => Ok(()),
                })
            })
        })
        .await
        .unwrap();
    assert_eq!(after_result, Ok(()));
    tokio::time::timeout(WAIT, state.storage.drain()).await.unwrap();
    assert!(released.try_recv().is_err(), "a 200 response does not prove creation");

    alice.close().await;
    bob.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn configured_upload_limit_counts_file_bytes_and_the_sum_of_extracted_entries() {
    let dir = std::env::temp_dir().join(format!("wa-map-limit-{}", uuid::Uuid::new_v4()));
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("MAX_UNCOMPRESSED_SIZE", "1024"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "test"),
    ])
    .await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let file = format!("{maps}/image.png");
    let multipart = |bytes: Vec<u8>| {
        let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"file\"\r\n\r\n".to_vec();
        body.extend(bytes);
        body.extend_from_slice(b"\r\n--XyZ--\r\n");
        body
    };
    let mime = "multipart/form-data; boundary=XyZ";
    http.put(&file)
        .bearer_auth("test")
        .header("content-type", mime)
        .body(multipart(vec![7; 1024]))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let archive = zip_of(&[("a.txt", &"a".repeat(600)), ("b.txt", &"b".repeat(600))]);
    assert!(archive.len() < 1024);
    // ZIP headers alone can put an archive over the limit even with tiny files.
    let names = (0..12).map(|i| format!("tiny-{i}.txt")).collect::<Vec<_>>();
    let files = names.iter().map(|name| (name.as_str(), "x")).collect::<Vec<_>>();
    let oversized_zip = zip_of(&files);
    assert!(oversized_zip.len() > 1024);
    for request in [
        http.put(&file).header("content-type", "application/octet-stream").body(vec![8; 1025]),
        http.put(&file).header("content-type", mime).body(multipart(vec![9; 1025])),
        http.post(format!("{maps}/upload")).header("content-type", mime).body(multipart(archive)),
        http.post(format!("{maps}/upload")).header("content-type", mime).body(multipart(oversized_zip)),
    ] {
        assert_eq!(request.bearer_auth("test").send().await.unwrap().status(), 413);
    }
    assert_eq!(std::fs::read(dir.join("image.png")).unwrap(), vec![7; 1024]);
    assert!(!dir.join("a.txt").exists());
    assert!(!dir.join("tiny-0.txt").exists());

    use std::io::Read;
    let put = |encoding: &str, bytes: Vec<u8>| {
        http.put(&file)
            .bearer_auth("test")
            .header("content-type", "Application/Octet-Stream; charset=binary")
            .header("content-encoding", encoding)
            .body(bytes)
            .send()
    };
    let gzip = |bytes: &[u8]| {
        let mut data = Vec::new();
        flate2::read::GzEncoder::new(bytes, flate2::Compression::fast()).read_to_end(&mut data).unwrap();
        data
    };
    assert_eq!(put("gzip", gzip(&[8; 1025])).await.unwrap().status(), 413);
    assert_eq!(put("gzip", vec![0]).await.unwrap().status(), 400);
    assert_eq!(put("unknown", vec![0]).await.unwrap().status(), 415);
    assert_eq!(std::fs::read(dir.join("image.png")).unwrap(), vec![7; 1024]);
    let mut binary = [0xff; 1024];
    binary[..3].copy_from_slice(b"\xef\xbb\xbf");
    put("gzip", gzip(&binary)).await.unwrap().error_for_status().unwrap();
    assert_eq!(std::fs::read(dir.join("image.png")).unwrap(), binary);

    let at_limit = zip_of(&[("exact.txt", &"x".repeat(1024))]);
    http.post(format!("{maps}/upload"))
        .bearer_auth("test")
        .header("content-type", mime)
        .body(multipart(at_limit))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(std::fs::read(dir.join("exact.txt")).unwrap(), vec![b'x'; 1024]);
    std::fs::remove_dir_all(dir).unwrap();
}

async fn upload_map_archive(http: &reqwest::Client, maps: &str, name: &str, content: &str) -> reqwest::Response {
    upload_archive_files(http, maps, &[(name, content)]).await
}

async fn upload_archive_files(http: &reqwest::Client, maps: &str, files: &[(&str, &str)]) -> reqwest::Response {
    let zip = zip_of(files);
    let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
    body.extend_from_slice(&zip);
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    http.post(format!("{maps}/upload"))
        .bearer_auth("t")
        .header("content-type", "multipart/form-data; boundary=XyZ")
        .body(body)
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn recovery_files_block_parent_mutations_before_any_map_is_changed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let recovery = root.join("office/nested/.wa-upload-backup-failed");
    std::fs::create_dir_all(&recovery).unwrap();
    std::fs::write(recovery.join("floor.wam"), b"original").unwrap();
    std::fs::write(root.join("office/live.wam"), b"current").unwrap();
    let (_, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", root.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let before = state.storage.generation("office/live.wam");
    let client = reqwest::Client::new();
    let paths = serde_json::json!({"source":"office", "destination":"copy"});
    for request in [
        client.post(format!("{maps}/copy")).json(&paths),
        client.post(format!("{maps}/move")).json(&paths),
        client.delete(format!("{maps}/office/")),
        client.delete(format!("{maps}/")),
    ] {
        let response = request.bearer_auth("t").send().await.unwrap();
        assert_eq!(response.status(), 409, "{}", response.url());
        assert_eq!(std::fs::read(recovery.join("floor.wam")).unwrap(), b"original");
        assert_eq!(std::fs::read(root.join("office/live.wam")).unwrap(), b"current");
        assert!(!root.join("copy").exists());
        assert_eq!(state.storage.generation("office/live.wam"), before);
    }
    std::fs::remove_dir_all(recovery).unwrap();
    let response = client.delete(format!("{maps}/office/")).bearer_auth("t").send().await.unwrap();
    assert_eq!(response.status(), 204);
}

#[tokio::test]
async fn zip_pairs_wams_by_relative_path_and_encodes_generated_map_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("old.wam")).unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./floor.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(root.join("old.wam/floor.wam"), wam).unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", root.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let files = [
        ("old.wam/floor.tmj", TILED_MAP),
        ("new.tmj/floor.tmj", TILED_MAP),
        ("other/floor.wam", wam),
        ("café #1.tmj", TILED_MAP),
    ];
    upload_archive_files(&reqwest::Client::new(), &maps, &files).await.error_for_status().unwrap();
    for path in ["old.wam/floor.wam", "other/floor.wam"] {
        assert_eq!(std::fs::read_to_string(root.join(path)).unwrap(), wam);
    }
    for (file, url) in [("new.tmj/floor.wam", "./floor.tmj"), ("café #1.wam", "./caf%C3%A9%20%231.tmj")] {
        let bytes = std::fs::read(root.join(file)).unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc["mapUrl"], url);
    }
}

#[tokio::test]
async fn zip_replacement_rejects_empty_or_ambiguous_archives_before_touching_maps() {
    let dir = std::env::temp_dir().join(format!("wa-zip-paths-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let path = dir.join("maps/office.wam");
    let original = r#"{"version":"1.0.0","mapUrl":"./office.tmj","metadata":{"name":"Edited"},"areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(&path, original).unwrap();
    let (_, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let generation = state.storage.generation("maps/office.wam");
    for files in
        [&[][..], &[("maps/.DS_Store", "ignored")], &[("maps//office.tmj", TILED_MAP), ("maps/office.tmj", TILED_MAP)]]
    {
        let response = upload_archive_files(&http, &maps, files).await;
        assert_eq!(response.status(), 400);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(!dir.join("maps/office.tmj").exists());
        assert_eq!(state.storage.generation("maps/office.wam"), generation);
    }
    upload_map_archive(&http, &maps, "maps//office.tmj", TILED_MAP).await.error_for_status().unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("maps/office.tmj")).unwrap(), TILED_MAP);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn invalid_wam_reports_all_fields_in_schema_order_without_overwriting_the_map() {
    let dir = std::env::temp_dir().join(format!("wa-wam-errors-{}", uuid::Uuid::new_v4()));
    let (_, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    use serde_json::json;
    let url = format!("{maps}/scene.wam");
    let original = json!({"version":"2.1.0","mapUrl":"./scene.tmj","areas":[],"entities":{},"entityCollections":[]});
    http.put(&url).bearer_auth("t").json(&original).send().await.unwrap().error_for_status().unwrap();
    let before = state.storage.generation("scene.wam");
    let mut invalid = original.clone();
    invalid["mapUrl"] = json!(2);
    invalid["entities"] = json!({"desk":{"x":1,"y":false,"prefabRef":{"id":1}}});
    invalid["areas"] = json!([{"x":0,"y":0,"width":32,"height":32,"id":"a","visible":true,"name":"A",
        "properties":[{"id":"s","type":"highlight","opacity":2}]}]);
    invalid["settings"] = json!({"megaphone":{"rights":[42]}});
    invalid["metadata"] = json!({"name":false});
    let details = concat!(
        "Code: invalid_type ~ Path: mapUrl ~ Message: Expected string, received number | ",
        "Code: invalid_type ~ Path: entities.desk.y ~ Message: Expected number, received boolean | ",
        "Code: invalid_type ~ Path: entities.desk.prefabRef.collectionName ~ Message: Required | ",
        "Code: invalid_type ~ Path: entities.desk.prefabRef.id ~ Message: Expected string, received number | ",
        "Code: too_big ~ Path: areas[0].properties[0].opacity ~ Message: Number must be less than or equal to 1 | ",
        "Code: invalid_type ~ Path: settings.megaphone.enabled ~ Message: Required | ",
        "Code: invalid_type ~ Path: settings.megaphone.rights[0] ~ Message: Expected string, received number | ",
        "Code: invalid_type ~ Path: metadata.name ~ Message: Expected string, received boolean"
    );
    let expected = json!({"map":[{"type":"error","message":"Invalid WAM file format.","details":details}]});
    let patch = json!([{"op":"replace","path":"","value":invalid}]);
    for request in [http.put(&url).json(&invalid), http.patch(&url).json(&patch)] {
        let response = request.bearer_auth("t").send().await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(response.json::<serde_json::Value>().await.unwrap(), expected);
    }
    let upload = upload_map_archive(&http, &maps, "scene.wam", &invalid.to_string()).await;
    assert_eq!(upload.status(), 400);
    assert_eq!(upload.json::<serde_json::Value>().await.unwrap()["scene.wam"], expected);
    for (body, detail) in [
        ("{\n  \"areas\": ]}", "Invalid JSON at line 2, column 12"),
        ("[]", "Code: invalid_type ~ Path:  ~ Message: Expected object, received array"),
        (
            r#"{"version":"1.0.0","mapUrl":"./m.tmj","areas":null,"entities":{},"entityCollections":[]}"#,
            "Code: invalid_type ~ Path: areas ~ Message: Expected array, received null",
        ),
        (
            r#"{"version":"1.0.0","mapUrl":"./m.tmj","areas":[null],"entities":{},"entityCollections":[]}"#,
            "Code: invalid_type ~ Path: areas[0] ~ Message: Expected object, received null",
        ),
    ] {
        let raw = http
            .put(&url)
            .bearer_auth("t")
            .header("content-type", "application/octet-stream")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(raw.status(), 400);
        let errors = raw.json::<serde_json::Value>().await.unwrap();
        assert_eq!(errors["map"][0]["details"], detail);
        let json_put =
            http.put(&url).bearer_auth("t").header("content-type", "application/json").body(body).send().await.unwrap();
        assert_eq!(json_put.status(), 400);
        assert_eq!(json_put.json::<serde_json::Value>().await.unwrap(), errors);
        let zip = upload_map_archive(&http, &maps, "scene.wam", body).await;
        assert_eq!(zip.status(), 400);
        assert_eq!(zip.json::<serde_json::Value>().await.unwrap()["scene.wam"], errors);
    }
    assert_eq!(state.storage.generation("scene.wam"), before);
    let saved = std::fs::read(dir.join("scene.wam")).unwrap();
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&saved).unwrap(), original);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn invalid_tiled_entities_keep_field_paths_in_put_and_zip_errors() {
    let dir = std::env::temp_dir().join(format!("wa-map-entities-{}", uuid::Uuid::new_v4()));
    let (_, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let mut map: serde_json::Value = serde_json::from_str(TILED_MAP).unwrap();
    let entity = serde_json::json!({
        "id":"desk","x":1,"y":2,
        "prefabRef":{"collectionName":"office","id":"desk"},
        "prefab":{"id":"desk","name":"Desk","imagePath":"desk.png","tags":[],"color":"blue","direction":"Left"},
        "properties":[
            {"type":"jitsiRoomProperty","id":5,"roomName":null,"width":101,"jitsiRoomConfig":{"startWithVideoMuted":1}},
            {"type":"livekitRoomProperty","id":"call","roomName":"team","livekitRoomConfig":{"startWithAudioMuted":true,"disableChat":null}}
        ]
    });
    map["properties"] = serde_json::json!([{"type":"class","name":"entities","value":[{},null,entity]}]);
    let before = state.storage.generation("scene.tmj");
    let put = http.put(format!("{maps}/scene.tmj")).bearer_auth("t").json(&map).send().await.unwrap();
    assert_eq!(put.status(), 400);
    let errors = put.json::<serde_json::Value>().await.unwrap();
    let details = errors["entities"][0]["details"].as_str().unwrap();
    assert_eq!(
        details,
        concat!(
            r#"For field "0.id": Required,For field "0.x": Required,For field "0.y": Required,"#,
            r#"For field "0.prefab": Required,For field "0.prefabRef": Required"#,
            "\n",
            r#"For field "1": Expected object, received null"#,
            "\n",
            r#"For field "2.properties.0.id": Expected string, received number,"#,
            r#"For field "2.properties.0.roomName": Expected string, received null,"#,
            r#"For field "2.properties.0.width": Number must be less than or equal to 100,"#,
            r#"For field "2.properties.0.jitsiRoomConfig.startWithVideoMuted": Expected boolean, received number,"#,
            r#"For field "2.properties.1.livekitRoomConfig.startWithVideoMuted": Required,"#,
            r#"For field "2.properties.1.livekitRoomConfig.disableChat": Expected boolean, received null"#,
        )
    );

    let upload = upload_map_archive(&http, &maps, "scene.tmj", &map.to_string()).await;
    assert_eq!(upload.status(), 400);
    assert_eq!(upload.json::<serde_json::Value>().await.unwrap()["scene.tmj"], errors);
    assert_eq!(state.storage.generation("scene.tmj"), before);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn tiled_validation_precedes_storage_and_scopes_images_to_the_tenant() {
    let dir = std::env::temp_dir().join(format!("wa-map-validation-{}", uuid::Uuid::new_v4()));
    let (_, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("USE_DOMAIN_NAME_IN_PATH", "true"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "test"),
    ])
    .await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let put =
        |file: &str| http.put(format!("{maps}/maps/{file}")).bearer_auth("test").header("x-map-storage-host", "a.test");
    let key = "a.test/maps/a.tmj";
    put("a.tmj")
        .header("content-type", "application/octet-stream")
        .body(TILED_MAP)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let original = state.storage.generation(key);
    let mut map: serde_json::Value = serde_json::from_str(TILED_MAP).unwrap();
    map["tilesets"] = serde_json::json!([{"name":"background","image":"../tile.png"}]);
    state.storage.put_asset("b.test/tile.png".into(), vec![1]).await.unwrap();
    let refused = put("a.tmj").json(&map).send().await.unwrap();
    assert_eq!(refused.status(), 400);
    assert_eq!(refused.json::<serde_json::Value>().await.unwrap()["tilesets"][0]["type"], "error");
    let mut malformed = map.clone();
    malformed["layers"][0]["objects"] = serde_json::json!([{"x":"bad"}]);
    let refused = put("a.tmj").json(&malformed).send().await.unwrap();
    assert_eq!(refused.status(), 400);
    let issue = refused.json::<serde_json::Value>().await.unwrap();
    assert!(issue["map"][0]["details"].as_str().unwrap().contains("layers.0"));
    assert_eq!(
        put("a.json").header("content-type", "application/octet-stream").body(TILED_MAP).send().await.unwrap().status(),
        400
    );
    assert_eq!(state.storage.generation(key), original);
    assert_eq!(state.storage.read(key).await.unwrap(), TILED_MAP.as_bytes());
    state.storage.put_asset("a.test/tile.png".into(), vec![2]).await.unwrap();
    put("a.tmj").json(&map).send().await.unwrap().error_for_status().unwrap();
    assert!(state.storage.generation(key) > original);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn tiled_image_validation_matches_the_served_asset_url() {
    let dir = std::env::temp_dir().join(format!("wa-map-images-{}", uuid::Uuid::new_v4()));
    let (_, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("USE_DOMAIN_NAME_IN_PATH", "true"),
        ("PATH_PREFIX", "/my%20storage"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "test"),
    ])
    .await;
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let url = reqwest::Url::parse(&format!("{maps}/my%20storage/maps/100%2520/main.tmj")).unwrap();
    for key in [
        "maps/100%20/Floor Tile.png",
        "maps/100%20/A+B.png",
        "tiles/office..v2.png",
        "tiles/base.png",
        "private/hidden.png",
    ] {
        state.storage.put_asset(format!("a.test/{key}"), vec![1]).await.unwrap();
    }
    let mut map: serde_json::Value = serde_json::from_str(TILED_MAP).unwrap();
    for (image, expected) in [
        ("./Floor+Tile.png?v=1#layer", 200u16),
        ("Floor%20Tile.png", 200),
        ("A%2BB.png", 200),
        ("A+B.png", 404),
        ("../../tiles/base.png", 200),
        ("../../tiles/office..v2.png", 400),
        ("../../tiles/office%2E%2Ev2.png", 400),
        ("/my%20storage/tiles/base.png", 200),
        ("/my%20storage/tiles%2Fbase.png", 400),
        ("/my%20storage/private/hidden.png", 404),
    ] {
        let asset = http.get(url.join(image).unwrap()).header("host", "a.test").send().await.unwrap();
        assert_eq!(asset.status(), expected, "{image}");
        map["tilesets"] = serde_json::json!([{"name":"background","image":image}]);
        let result = http
            .put(url.clone())
            .bearer_auth("test")
            .header("x-map-storage-host", "a.test")
            .json(&map)
            .send()
            .await
            .unwrap();
        assert_eq!(result.status(), if expected == 200 { 200 } else { 400 }, "{image}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn file_writes_share_named_routes_and_decode_only_within_segments() {
    let dir = std::env::temp_dir().join(format!("wa-map-routes-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "test-token"),
    ])
    .await;
    let http = reqwest::Client::new();
    for (url, key) in [
        ("maps", "maps"),
        ("upload", "upload"),
        ("My%20maps/a+b", "My maps/a+b"),
        ("private/files/doc.pdf", "private/files/doc.pdf"),
    ] {
        let path = format!("{maps}/{url}");
        assert_eq!(http.put(&path).send().await.unwrap().status(), 401);
        let put = http
            .put(&path)
            .bearer_auth("test-token")
            .header("content-type", "application/octet-stream")
            .body("fixture")
            .send()
            .await
            .unwrap();
        assert_eq!(put.status(), 200, "{url}");
        assert_eq!(std::fs::read(dir.join(key)).unwrap(), b"fixture");
        if url == "upload" {
            assert_eq!(http.get(&path).send().await.unwrap().text().await.unwrap(), "fixture");
        }
        assert_eq!(http.delete(&path).send().await.unwrap().status(), 401);
        if url == "upload" {
            let folder = http.delete(format!("{path}/")).bearer_auth("test-token").send().await.unwrap();
            assert_eq!(folder.status(), 204);
            assert_eq!(std::fs::read(dir.join(key)).unwrap(), b"fixture");
        }
        let deleted = http.delete(&path).bearer_auth("test-token").send().await.unwrap();
        assert_eq!(deleted.status(), 204, "{url}");
        assert!(!dir.join(key).exists());
    }
    assert_eq!(http.patch(format!("{maps}/maps")).send().await.unwrap().status(), 404);
    assert_eq!(http.patch(format!("{maps}/dir%2Fmap.wam")).send().await.unwrap().status(), 400);
    std::fs::remove_dir_all(dir).unwrap();
}

async fn replay_edits(server: &str, room: &str, known: Option<&str>) -> Vec<pb::EditMapCommandMessage> {
    use futures_util::StreamExt;
    use prost::Message as _;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;

    let token: serde_json::Value =
        reqwest::Client::new().post(format!("{server}/anonymLogin")).send().await.unwrap().json().await.unwrap();
    let mut query = form_urlencoded::Serializer::new(String::new());
    query
        .append_pair("roomId", room)
        .append_pair("characterTextureIds", "male1")
        .append_pair("version", "dev")
        .append_pair("chatID", "")
        .append_pair("roomName", "")
        .append_pair("cameraState", "false")
        .append_pair("microphoneState", "false")
        .append_pair("tabId", "missing-area-replay-tab")
        .append_pair("connectionId", "missing-area-replay-connection");
    if let Some(id) = known {
        query.append_pair("lastCommandId", id);
    }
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
    match connected.message.and_then(|message| message.message) {
        Some(Top::RoomConnectedMessage(connected)) => {
            connected.edit_map_commands_array_message.map_or_else(Vec::new, |commands| commands.edit_map_commands)
        }
        other => panic!("expected RoomConnected, got {other:?}"),
    }
}

#[tokio::test]
async fn a_resource_hook_cannot_replace_another_area_property() {
    use pb::edit_map_message::Message as E;
    use serde_json::{Value, json};
    use wa_server::wire::{json_from, json_to};
    let (tx, mut calls) = tokio::sync::mpsc::channel(2);
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::any(move |method: axum::http::Method| async move {
            tx.send(method).await.unwrap();
            axum::Json(json!({"id":"other","type":"silent"}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let resource = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = std::env::temp_dir().join(format!("wa-hook-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("map.wam");
    std::fs::write(&path, wa_core::wam::Wam::fresh("./map.tmj", b"{}").to_json()).unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("WHITELISTED_RESOURCE_URLS", &resource),
    ])
    .await;
    let (mut alice, mut inbox) = bot(&server, "http://play.test/~/map.wam", "Alice", 100, 100).await;
    for (id, method) in [("create", Some("POST")), ("duplicate", None), ("rename", Some("PATCH"))] {
        let chat = json!({"id":"chat","type":"matrixRoomPropertyData","displayName":id,
            "shouldOpenAutomatically":true,"resourceUrl":format!("{resource}/hook")});
        let other = json!({"id":"other","type":"silent"});
        let properties = vec![json_to(&chat), json_to(&other)];
        let command = if id != "rename" {
            E::CreateAreaMessage(pb::CreateAreaMessage {
                id: "area".into(),
                width: 32,
                height: 32,
                properties,
                ..Default::default()
            })
        } else {
            E::ModifyAreaMessage(pb::ModifyAreaMessage {
                id: "area".into(),
                modify_properties: Some(true),
                properties,
                ..Default::default()
            })
        };
        alice.send(edit(id, command)).await.unwrap();
        let echoed = inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == id).cloned()).await.unwrap();
        let Some(method) = method else {
            let Some(E::ErrorCommandMessage(error)) = echoed.edit_map_message.unwrap().message else {
                panic!("expected duplicate area refusal")
            };
            assert!(error.reason.contains("Could not execute CreateArea"));
            assert!(calls.try_recv().is_err(), "a rejected copy must not create another chat room");
            continue;
        };
        assert_eq!(calls.try_recv().unwrap().as_str(), method);
        let properties = match echoed.edit_map_message.unwrap().message.unwrap() {
            E::CreateAreaMessage(area) => area.properties,
            E::ModifyAreaMessage(area) => area.properties,
            other => panic!("unexpected edit {other:?}"),
        };
        assert_eq!(json_from(&properties[0]), chat);
        assert_eq!(json_from(&properties[1]), other);
    }
    tokio::time::timeout(WAIT, async {
        loop {
            let doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            if doc["lastCommandId"] == "rename" {
                let properties = &doc["areas"][0]["properties"];
                assert_eq!(properties[0]["id"], "chat");
                assert_eq!(properties[0]["displayName"], "rename");
                assert_eq!(properties[1]["id"], "other");
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn area_updates_echo_and_replay_stored_server_data_and_skip_deleted_area_hooks() {
    use pb::edit_map_message::Message as E;
    use serde_json::json;
    use wa_server::wire::{json_from, json_to};
    let (resource, calls) = fake_synapse().await;
    let dir = std::env::temp_dir().join(format!("wa-area-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    let mut property = json!({"id":"chat","type":"matrixRoomPropertyData","displayName":"Chat","shouldOpenAutomatically":true,"serverData":{"matrixRoomId":"!saved:d"}});
    property["resourceUrl"] = "http://play.test/roomArea".into();
    let highlight = json!({"id":"h","type":"highlight","resourceUrl":format!("{resource}/highlight")});
    let doc = json!({"version":"2.1.0","mapUrl":"./t.tmj","areas":[{"id":"active","name":"Lobby","x":2.5,"y":3,"width":32,"height":32.25,"visible":true,"properties":[property,highlight]}],"entities":{},"entityCollections":[]});
    let path = dir.join("maps/t.wam");
    std::fs::write(&path, doc.to_string()).unwrap();
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "true"),
        ("WHITELISTED_RESOURCE_URLS", &resource),
        ("PUSHER_URL", "http://play.test"),
        ("MATRIX_API_URI", &resource),
        ("MATRIX_ADMIN_USER", "admin"),
        ("MATRIX_ADMIN_ACCESS_TOKEN", "fixture"),
        ("MATRIX_DOMAIN", "d"),
    ])
    .await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut alice, mut a) = bot(&server, room, "Alice", 100, 100).await;
    let (_bob, mut b) = bot(&server, room, "Bob", 200, 100).await;
    property["serverData"] = json!({});
    property["displayName"] = "Renamed".into();
    let resolved = json!({"id":"h","type":"highlight","resourceUrl":format!("{resource}/highlight"),"opacity":0.6,"gradientWidth":10,"duration":250,"color":"#000000"});
    let mut expected = Vec::new();
    for id in ["active", "deleted"] {
        if id == "deleted" {
            property["resourceUrl"] = format!("{resource}/roomArea").into();
        }
        let mut duplicate = property.clone();
        duplicate["id"] = "duplicate".into();
        duplicate["resourceUrl"] = format!("{resource}/roomArea").into();
        let update = pb::ModifyAreaMessage {
            id: id.into(),
            modify_properties: Some(true),
            properties: vec![json_to(&property), json_to(&duplicate), json_to(&highlight)],
            ..Default::default()
        };
        alice.send(edit(id, E::ModifyAreaMessage(update))).await.unwrap();
        let echo = |m: &Incoming| edit_echo(m).filter(|cmd| cmd.id == id).cloned();
        let command = a.expect(WAIT, echo).await.unwrap();
        let Some(E::ModifyAreaMessage(area)) = command.edit_map_message.as_ref().and_then(|m| m.message.as_ref())
        else {
            panic!("unexpected response {command:?}")
        };
        if id == "active" {
            assert_eq!(area.modify_server_data, Some(true));
            assert_eq!(area.properties.len(), 2);
            assert_eq!(json_from(&area.properties[1]), resolved);
            assert_eq!(area.name.as_deref(), Some("Lobby"));
            assert_eq!((area.x, area.y, area.width, area.height), (None, Some(3), Some(32), None));
            assert_eq!(json_from(&area.properties[0])["serverData"]["matrixRoomId"], "!saved:d");
        }
        assert_eq!(b.expect(WAIT, echo).await.unwrap(), command);
        expected.push(command);
    }
    // After Synapse admin setup, only the rename should run. Defaults alone do not change the highlight.
    {
        let requests = calls.lock();
        assert_eq!(requests.len(), 4, "{requests:?}");
        assert!(requests[0].starts_with("POST /_synapse/admin/v1/users/@admin:d/override_ratelimit "));
        assert!(requests[1].contains("/directory/room/"));
        assert!(requests[2].contains("/state/m.space.child/!saved:d"));
        assert_eq!(requests[3], r#"PUT /_matrix/client/r0/rooms/!saved:d/state/m.room.name {"name":"Renamed"}"#);
    }
    assert_eq!(replay_edits(&server, room, None).await, expected);
    tokio::time::timeout(WAIT, async {
        loop {
            let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            if doc["lastCommandId"] == "active" {
                assert_eq!(doc["areas"][0]["properties"][0]["serverData"]["matrixRoomId"], "!saved:d");
                assert_eq!(doc["areas"][0]["properties"][1], resolved);
                assert_eq!(doc["areas"][0]["x"], 2.5);
                assert_eq!(doc["areas"][0]["height"], 32.25);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn ambiguous_uploads_leave_the_root_and_target_directory_untouched() {
    let dir = std::env::temp_dir().join(format!("wa-upload-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("office")).unwrap();
    std::fs::write(dir.join("old.png"), b"root").unwrap();
    std::fs::write(dir.join("office/old.png"), b"office").unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "test"),
    ])
    .await;
    let http = reqwest::Client::new();
    let archive = zip_of(&[("new.png", "new")]);
    let mut file = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
    file.extend(archive);
    file.extend(b"\r\n");
    let directory = |name: &str| {
        format!("--XyZ\r\nContent-Disposition: form-data; name=\"directory\"\r\n\r\n{name}\r\n").into_bytes()
    };
    let post = || http.post(format!("{maps}/upload"));
    for (request, parts) in [
        (post(), vec![directory("office"), directory(""), file.clone()]),
        (post(), vec![file.clone(), file.clone()]),
        (http.put(format!("{maps}/old.png")), vec![file.clone(), file]),
    ] {
        let mut body = parts.concat();
        body.extend(b"--XyZ--\r\n");
        let response = request
            .bearer_auth("test")
            .header("content-type", "multipart/form-data; boundary=XyZ")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(std::fs::read(dir.join("old.png")).unwrap(), b"root");
        assert_eq!(std::fs::read(dir.join("office/old.png")).unwrap(), b"office");
        assert!(!dir.join("new.png").exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn deleting_a_wam_waits_for_all_resource_hooks_even_when_one_fails() {
    use serde_json::json;
    let (tx, mut calls) = tokio::sync::mpsc::channel(2);
    let gate = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = gate.clone();
    let app = axum::Router::new().route(
        "/hook",
        axum::routing::delete(move |axum::Json(property): axum::Json<serde_json::Value>| {
            let gate = gate.clone();
            async move {
                tx.send(property["id"].clone()).await.unwrap();
                if property["id"] == "slow" {
                    gate.notified().await;
                    axum::http::StatusCode::NO_CONTENT
                } else {
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let resource = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = std::env::temp_dir().join(format!("wa-delete-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("map.wam");
    let chat = |id: &str| json!({"id":id,"type":"matrixRoomPropertyData","resourceUrl":format!("{resource}/hook")});
    let mut wam: serde_json::Value =
        serde_json::from_slice(&wa_core::wam::Wam::fresh("./map.tmj", b"{}").to_json()).unwrap();
    wam["areas"] = json!([{"id":"area","properties":[chat("slow"),chat("failed")]}]);
    std::fs::write(&path, wam.to_string()).unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "test"),
        ("WHITELISTED_RESOURCE_URLS", &resource),
    ])
    .await;
    let mut deletion =
        tokio::spawn(reqwest::Client::new().delete(format!("{maps}/map.wam")).bearer_auth("test").send());
    let first = tokio::time::timeout(WAIT, calls.recv()).await.unwrap().unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut deletion).await.is_err(),
        "DELETE completed before the resource was released"
    );
    let second = tokio::time::timeout(WAIT, calls.recv()).await.unwrap().unwrap();
    assert_ne!(first, second);
    release.notify_one();
    assert_eq!(tokio::time::timeout(WAIT, deletion).await.unwrap().unwrap().unwrap().status(), 204);
    assert!(!path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn map_validation_distinguishes_missing_empty_and_repeated_urls_after_authentication() {
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "test-token"),
    ])
    .await;
    let client = reqwest::Client::new();
    let endpoint = format!("{maps}/validate");
    assert_eq!(client.get(&endpoint).send().await.unwrap().status(), 401);
    for (query, reason) in [
        ("", "Required"),
        ("?mapUrl=", "String must contain at least 1 character(s)"),
        ("?mapUrl=a&mapUrl=b", "Expected string, received array"),
        ("?mapUrl=&mapUrl=b", "Expected string, received array"),
    ] {
        let response = client.get(format!("{endpoint}{query}")).bearer_auth("test-token").send().await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(response.text().await.unwrap(), format!(r#"For field "mapUrl": {reason}"#), "{query}");
    }
    for url in ["relative.tmj", "file:///map.tmj", "https://user:example@localhost/map.tmj"] {
        let response = client.get(&endpoint).bearer_auth("test-token").query(&[("mapUrl", url)]).send().await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap(),
            serde_json::json!({
                "ok":false,"error":{"map":[{"type":"error","message":"Invalid map URL.","details":""}]}
            })
        );
    }
}

#[tokio::test]
async fn download_names_preserve_quoted_and_unicode_directories() {
    let root = std::env::temp_dir().join(format!("wa-download-{}", uuid::Uuid::new_v4()));
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", root.to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "token"),
    ])
    .await;
    let http = reqwest::Client::new();
    for (directory, expected) in [
        ("", r#"attachment; filename="map.zip""#),
        (r#"Team "A""#, r#"attachment; filename="Team \"A\".zip""#),
        ("100%20", r#"attachment; filename="100%20.zip"; filename*=UTF-8''100%2520.zip"#),
        ("東京", r#"attachment; filename="??.zip"; filename*=UTF-8''%E6%9D%B1%E4%BA%AC.zip"#),
    ] {
        let path = root.join(directory);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("scene.tmj"), directory).unwrap();
        std::fs::create_dir(path.join("draft.tmp")).unwrap();
        std::fs::write(path.join("draft.tmp/scene.tmj"), "draft").unwrap();
        std::fs::write(path.join("scene.wam.tmp"), "in progress").unwrap();
        let response = http
            .get(format!("{maps}/download"))
            .query(&[("directory", directory)])
            .bearer_auth("token")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(response.headers()["content-disposition"], expected);
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(response.bytes().await.unwrap())).unwrap();
        assert_eq!(std::io::read_to_string(zip.by_name("scene.tmj").unwrap()).unwrap(), directory);
        assert_eq!(std::io::read_to_string(zip.by_name("draft.tmp/scene.tmj").unwrap()).unwrap(), "draft");
        assert!(zip.by_name("scene.wam.tmp").is_err());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn editor_releases_a_shared_matrix_room_only_after_the_last_copy_is_saved() {
    use pb::edit_map_message::Message as E;
    use serde_json::json;
    let (tx, mut rooms) = tokio::sync::mpsc::unbounded_channel();
    let hook = axum::Router::new().route(
        "/hook",
        axum::routing::delete(move |axum::Json(p): axum::Json<serde_json::Value>| {
            tx.send(p["serverData"]["matrixRoomId"].as_str().unwrap_or_else(|| p["id"].as_str().unwrap()).to_owned())
                .unwrap();
            async { axum::http::StatusCode::NO_CONTENT }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, hook).await.unwrap() });
    let dir = std::env::temp_dir().join(format!("wa-editor-copy-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut wam = wa_core::wam::Wam::fresh("./t.tmj", b"{}").into_document();
    wam["areas"] = json!([{"id":"area","name":"Lobby","x":1,"y":2,"width":32,"height":32,"visible":true,"properties":[{
        "id":"chat","type":"matrixRoomPropertyData","displayName":"Chat","shouldOpenAutomatically":true,
        "resourceUrl":format!("{endpoint}/hook"),"serverData":{"matrixRoomId":"!shared:d"}
    },{"id":"light","type":"highlight","resourceUrl":format!("{endpoint}/hook")}]}]);
    std::fs::write(dir.join("original.wam"), wam.to_string()).unwrap();
    std::fs::copy(dir.join("original.wam"), dir.join("copy.wam")).unwrap();
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "true"),
        ("WHITELISTED_RESOURCE_URLS", &endpoint),
    ])
    .await;
    for (key, message) in [
        (
            "copy",
            E::ModifyAreaMessage(pb::ModifyAreaMessage {
                id: "area".into(),
                modify_properties: Some(true),
                ..Default::default()
            }),
        ),
        ("original", E::DeleteAreaMessage(pb::DeleteAreaMessage { id: "area".into() })),
    ] {
        let url = format!("http://play.test/~/{key}.wam");
        let (mut alice, mut inbox) = bot(&server, &url, "Alice", 100, 100).await;
        let guard = state.storage.hold_writes().await;
        alice.send(edit(key, message)).await.unwrap();
        inbox.expect(WAIT, |m| edit_echo(m).filter(|cmd| cmd.id == key).map(|_| ())).await.unwrap();
        assert!(rooms.try_recv().is_err(), "released a room before persistence");
        drop(guard);
        if key == "original" {
            tokio::time::timeout(WAIT, state.storage.drain()).await.unwrap();
        } else {
            tokio::time::timeout(WAIT, async {
                while state.storage.revision("copy.wam") == 0 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
        }
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(format!("{key}.wam"))).unwrap()).unwrap();
        assert_eq!(saved["lastCommandId"], key);
        if key == "original" {
            let mut released = [rooms.try_recv().unwrap(), rooms.try_recv().unwrap()];
            released.sort();
            assert_eq!(released, ["!shared:d", "light"]);
        }
        assert!(rooms.try_recv().is_err());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn changing_a_matrix_endpoint_creates_a_new_room_before_releasing_the_saved_one() {
    check_endpoint_switch(
        serde_json::json!({"id":"chat","type":"matrixRoomPropertyData","displayName":"Chat",
        "shouldOpenAutomatically":true}),
        "matrixRoomId",
    )
    .await;
}

#[tokio::test]
async fn changing_an_external_endpoint_keeps_the_saved_resource_on_failure() {
    check_endpoint_switch(serde_json::json!({"id":"light","type":"highlight"}), "resourceId").await;
}

async fn check_endpoint_switch(mut property: serde_json::Value, key: &'static str) {
    use axum::{Json, extract::OriginalUri, http::Method};
    use pb::edit_map_message::Message as E;
    use serde_json::{Value, json};
    use wa_server::wire::{json_from, json_to};

    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let hook =
        axum::Router::new().fallback(move |method: Method, OriginalUri(uri): OriginalUri, Json(mut p): Json<Value>| {
            tx.send((method, uri.path().to_owned(), p.get("serverData").cloned())).unwrap();
            async move {
                if uri.path() == "/missing" && key == "resourceId" {
                    return (axum::http::StatusCode::SERVICE_UNAVAILABLE, Json(Value::Null));
                }
                if uri.path() == "/new" {
                    p["serverData"] = json!({(key):"!new:d"});
                    return (axum::http::StatusCode::CREATED, Json(p));
                }
                (axum::http::StatusCode::OK, Json(p))
            }
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, hook).await.unwrap() });

    let dir = std::env::temp_dir().join(format!("wa-room-switch-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("map.wam");
    let mut wam = wa_core::wam::Wam::fresh("./t.tmj", b"{}").into_document();
    property["resourceUrl"] = format!("{endpoint}/old").into();
    property["serverData"] = json!({(key):"!old:d"});
    wam["areas"] =
        json!([{"id":"area","name":"Lobby","x":1,"y":2,"width":32,"height":32,"visible":true,"properties":[property]}]);
    std::fs::write(&path, wam.to_string()).unwrap();
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "true"),
        ("WHITELISTED_RESOURCE_URLS", &endpoint),
    ])
    .await;
    let room = "http://play.test/~/map.wam";
    let (mut alice, mut inbox) = bot(&server, room, "Alice", 100, 100).await;
    let guard = state.storage.hold_writes().await;
    for route in ["missing", "new"] {
        property["resourceUrl"] = format!("{endpoint}/{route}").into();
        let update = pb::ModifyAreaMessage {
            id: "area".into(),
            modify_properties: Some(true),
            properties: vec![json_to(&property)],
            ..Default::default()
        };
        alice.send(edit(route, E::ModifyAreaMessage(update))).await.unwrap();
        let command = inbox.expect(WAIT, |m| edit_echo(m).filter(|cmd| cmd.id == route).cloned()).await.unwrap();
        assert_eq!(requests.try_recv().unwrap(), (Method::POST, format!("/{route}"), None));
        let message = command.edit_map_message.unwrap().message.unwrap();
        if route == "missing" {
            assert!(matches!(message, E::ErrorCommandMessage(_)));
        } else {
            let E::ModifyAreaMessage(area) = message else { panic!("expected area update") };
            assert_eq!(json_from(&area.properties[0])["serverData"][key], "!new:d");
        }
        assert!(requests.try_recv().is_err());
    }
    drop(guard);
    tokio::time::timeout(WAIT, state.storage.drain()).await.unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["areas"][0]["properties"][0]["serverData"][key], "!new:d");
    assert_eq!(requests.try_recv().unwrap(), (Method::DELETE, "/old".into(), Some(json!({(key):"!old:d"}))));
    assert!(requests.try_recv().is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn failed_attachment_copies_leave_originals_and_existing_destinations_alone() {
    use pb::edit_map_message::Message as E;
    use serde_json::json;
    use wa_server::wire::json_to;

    for collision in [false, true] {
        let root = std::env::temp_dir().join(format!("wa-copy-rollback-{}", uuid::Uuid::new_v4()));
        let files = root.join("private/files");
        let sounds = root.join("assets/sounds");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::create_dir_all(&sounds).unwrap();
        let map = root.join("floor.wam");
        let original = wa_core::wam::Wam::fresh("./floor.tmj", b"{}").to_json();
        std::fs::write(&map, &original).unwrap();
        std::fs::write(files.join("report-src.pdf"), "original").unwrap();
        std::fs::write(sounds.join("bell-src.mp3"), "sound").unwrap();
        let destination = sounds.join("bell-copy.mp3");
        if collision {
            std::fs::write(&destination, "existing").unwrap();
        } else {
            std::fs::create_dir(root.join("floor.wam.tmp")).unwrap();
        }
        let (server, _, state) = start_state(&[
            ("SECRET_KEY", "test"),
            ("STORAGE_DIRECTORY", root.to_str().unwrap()),
            ("ENABLE_MAP_EDITOR", "true"),
            ("MAP_EDITOR_ALLOW_ALL_USERS", "true"),
        ])
        .await;
        let (mut editor, mut inbox) = bot(&server, "http://play.test/~/floor.wam", "Alice", 100, 100).await;
        let area = pb::CreateAreaMessage {
            id: "copy".into(),
            width: 32,
            height: 32,
            properties: vec![
                json_to(
                    &json!({"type":"openFile","id":"doc","name":"report.pdf","link":"http://maps.test/private/files/report-src.pdf"}),
                ),
                json_to(
                    &json!({"type":"playAudio","id":"copy","audioName":"bell.mp3","audioLink":"http://maps.test/assets/sounds/bell-src.mp3"}),
                ),
            ],
            ..Default::default()
        };
        editor.send(edit("copy", E::CreateAreaMessage(area))).await.unwrap();
        let command = inbox.expect(WAIT, |m| edit_echo(m).filter(|cmd| cmd.id == "copy").cloned()).await.unwrap();
        let reply = command.edit_map_message.unwrap().message.unwrap();
        if collision {
            assert!(matches!(reply, E::ErrorCommandMessage(_)));
        } else {
            assert!(matches!(reply, E::CreateAreaMessage(_)));
        }
        tokio::time::timeout(WAIT, state.storage.drain()).await.unwrap();
        assert_eq!(std::fs::read(&map).unwrap(), original);
        assert_eq!(std::fs::read(files.join("report-src.pdf")).unwrap(), b"original");
        assert_eq!(std::fs::read(sounds.join("bell-src.mp3")).unwrap(), b"sound");
        assert!(!files.join("report-doc.pdf").exists());
        if collision {
            assert_eq!(std::fs::read(&destination).unwrap(), b"existing");
        } else {
            assert!(!destination.exists());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn copied_audio_links_preserve_literal_plus_signs_in_playback_and_storage() {
    use pb::edit_map_message::Message as E;
    use serde_json::{Value, json};
    let root = std::env::temp_dir().join(format!("wa-copy-audio-{}", uuid::Uuid::new_v4()));
    let sounds = root.join("assets/sounds");
    std::fs::create_dir_all(&sounds).unwrap();
    let map = root.join("floor.wam");
    std::fs::write(&map, wa_core::wam::Wam::fresh("./floor.tmj", b"{}").to_json()).unwrap();
    std::fs::write(sounds.join("A+B-src.mp3"), "plus").unwrap();
    std::fs::write(sounds.join("A B-copy.mp3"), "space").unwrap();
    let (server, maps, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", root.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "true"),
    ])
    .await;
    let (mut editor, mut inbox) = bot(&server, "http://play.test/~/floor.wam", "Alice", 100, 100).await;
    let area = pb::CreateAreaMessage {
        id: "stage".into(),
        width: 32,
        height: 32,
        properties: vec![wa_server::wire::json_to(&json!({
            "type":"playAudio","id":"copy","audioName":"A+B.mp3",
            "audioLink":format!("{maps}/assets/sounds/A%2BB-src.mp3?lang=en#start")
        }))],
        ..Default::default()
    };
    editor.send(edit("duplicate", E::CreateAreaMessage(area))).await.unwrap();
    let command = inbox.expect(WAIT, |m| edit_echo(m).filter(|cmd| cmd.id == "duplicate").cloned()).await.unwrap();
    let E::CreateAreaMessage(echo) = command.edit_map_message.unwrap().message.unwrap() else { panic!("copy failed") };
    let property = wa_server::wire::json_from(&echo.properties[0]);
    let url = property["audioLink"].as_str().unwrap();
    assert_eq!(reqwest::get(url).await.unwrap().text().await.unwrap(), "plus");
    assert_eq!(url, format!("{maps}/assets/sounds/A%2BB-copy.mp3?lang=en#start"));
    tokio::time::timeout(WAIT, state.storage.drain()).await.unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(map).unwrap()).unwrap();
    assert_eq!(saved["areas"][0]["properties"][0]["audioLink"], url);
    std::fs::remove_dir_all(root).unwrap();
}

struct SharedMaps {
    server: String,
    peer: wa_server::AppState,
    writer: String,
    state: wa_server::AppState,
    maps: String,
}

async fn shared_maps(root: &std::path::Path) -> SharedMaps {
    let mut vars = vec![
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", root.to_str().unwrap()),
        ("ENABLE_MAP_EDITOR", "true"),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
        ("SERVER_MODERATION_TOKEN", "read"),
        ("SERVER_MAP_CHANGE_TOKEN", "maps"),
    ];
    let (server, _, peer) = start_state(&vars).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let routes = wa_server::moderation_peers::listener(&peer).unwrap().1;
    tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    vars.push(("SERVER_MODERATION_PEERS", &addr));
    let (writer, maps, state) = start_state(&vars).await;
    SharedMaps { server, maps, peer, writer, state }
}

#[tokio::test]
async fn replica_editor_refreshes_peer_aliases_only_after_the_save_commits() {
    use pb::edit_map_message::Message as E;
    let dir = tempfile::tempdir().unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::create_dir(dir.path().join("maps")).unwrap();
    for key in ["maps/t.wam", "maps/u.wam"] {
        std::fs::write(dir.path().join(key), wam).unwrap();
    }
    std::fs::write(dir.path().join("maps/t.tmj"), TILED_MAP).unwrap();
    let SharedMaps { server, peer, writer, state, .. } = shared_maps(dir.path()).await;
    let room = "http://play.test/~/maps/t.wam";
    let (mut alice, mut author) = bot(&writer, room, "Alice", 100, 100).await;
    let (mut bob, mut reader) = bot(&server, room, "Bob", 100, 100).await;
    let (_alias, mut alias) = bot(&server, &format!("{room}?tenant=one"), "Alias", 100, 100).await;
    let (_other, mut sibling) = bot(&server, "http://play.test/~/maps/u.wam", "Other", 100, 100).await;
    let before = peer.storage.generation("maps/t.wam");
    let untouched = peer.storage.generation("maps/u.wam");
    let area = |id: &str| {
        edit(
            id,
            E::CreateAreaMessage(pb::CreateAreaMessage {
                id: id.into(),
                x: 32,
                y: 64,
                width: 96,
                height: 64,
                ..Default::default()
            }),
        )
    };
    let echo = |id: &'static str| {
        move |msg: &Incoming| {
            let cmd = edit_echo(msg)?;
            (cmd.id == id && matches!(cmd.edit_map_message.as_ref()?.message, Some(E::CreateAreaMessage(_))))
                .then_some(())
        }
    };
    let refresh = |msg: &Incoming| matches!(msg, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(());
    let path = dir.path().join("maps/t.wam");
    let read = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap();

    let held = state.storage.hold_writes().await;
    alice.send(area("first")).await.unwrap();
    author.expect(WAIT, echo("first")).await.unwrap();
    assert_eq!(peer.storage.generation("maps/t.wam"), before);
    assert!(read()["areas"].as_array().unwrap().is_empty());
    drop(held);
    reader.expect(WAIT, refresh).await.unwrap();
    assert_eq!(read()["lastCommandId"], "first");
    assert_ne!(peer.storage.generation("maps/t.wam"), before);
    alias.expect(WAIT, refresh).await.unwrap();
    assert_eq!(peer.storage.generation("maps/u.wam"), untouched);
    assert!(author.expect(Duration::from_millis(150), refresh).await.is_err());
    assert!(sibling.expect(Duration::from_millis(150), refresh).await.is_err());

    // A delayed edit to a missing object still reaches the sender and the replay queue.
    reader.clear();
    let saved = read();
    let generation = peer.storage.generation("maps/t.wam");
    for (id, update) in [
        (
            "late-move",
            E::ModifyEntityMessage(pb::ModifyEntityMessage {
                id: "removed".into(),
                x: 80,
                y: 20,
                ..Default::default()
            }),
        ),
        (
            "late-rename",
            E::ModifyAreaMessage(pb::ModifyAreaMessage {
                id: "removed".into(),
                name: Some("Old desk".into()),
                ..Default::default()
            }),
        ),
    ] {
        alice.send(edit(id, update.clone())).await.unwrap();
        let echoed = author.expect(WAIT, |msg| edit_echo(msg).filter(|c| c.id == id).cloned()).await.unwrap();
        assert_eq!(echoed.edit_map_message.unwrap().message, Some(update));
    }
    tokio::time::timeout(WAIT, state.storage.drain()).await.unwrap();
    assert_eq!(read(), saved);
    assert_eq!(peer.storage.generation("maps/t.wam"), generation);
    assert!(reader.expect(Duration::from_millis(150), refresh).await.is_err());
    let replay = replay_edits(&writer, room, Some("first")).await;
    assert_eq!(replay.iter().map(|cmd| cmd.id.as_str()).collect::<Vec<_>>(), ["late-move", "late-rename"]);

    bob.send(area("second")).await.unwrap();
    reader.expect(WAIT, echo("second")).await.unwrap();
    tokio::time::timeout(WAIT, peer.storage.drain()).await.unwrap();
    let saved = read();
    assert_eq!(saved["lastCommandId"], "second");
    assert_eq!(saved["areas"][0]["id"], "first");
    assert_eq!(saved["areas"][1]["id"], "second");
}

#[tokio::test]
async fn replica_zip_refreshes_only_replaced_files_even_without_a_local_room() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("maps")).unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    for name in ["t.wam", "u.wam", "idle.wam"] {
        std::fs::write(dir.path().join("maps").join(name), wam).unwrap();
    }
    std::fs::write(dir.path().join("maps/t.tmj"), TILED_MAP).unwrap();
    let SharedMaps { server, maps, peer, .. } = shared_maps(dir.path()).await;
    let (_one, mut first) = bot(&server, "http://play.test/~/maps/u.wam", "Alice", 100, 100).await;
    let (_two, mut alias) = bot(&server, "http://play.test/~/maps//%75.wam", "Bob", 100, 100).await;
    let (_three, mut retained) = bot(&server, "http://play.test/~/maps/t.wam", "Carol", 100, 100).await;
    let generation = |key: &str| peer.storage.generation(key);
    let untouched = generation("maps/t.wam");
    let idle = generation("maps/idle.wam");
    let previous = generation("maps/u.wam");
    let zip = zip_of(&[("maps/t.tmj", TILED_MAP), ("maps/u.wam", wam), ("maps/idle.wam", wam)]);
    let mut body = b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n".to_vec();
    body.extend_from_slice(&zip);
    body.extend_from_slice(b"\r\n--XyZ--\r\n");
    let response = reqwest::Client::new()
        .post(format!("{maps}/upload"))
        .bearer_auth("t")
        .header("content-type", "multipart/form-data; boundary=XyZ")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_ne!(generation("maps/u.wam"), previous);
    assert_ne!(generation("maps/idle.wam"), idle);
    assert_eq!(generation("maps/t.wam"), untouched);
    let refresh = |m: &Incoming| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(());
    first.expect(WAIT, refresh).await.unwrap();
    alias.expect(WAIT, refresh).await.unwrap();
    assert!(retained.expect(Duration::from_millis(200), refresh).await.is_err());
}

#[tokio::test]
async fn accepted_replica_updates_outlive_the_rpc_and_recheck_delayed_deletions() {
    let dir = tempfile::tempdir().unwrap();
    let wam = wa_core::wam::Wam::fresh("./t.tmj", b"{}").to_json();
    let file = dir.path().join("room.wam");
    std::fs::write(&file, &wam).unwrap();
    std::fs::write(dir.path().join("t.tmj"), TILED_MAP).unwrap();
    let SharedMaps { server, maps, peer, .. } = shared_maps(dir.path()).await;
    let (_bot, mut inbox) = bot(&server, "http://play.test/~/room.wam", "Alice", 100, 100).await;
    let url = format!("{maps}/room.wam");
    let http = reqwest::Client::new();
    let refresh = |msg: &Incoming| matches!(msg, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(());
    let deleted = |msg: &Incoming| matches!(msg, Incoming::Top(Top::DeleteMapMessage(_))).then_some(());
    let held = peer.storage.hold_writes().await;
    let patch = serde_json::json!([{"op":"add","path":"/metadata","value":{"name":"Edited"}}]);
    let response = http.patch(&url).bearer_auth("t").json(&patch).send().await.unwrap();
    assert_eq!(response.status(), 200);
    drop(held);
    inbox.expect(WAIT, refresh).await.unwrap();
    inbox.clear();

    let held = peer.storage.hold_writes().await;
    assert_eq!(http.delete(&url).bearer_auth("t").send().await.unwrap().status(), 204);
    assert!(!file.exists());
    std::fs::write(&file, &wam).unwrap();
    drop(held);
    inbox.expect(WAIT, refresh).await.unwrap();
    assert!(inbox.seen().iter().find_map(deleted).is_none());
    assert_eq!(http.delete(&url).bearer_auth("t").send().await.unwrap().status(), 204);
    inbox.expect(WAIT, deleted).await.unwrap();
}

#[tokio::test]
async fn replica_put_patch_and_delete_follow_the_physical_wam_key() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    for folder in ["office", "office2"] {
        std::fs::create_dir(dir.path().join(folder)).unwrap();
        std::fs::write(dir.path().join(folder).join("room.wam"), wam).unwrap();
        std::fs::write(dir.path().join(folder).join("t.tmj"), TILED_MAP).unwrap();
    }
    let SharedMaps { server, maps, peer, .. } = shared_maps(dir.path()).await;
    let (_one, mut inbox) = bot(&server, "http://play.test/~/office/room.wam", "Alice", 100, 100).await;
    let (_two, mut sibling) = bot(&server, "http://play.test/~/office2/room.wam", "Bob", 100, 100).await;
    let url = format!("{maps}/office/room.wam");
    let http = reqwest::Client::new();
    let key = "office/room.wam";
    let sibling_key = "office2/room.wam";
    let other = peer.storage.generation(sibling_key);
    for request in [
        http.put(&url).header("content-type", "application/octet-stream").body(wam),
        http.patch(&url).json(&json!([{"op":"add","path":"/vendor/tags","value":["office"]}])),
    ] {
        let before = peer.storage.generation(key);
        assert_eq!(request.bearer_auth("t").send().await.unwrap().status(), 200);
        assert_ne!(before, peer.storage.generation(key));
        inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
        inbox.clear();
    }
    #[cfg(unix)]
    std::fs::write(dir.path().join(r"office/old\sprite.png"), b"legacy").unwrap();
    let before = peer.storage.generation(key);
    assert_eq!(http.delete(format!("{maps}/office/")).bearer_auth("t").send().await.unwrap().status(), 204);
    assert_ne!(before, peer.storage.generation(key));
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::DeleteMapMessage(_))).then_some(())).await.unwrap();
    assert_eq!(other, peer.storage.generation(sibling_key));
    assert!(
        sibling
            .expect(Duration::from_millis(200), |m| matches!(
                m,
                Incoming::Top(Top::RefreshRoomMessage(_) | Top::DeleteMapMessage(_))
            )
            .then_some(()))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn replica_file_updates_reach_wam_aliases_known_only_to_the_reader() {
    let dir = tempfile::tempdir().unwrap();
    let wam = r#"{"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]}"#;
    std::fs::write(dir.path().join("t.tmj"), TILED_MAP).unwrap();
    std::fs::write(dir.path().join("Café Hall"), wam).unwrap();
    let SharedMaps { server, maps, peer, .. } = shared_maps(dir.path()).await;
    let (_owner, mut inbox) = bot(&server, "http://play.test/~/Caf%C3%A9%20Hall", "Alice", 100, 100).await;
    let url = format!("{maps}/Caf%C3%A9%20Hall");
    let http = reqwest::Client::new();
    let before = peer.storage.generation("Café Hall");
    assert_eq!(
        http.put(&url)
            .header("content-type", "application/octet-stream")
            .body(wam)
            .bearer_auth("t")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_ne!(before, peer.storage.generation("Café Hall"));
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
    assert_eq!(http.delete(&url).bearer_auth("t").send().await.unwrap().status(), 204);
    inbox.expect(WAIT, |m| matches!(m, Incoming::Top(Top::DeleteMapMessage(_))).then_some(())).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn root_archive_and_delete_keep_the_same_shared_writer_lock() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("storage");
    std::fs::create_dir(&root).unwrap();
    let mount = dir.path().join("mount");
    symlink(&root, &mount).unwrap();
    let SharedMaps { maps, .. } = shared_maps(&mount).await;
    let client = reqwest::Client::new();
    let lock = root.join(".wa-upload-lock");
    let held = std::fs::File::options().create_new(true).read(true).write(true).open(&lock).unwrap();
    let inode = held.metadata().unwrap().ino();
    held.try_lock().unwrap();
    let upload = upload_map_archive(&client, &maps, "scene.tmj", TILED_MAP);
    tokio::pin!(upload);
    assert!(tokio::time::timeout(Duration::from_millis(150), &mut upload).await.is_err());
    held.unlock().unwrap();
    assert_eq!(tokio::time::timeout(WAIT, upload).await.unwrap().status(), 200);
    assert_eq!(std::fs::metadata(&lock).unwrap().ino(), inode);
    assert!(root.join("scene.wam").is_file());
    assert_eq!(client.delete(format!("{maps}/")).bearer_auth("t").send().await.unwrap().status(), 204);
    assert!(!root.join("scene.wam").exists());
    assert_eq!(std::fs::metadata(&lock).unwrap().ino(), inode);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_disk_patches_preserve_every_successful_replica_update() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("shared.wam");
    std::fs::write(
        &path,
        r#"{"version":"2.1.0","mapUrl":"./m.tmj","areas":[],"entities":{},"entityCollections":[],"metadata":{}}"#,
    )
    .unwrap();
    let mut requests = Vec::new();
    let client = reqwest::Client::new();
    for i in 0..8 {
        let (_, maps) = start_with(&[
            ("SECRET_KEY", "test"),
            ("STORAGE_DIRECTORY", root.path().to_str().unwrap()),
            ("ENABLE_BEARER_AUTHENTICATION", "true"),
            ("AUTHENTICATION_TOKEN", "t"),
            ("SERVER_MODERATION_TOKEN", "read"),
            ("SERVER_MAP_CHANGE_TOKEN", "maps"),
        ])
        .await;
        requests.push(
            client
                .patch(format!("{maps}/shared.wam"))
                .bearer_auth("t")
                .json(&serde_json::json!([{"op":"add","path":format!("/metadata/k{i}"),"value":i}]))
                .send(),
        );
    }
    for reply in futures_util::future::join_all(requests).await {
        assert_eq!(reply.unwrap().status(), 200);
    }
    let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    for i in 0..8 {
        assert_eq!(saved["metadata"][format!("k{i}")], i);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn shared_disk_refreshes_the_editor_when_a_replacement_wins_before_notification() {
    use pb::edit_map_message::Message as E;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("maps")).unwrap();
    let path = dir.path().join("maps/t.wam");
    let mut map =
        serde_json::json!({"version":"2.1.0","mapUrl":"./t.tmj","areas":[],"entities":{},"entityCollections":[]});
    std::fs::write(&path, map.to_string()).unwrap();
    let SharedMaps { writer: server, state, peer, .. } = shared_maps(dir.path()).await;
    let before = peer.storage.generation("maps/t.wam");
    let (mut alice, mut inbox) = bot(&server, "http://play.test/~/maps/t.wam", "Alice", 100, 100).await;
    let area = |id: &str| {
        E::CreateAreaMessage(pb::CreateAreaMessage {
            id: id.into(),
            x: 32,
            y: 64,
            width: 96,
            height: 64,
            ..Default::default()
        })
    };
    let held = state.storage.hold_writes().await;
    alice.send(edit("old", area("stale"))).await.unwrap();
    inbox.expect(WAIT, |msg| edit_echo(msg).filter(|cmd| cmd.id == "old").map(|_| ())).await.unwrap();
    map["metadata"] = serde_json::json!({"name":"Replacement"});
    std::fs::write(&path, map.to_string()).unwrap();
    drop(held);
    inbox.expect(WAIT, |msg| matches!(msg, Incoming::Top(Top::RefreshRoomMessage(_))).then_some(())).await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), map.to_string());
    assert_eq!(peer.storage.generation("maps/t.wam"), before);
    alice.send(edit("new", area("fresh"))).await.unwrap();
    tokio::time::timeout(WAIT, async {
        loop {
            let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved["metadata"]["name"], "Replacement");
            if saved["areas"][0]["id"] == "fresh" {
                assert_eq!(saved["areas"].as_array().unwrap().len(), 1);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(WAIT, state.storage.drain()).await.unwrap();
    assert_eq!(peer.storage.generation("maps/t.wam"), before + 1);
}

#[tokio::test]
async fn custom_entity_uploads_preserve_existing_owners_and_images() {
    use wa_core::wam::Editor;
    use wa_server::{custom_entities, map_storage::Storage};
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::new(dir.path());
    let original = pb::UploadEntityMessage {
        id: "lamp".into(),
        name: "Lamp".into(),
        owner_id: Some("alice".into()),
        image_path: "lamp.png".into(),
        file: vec![1, 2].into(),
        ..Default::default()
    };
    let upload = async |message: pb::UploadEntityMessage| custom_entities::upload(&storage, "", &message).await;
    upload(original.clone()).await.unwrap();
    let path = dir.path().join("assets/entities");
    let collection = path.join("entities.json");
    let before = std::fs::read(&collection).unwrap();
    upload(original.clone()).await.unwrap();
    for conflict in [
        pb::UploadEntityMessage { owner_id: Some("bob".into()), ..original.clone() },
        pb::UploadEntityMessage { name: "Desk".into(), ..original.clone() },
        pb::UploadEntityMessage { file: vec![3].into(), ..original.clone() },
        pb::UploadEntityMessage { id: "desk".into(), image_path: "nested/lamp.png".into(), ..original.clone() },
        pb::UploadEntityMessage { image_path: "other.png".into(), ..original.clone() },
    ] {
        assert!(upload(conflict).await.is_err());
        assert_eq!(std::fs::read(&collection).unwrap(), before);
        assert_eq!(std::fs::read(path.join("lamp.png")).unwrap(), [1, 2]);
        assert!(!path.join("other.png").exists());
    }
    let bob = Editor { uuid: "bob", can_edit: false, tags: &[] };
    let rename = pb::ModifyCustomEntityMessage { id: "lamp".into(), name: "Bob".into(), ..Default::default() };
    assert!(custom_entities::modify(&storage, "", &rename, bob).await.is_err());
    assert!(custom_entities::delete(&storage, "", "lamp", bob).await.is_err());
    assert_eq!(std::fs::read(&collection).unwrap(), before);
    std::fs::write(&collection, b"broken").unwrap();
    assert!(upload(pb::UploadEntityMessage { image_path: "new.png".into(), ..original }).await.is_err());
    assert!(!path.join("new.png").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn shared_disk_custom_entity_uploads_have_one_winner_and_rollback_failed_publications() {
    use wa_server::custom_entities::upload;
    let dir = tempfile::tempdir().unwrap();
    let settings = [
        ("SECRET_KEY", "fixture"),
        ("SERVER_MODERATION_TOKEN", "reader"),
        ("SERVER_MAP_CHANGE_TOKEN", "maps"),
        ("STORAGE_DIRECTORY", dir.path().to_str().unwrap()),
    ];
    let (_, _, a) = start_state(&settings).await;
    let (_, _, b) = start_state(&settings).await;
    let image = |owner: &str| pb::UploadEntityMessage {
        id: "lamp".into(),
        owner_id: Some(owner.into()),
        image_path: format!("{owner}.png"),
        file: owner.as_bytes().to_vec().into(),
        ..Default::default()
    };
    let (alice, bob) = (image("alice"), image("bob"));
    let folder = dir.path().join("assets/entities");
    let blocker = folder.join("entities.json.tmp");
    std::fs::create_dir_all(&blocker).unwrap();
    assert!(upload(&a.storage, "", &alice).await.is_err());
    assert!(!folder.join("alice.png").exists());
    std::fs::remove_dir(blocker).unwrap();
    let (left, right) = tokio::join!(upload(&a.storage, "", &alice), upload(&b.storage, "", &bob));
    assert_ne!(left.is_ok(), right.is_ok());
    let (winner, loser) = if left.is_ok() { ("alice", "bob") } else { ("bob", "alice") };
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(folder.join("entities.json")).unwrap()).unwrap();
    assert_eq!(index["collection"][0]["ownerId"], winner);
    assert_eq!(std::fs::read(folder.join(format!("{winner}.png"))).unwrap(), winner.as_bytes());
    assert!(!folder.join(format!("{loser}.png")).exists());
}

#[tokio::test]
async fn put_stores_only_the_documented_media_types() {
    let dir = tempfile::tempdir().unwrap();
    let (_, maps) = start_with(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", dir.path().to_str().unwrap()),
        ("ENABLE_BEARER_AUTHENTICATION", "true"),
        ("AUTHENTICATION_TOKEN", "t"),
    ])
    .await;
    let http = reqwest::Client::new();
    std::fs::write(dir.path().join("notes.txt"), "original").unwrap();
    let put = async |name: &str, media: Option<&str>| {
        let mut request = http.put(format!("{maps}/{name}")).bearer_auth("t").body("replacement");
        if let Some(media) = media {
            request = request.header("content-type", media);
        }
        request.send().await.unwrap()
    };
    for media in [None, Some("text/plain"), Some("application/x-www-form-urlencoded"), Some("image/png")] {
        for name in ["notes.txt", "new.txt"] {
            let response = put(name, media).await;
            assert_eq!(response.status(), 415, "{name} as {media:?}");
            assert!(response.text().await.unwrap().starts_with("Unsupported mime-type."));
        }
        assert_eq!(std::fs::read_to_string(dir.path().join("notes.txt")).unwrap(), "original");
        assert!(!dir.path().join("new.txt").exists());
    }
    assert_eq!(put("notes.txt", Some("application/octet-stream")).await.status(), 200);
    assert_eq!(std::fs::read_to_string(dir.path().join("notes.txt")).unwrap(), "replacement");
}
