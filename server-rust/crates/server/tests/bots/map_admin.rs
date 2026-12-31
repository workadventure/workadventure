//! Admin-facing map-storage calls, observed through HTTP on both sides.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use axum::{
    Json, Router,
    extract::Query,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::harness::{TILED_MAP, WAIT, start_with, zip_of};

const WAM: &str = r#"{"version":"2.1.0","mapUrl":"./old.tmj","areas":[],"entities":{},"entityCollections":[],"metadata":{"name":"Old","description":"Old description","areasSearchable":3},"vendor":{"tags":["team"]}}"#;

struct Fixture {
    play: String,
    maps: String,
    dir: std::path::PathBuf,
    events: mpsc::UnboundedReceiver<Value>,
    templates: Arc<AtomicUsize>,
    template_gate: Arc<tokio::sync::Mutex<()>>,
}

impl Fixture {
    async fn start() -> Self {
        Self::with_templates(vec![WAM.to_owned()]).await
    }

    async fn with_templates(responses: Vec<String>) -> Self {
        let (send, events) = mpsc::unbounded_channel();
        let templates = Arc::new(AtomicUsize::new(0));
        let calls = templates.clone();
        let template_gate = Arc::new(tokio::sync::Mutex::new(()));
        let gate = template_gate.clone();
        let admin = Router::new()
            .route(
                "/authorize",
                get(|headers: HeaderMap, Query(q): Query<std::collections::HashMap<String, String>>| async move {
                    if q.get("domain").is_some_and(|d| d == "tenant.test:8443")
                        && headers.get("x-api-key").is_some_and(|k| k == "delegated")
                    {
                        StatusCode::NO_CONTENT
                    } else {
                        StatusCode::FORBIDDEN
                    }
                }),
            )
            .route(
                "/hook",
                post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    if headers.get("authorization").is_none_or(|h| h != "hook-token") {
                        return StatusCode::UNAUTHORIZED;
                    }
                    send.send(body).unwrap();
                    StatusCode::NO_CONTENT
                }),
            )
            .route(
                "/template",
                get(move || {
                    let body = responses.get(calls.fetch_add(1, Ordering::SeqCst)).cloned();
                    let gate = gate.clone();
                    async move {
                        let _guard = gate.lock().await;
                        body.ok_or(StatusCode::SERVICE_UNAVAILABLE)
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, admin).await });
        let dir = std::env::temp_dir().join(format!("wa-map-admin-{}", uuid::Uuid::new_v4()));
        let (play, maps) = start_with(&[
            ("SECRET_KEY", "test"),
            ("ENABLE_MAP_EDITOR", "true"),
            ("PUBLIC_MAP_STORAGE_URL", "https://tenant.test:8443"),
            ("STORAGE_DIRECTORY", dir.to_str().unwrap()),
            ("ENABLE_BEARER_AUTHENTICATION", "true"),
            ("AUTHENTICATION_TOKEN", "local"),
            ("AUTHENTICATION_VALIDATOR_URL", &format!("{base}/authorize")),
            ("WEB_HOOK_URL", &format!("{base}/hook")),
            ("WEB_HOOK_API_TOKEN", "hook-token"),
            ("WAM_TEMPLATE_URL", &format!("{base}/template")),
        ])
        .await;
        Self { play, maps, dir, events, templates, template_gate }
    }

    async fn list(&self) -> Value {
        reqwest::Client::new()
            .get(format!("{}/maps", self.maps))
            .header("host", "tenant.test:8443")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn expect_no_webhook(&mut self) {
        // A webhook is sent by a detached task, potentially after the upload response.
        assert!(tokio::time::timeout(std::time::Duration::from_millis(150), self.events.recv()).await.is_err());
    }

    async fn event(&mut self) -> Value {
        tokio::time::timeout(WAIT, self.events.recv()).await.unwrap().unwrap()
    }

    async fn upload(&self, files: &[(&str, &str)]) -> StatusCode {
        self.upload_to("", files).await
    }

    async fn upload_to(&self, directory: &str, files: &[(&str, &str)]) -> StatusCode {
        let mut data =
            format!("--XyZ\r\nContent-Disposition: form-data; name=\"directory\"\r\n\r\n{directory}\r\n").into_bytes();
        data.extend_from_slice(b"--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.zip\"\r\n\r\n");
        data.extend(zip_of(files));
        data.extend_from_slice(b"\r\n--XyZ--\r\n");
        reqwest::Client::new()
            .post(format!("{}/upload", self.maps))
            .header("x-forwarded-host", "proxy.test")
            .header("x-map-storage-host", "tenant.test:8443")
            .header("content-type", "multipart/form-data; boundary=XyZ")
            .bearer_auth("delegated")
            .body(data)
            .send()
            .await
            .unwrap()
            .status()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn upload_discovery_uses_the_public_proxy_hop_and_keeps_its_port() {
    for direct in ["", "https://uploads.test/direct"] {
        let (_, maps) =
            start_with(&[("SECRET_KEY", "test"), ("DIRECT_UPLOAD_URL", direct), ("PATH_PREFIX", "/storage///")]).await;
        let mounted: Value = reqwest::get(format!("{maps}/storage/upload-endpoint"))
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let fallback = format!("{maps}/storage/upload");
        assert_eq!(mounted["url"], if direct.is_empty() { fallback.as_str() } else { direct });
        let root: Value = reqwest::Client::new()
            .get(format!("{maps}/upload-endpoint"))
            .header("x-forwarded-prefix", "/")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let root_upload = format!("{maps}/upload");
        assert_eq!(root["url"], if direct.is_empty() { root_upload.as_str() } else { direct });
        let body: Value = reqwest::Client::new()
            .get(format!("{maps}/upload-endpoint"))
            .header("host", "private.test")
            .header("x-map-storage-host", "tenant.test")
            .header("x-forwarded-proto", "https, http")
            .header("x-forwarded-host", "brand.test:8443, ingress.test")
            .header("x-forwarded-prefix", "/maps/")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(body["url"], if direct.is_empty() { "https://brand.test:8443/maps/upload" } else { direct });
    }
}

#[tokio::test]
async fn validator_checks_the_target_domain_and_webhooks_distinguish_single_writes_from_cache_rebuilds() {
    let mut fixture = Fixture::start().await;
    let http = reqwest::Client::new();
    let url = format!("{}/maps/team.wam", fixture.maps);
    let put = |host: &str| {
        http.put(url.as_str())
            .header("x-forwarded-host", host)
            .bearer_auth("delegated")
            .header("content-type", "application/octet-stream")
            .body(WAM)
    };
    assert_eq!(put("other.test").send().await.unwrap().status(), 401);
    assert!(!fixture.dir.join("maps/team.wam").exists());
    assert_eq!(put("tenant.test:8443, ingress.test").send().await.unwrap().status(), 200);
    assert_eq!(fixture.event().await, json!({"action":"update","domain":"tenant.test:8443","mapPath":"maps/team.wam"}));
    let deleted =
        http.delete(url.as_str()).header("host", "tenant.test:8080").bearer_auth("local").send().await.unwrap();
    assert_eq!(deleted.status(), 204);
    assert_eq!(fixture.event().await, json!({"action":"update","domain":"tenant.test"}));
}

#[tokio::test]
async fn concurrent_first_listings_announce_preexisting_maps_once() {
    let mut fixture = Fixture::start().await;
    std::fs::create_dir_all(fixture.dir.join("maps")).unwrap();
    std::fs::write(fixture.dir.join("maps/seed.wam"), WAM).unwrap();
    let (first, second) = tokio::join!(fixture.list(), fixture.list());
    assert_eq!(first["maps"]["maps/seed.wam"]["mapUrl"], "./old.tmj");
    assert_eq!(second, first);
    assert_eq!(fixture.event().await, json!({"action":"update","domain":"tenant.test"}));
    assert_eq!(fixture.list().await, first);
    fixture.expect_no_webhook().await;
}

#[tokio::test]
async fn direct_upload_targets_the_authorized_world_for_a_single_cache_update() {
    let mut fixture = Fixture::start().await;
    assert_eq!(fixture.upload(&[("map.tmj", TILED_MAP), ("map.wam", WAM)]).await, 200);
    assert_eq!(fixture.event().await, json!({"action":"update","domain":"tenant.test:8443"}));
    assert_eq!(fixture.templates.load(Ordering::SeqCst), 0);
    assert!(fixture.list().await["maps"]["map.wam"].is_object());
    fixture.expect_no_webhook().await;
}

#[tokio::test]
async fn uploads_wait_for_earlier_templates_only_in_the_same_directory() {
    let fixture = Fixture::start().await;
    let gate = fixture.template_gate.lock().await;
    let first = fixture.upload_to("maps", &[("scene.tmj", TILED_MAP)]);
    tokio::pin!(first);
    tokio::select! {
        result = &mut first => panic!("unexpected upload result: {result}"),
        _ = tokio::time::sleep(WAIT) => panic!("template not requested"),
        _ = async {
            while fixture.templates.load(Ordering::SeqCst) == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        } => {}
    }
    let second = fixture.upload_to("./maps/", &[("new.txt", "new")]);
    tokio::pin!(second);
    let other = fixture.upload_to("other", &[("other.txt", "independent")]);
    assert_eq!(tokio::time::timeout(WAIT, other).await.unwrap(), 200);
    assert!(tokio::time::timeout(std::time::Duration::from_millis(200), &mut second).await.is_err());
    drop(gate);
    let (a, b) = tokio::time::timeout(WAIT, async { tokio::join!(first, second) }).await.unwrap();
    assert_eq!(a, 200);
    assert_eq!(b, 200);
    assert_eq!(std::fs::read_to_string(fixture.dir.join("maps/new.txt")).unwrap(), "new");
    assert!(fixture.dir.join("other/other.txt").exists());
}

#[tokio::test]
async fn generated_wam_applies_editor_defaults_to_template_areas_and_entities_before_any_patch() {
    let mut template: Value = serde_json::from_str(WAM).unwrap();
    template["areas"] = json!([{
        "id":"stage","name":"Stage","x":0,"y":0,"width":64,"height":32,"visible":true,
        "properties":[{"id":"listen","type":"listenerMegaphone","speakerZoneName":"main"}]
    }]);
    template["entities"] = json!({"desk":{
        "x":0,"y":0,"prefabRef":{"collectionName":"Office","id":"desk"},
        "properties":[{"id":"call","type":"livekitRoomProperty","roomName":"daily",
            "livekitRoomConfig":{"startWithAudioMuted":true,"startWithVideoMuted":false,"disableChat":true}}]
    }});
    template.as_object_mut().unwrap().remove("vendor");
    let mut fixture = Fixture::with_templates(vec![template.to_string()]).await;
    assert_eq!(fixture.upload(&[("scene.tmj", TILED_MAP)]).await, 200);
    fixture.event().await;
    let stored: Value = serde_json::from_slice(&std::fs::read(fixture.dir.join("scene.wam")).unwrap()).unwrap();
    assert_eq!(
        stored["areas"][0]["properties"][0],
        json!({
            "id":"listen","type":"listenerMegaphone","speakerZoneName":"main",
            "chatEnabled":false,"allowTalking":false,"raiseHandEnabled":true
        })
    );
    assert_eq!(
        stored["entities"]["desk"]["properties"][0]["livekitRoomConfig"],
        json!({
            "startWithAudioMuted":true,"startWithVideoMuted":false,"disableChat":true,"raiseHandEnabled":true
        })
    );
    assert!(stored.get("vendor").is_none());
}

#[tokio::test]
async fn only_a_new_map_requires_the_admin_template_and_a_failed_fetch_preserves_existing_maps() {
    let mut fixture = Fixture::start().await;
    let upload = [("dir/scene.tmj", TILED_MAP)];
    assert_eq!(fixture.upload(&upload).await, 200);
    fixture.event().await;
    let file = fixture.dir.join("dir/scene.wam");
    let content = std::fs::read(&file).unwrap();
    let wam: Value = serde_json::from_slice(&content).unwrap();
    assert_eq!(wam["mapUrl"], "./scene.tmj");
    assert_eq!(wam["metadata"], json!({"name":"T","areasSearchable":3}));
    assert_eq!(wam["vendor"], json!({"tags":["team"]}));
    assert_eq!(fixture.upload(&upload).await, 200);
    fixture.event().await;
    assert_eq!(fixture.templates.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.upload(&[("other.tmj", TILED_MAP)]).await, 500);
    assert_eq!(fixture.templates.load(Ordering::SeqCst), 2);
    assert_eq!(std::fs::read(file).unwrap(), content);
}

#[tokio::test]
async fn each_generated_wam_gets_its_own_template_even_with_identical_basenames() {
    let responses = [1, 2].map(|id| {
        let mut wam: Value = serde_json::from_str(WAM).unwrap();
        wam["vendor"]["id"] = id.into();
        wam.to_string()
    });
    let mut fixture = Fixture::with_templates(responses.into()).await;
    let files = [("north/map.tmj", TILED_MAP), ("south/map.tmj", TILED_MAP)];
    assert_eq!(fixture.upload(&files).await, 200);
    assert_eq!(fixture.templates.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.event().await, json!({"action":"update","domain":"tenant.test:8443"}));
    for (path, id) in [("north/map.wam", 1), ("south/map.wam", 2)] {
        let wam: Value = serde_json::from_slice(&std::fs::read(fixture.dir.join(path)).unwrap()).unwrap();
        assert_eq!(wam["vendor"]["id"], id);
        assert_eq!(wam["mapUrl"], "./map.tmj");
    }
    fixture.expect_no_webhook().await;
}

#[tokio::test]
async fn a_failed_second_template_leaves_the_directory_and_webhooks_untouched() {
    let mut fixture = Fixture::start().await;
    std::fs::create_dir_all(&fixture.dir).unwrap();
    let original = fixture.dir.join("old.wam");
    std::fs::write(&original, WAM).unwrap();
    assert_eq!(fixture.upload(&[("a.tmj", TILED_MAP), ("b.tmj", TILED_MAP)]).await, 500);
    assert_eq!(fixture.templates.load(Ordering::SeqCst), 2);
    assert_eq!(std::fs::read_to_string(original).unwrap(), WAM);
    assert_eq!(std::fs::read_dir(&fixture.dir).unwrap().count(), 1);
    fixture.expect_no_webhook().await;
}

#[tokio::test]
async fn a_late_entity_move_does_not_notify_the_admin() {
    use super::harness::{bot, edit, edit_echo};
    use wa_proto::messages::{ModifyEntityMessage, edit_map_message::Message};

    let mut fixture = Fixture::start().await;
    std::fs::create_dir_all(fixture.dir.join("maps")).unwrap();
    let path = fixture.dir.join("maps/main.wam");
    std::fs::write(&path, WAM).unwrap();
    let (mut editor, mut inbox) = bot(&fixture.play, "http://play.test/~/maps/main.wam", "Alice", 100, 100).await;
    let update = ModifyEntityMessage { id: "deleted".into(), x: 50, y: 60, ..Default::default() };
    editor.send(edit("late", Message::ModifyEntityMessage(update))).await.unwrap();
    inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "late").map(|_| ())).await.unwrap();
    fixture.expect_no_webhook().await;
    assert_eq!(std::fs::read_to_string(path).unwrap(), WAM);
}

#[tokio::test]
async fn an_editor_rename_notifies_the_admin_after_the_new_listing_is_readable() {
    use super::harness::{bot, edit, edit_echo};
    use wa_proto::messages::{ModifiyWamMetadataMessage, edit_map_message::Message};

    let mut fixture = Fixture::start().await;
    std::fs::create_dir_all(fixture.dir.join("maps")).unwrap();
    let path = fixture.dir.join("maps/main.wam");
    let mut map: Value = serde_json::from_str(WAM).unwrap();
    map["vendor"] = json!([{"id":"acl-1"}]);
    std::fs::write(&path, map.to_string()).unwrap();
    std::fs::write(fixture.dir.join("maps/old.tmj"), TILED_MAP).unwrap();
    let (mut editor, mut inbox) = bot(&fixture.play, "http://play.test/~/maps/main.wam", "Alice", 100, 100).await;
    let rename = ModifiyWamMetadataMessage { name: "Library".into(), ..Default::default() };
    editor.send(edit("rename", Message::ModifiyWamMetadataMessage(rename))).await.unwrap();
    inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "rename").map(|_| ())).await.unwrap();
    assert_eq!(fixture.event().await, json!({"domain":"tenant.test:8443","action":"update","mapPath":"maps/main.wam"}));
    let listing: Value = reqwest::get(format!("{}/maps", fixture.maps)).await.unwrap().json().await.unwrap();
    assert_eq!(listing["maps"]["maps/main.wam"]["metadata"]["name"], "Library");
    assert_eq!(listing["maps"]["maps/main.wam"]["vendor"], map["vendor"]);
    let saved: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["metadata"]["name"], "Library");
    assert_eq!(saved["vendor"], map["vendor"]);
}

#[tokio::test]
async fn generated_map_links_round_trip_reserved_characters_in_the_room_picker() {
    use super::harness::{answer_to, bot};
    use wa_proto::messages::{RoomsFromSameWorldQuery, answer_message::Answer, query_message::Query};

    let mut fixture = Fixture::start().await;
    let name = "maps/Café + #1%20.tmj";
    assert_eq!(fixture.upload(&[(name, TILED_MAP)]).await, 200);
    fixture.event().await;
    let encoded = "Caf%C3%A9%20%2B%20%231%2520";
    let room = format!("/~/maps/{encoded}.wam");
    let (mut client, mut inbox) = bot(&fixture.play, &format!("https://play.test{room}"), "Alice", 100, 100).await;
    let id = client.query(Query::RoomsFromSameWorldQuery(RoomsFromSameWorldQuery {})).await.unwrap();
    let Answer::RoomsFromSameWorldAnswer(answer) = inbox.expect(WAIT, answer_to(id)).await.unwrap() else {
        panic!("expected local room list")
    };
    let [entry] = answer.room_descriptions.as_slice() else { panic!("expected one room") };
    assert_eq!(entry.room_url, room);
    assert_eq!(entry.wam_url.as_ref().unwrap(), &format!("https://tenant.test:8443/maps/{encoded}.wam"));
    let wam: Value = reqwest::get(format!("{}/maps/{encoded}.wam", fixture.maps)).await.unwrap().json().await.unwrap();
    assert_eq!(wam["mapUrl"], format!("./{encoded}.tmj"));
    let url = reqwest::Url::parse(&format!("{}/maps/{encoded}.wam", fixture.maps)).unwrap();
    let tmj = reqwest::get(url.join(wam["mapUrl"].as_str().unwrap()).unwrap()).await.unwrap();
    assert_eq!(tmj.text().await.unwrap(), TILED_MAP);
}

#[tokio::test]
async fn local_wam_aliases_validate_contents_and_keep_editor_permissions() {
    use super::harness::{SCREEN, bot, edit, edit_echo};
    use wa_proto::messages::{ModifiyWamMetadataMessage, edit_map_message::Message};

    let mut fixture = Fixture::start().await;
    std::fs::create_dir_all(fixture.dir.join("maps")).unwrap();
    std::fs::write(fixture.dir.join("maps/old.tmj"), TILED_MAP).unwrap();
    let ordinary = br#"{"version":"2.1.0","mapUrl":"./old.tmj","metadata":{"name":"Ordinary"}}"#;
    let cases: [(&str, &str, &[u8], bool); 4] = [
        ("Café Hall.json", "Caf%C3%A9%20Hall.json", WAM.as_bytes(), true),
        ("lobby", "lobby", WAM.as_bytes(), true),
        ("ordinary.json", "ordinary.json", ordinary, false),
        ("binary", "binary", b"\x89PNG\r\n", false),
    ];
    for (file, encoded, bytes, allowed) in cases {
        let path = fixture.dir.join("maps").join(file);
        std::fs::write(&path, bytes).unwrap();
        let room = format!("http://play.test/~/maps/{encoded}?entry=start");
        if !allowed {
            let refused = wa_bot::Bot::connect(wa_bot::Options {
                server: fixture.play.clone(),
                room_url: room,
                name: "Alice".into(),
                x: 100,
                y: 100,
                viewport: SCREEN,
                availability: 1,
                token: None,
                tab_id: None,
                connection_id: None,
            });
            assert!(tokio::time::timeout(WAIT, refused).await.unwrap().is_err(), "{file}");
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            continue;
        }
        let (mut editor, mut inbox) = bot(&fixture.play, &room, "Alice", 100, 100).await;
        let rename = ModifiyWamMetadataMessage { name: "Library".into(), ..Default::default() };
        editor.send(edit("rename", Message::ModifiyWamMetadataMessage(rename))).await.unwrap();
        let reply = inbox
            .expect(WAIT, |m| edit_echo(m).filter(|c| c.id == "rename")?.edit_map_message.as_ref()?.message.clone())
            .await
            .unwrap();
        assert!(matches!(reply, Message::ModifiyWamMetadataMessage(_)), "{file}");
        let event = fixture.event().await;
        assert_eq!(event["mapPath"], format!("maps/{file}"));
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["metadata"]["name"], "Library");
        assert_eq!(saved["lastCommandId"], "rename");
        if file.ends_with(".json") {
            let delete = reqwest::Client::new()
                .delete(format!("{}/maps/{encoded}", fixture.maps))
                .header("host", "tenant.test:8443")
                .bearer_auth("local")
                .send()
                .await
                .unwrap();
            assert_eq!(delete.status(), 204);
            fixture.event().await;
            inbox
                .expect(WAIT, |m| matches!(m, wa_bot::Incoming::Top(wa_bot::Top::DeleteMapMessage(_))).then_some(()))
                .await
                .unwrap();
            assert!(!path.exists());
        }
    }

    let (restricted, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
        ("STORAGE_DIRECTORY", fixture.dir.to_str().unwrap()),
    ])
    .await;
    let (mut viewer, mut inbox) = bot(&restricted, "http://play.test/~/maps/lobby", "Bob", 100, 100).await;
    let rename = ModifiyWamMetadataMessage { name: "Denied".into(), ..Default::default() };
    viewer.send(edit("denied", Message::ModifiyWamMetadataMessage(rename))).await.unwrap();
    inbox
        .expect(WAIT, |m| {
            let reply = edit_echo(m).filter(|c| c.id == "denied")?;
            matches!(reply.edit_map_message.as_ref()?.message.as_ref()?, Message::ErrorCommandMessage(_)).then_some(())
        })
        .await
        .unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(fixture.dir.join("maps/lobby")).unwrap()).unwrap();
    assert_eq!(saved["metadata"]["name"], "Library");
}

#[tokio::test]
async fn room_picker_accepts_storage_aliases_but_rejects_external_or_invalid_paths() {
    use super::harness::{answer_to, bot};
    use wa_proto::messages::{RoomsFromSameWorldQuery, answer_message::Answer, query_message::Query};

    let fixture = Fixture::start().await;
    assert_eq!(fixture.upload(&[("lobby.json", WAM), ("office.wam", WAM)]).await, 200);
    for (path, allowed) in [("/~/lobby.json", true), ("/_/global/maps.test/hall.tmj", false), ("/~/a%2Fb.json", false)]
    {
        let url = format!("https://play.test{path}");
        let (mut client, mut inbox) = bot(&fixture.play, &url, "Alice", 100, 100).await;
        let id = client.query(Query::RoomsFromSameWorldQuery(RoomsFromSameWorldQuery {})).await.unwrap();
        let answer = inbox.expect(WAIT, answer_to(id)).await.unwrap();
        if allowed {
            let Answer::RoomsFromSameWorldAnswer(list) = answer else { panic!("no list for {path}: {answer:?}") };
            assert!(list.room_descriptions.iter().any(|room| room.room_url == "/~/office.wam"));
        } else {
            assert!(matches!(answer, Answer::Error(_)), "{path}: {answer:?}");
        }
    }
}

#[tokio::test]
async fn only_production_reuses_explicit_map_grants_for_the_same_domain_and_token() {
    for (mode, expected) in [("development", 2), ("production", 1)] {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let parallel = Arc::new(tokio::sync::Barrier::new(2));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let validator = format!("http://{}/authorize", listener.local_addr().unwrap());
        let admin = Router::new().route(
            "/authorize",
            get(move |headers: HeaderMap| {
                let parallel = parallel.clone();
                counter.fetch_add(1, Ordering::SeqCst);
                async move {
                    let (status, policy) = match headers["x-api-key"].to_str().unwrap() {
                        "truncated" => {
                            let short = futures_util::stream::once(async {
                                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                                Ok::<_, std::io::Error>("x")
                            });
                            return axum::response::Response::builder()
                                .header("cache-control", "max-age=60")
                                .header("content-length", "10")
                                .body(axum::body::Body::from_stream(short))
                                .unwrap();
                        }
                        "denied" => (StatusCode::FORBIDDEN, "max-age=60"),
                        "fresh" => {
                            parallel.wait().await;
                            (StatusCode::OK, "no-store, max-age=60")
                        }
                        _ => (StatusCode::OK, "max-age=60"),
                    };
                    (status, [("cache-control", policy)]).into_response()
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(listener, admin).await.unwrap() });
        let (_, maps) = start_with(&[
            ("SECRET_KEY", "test"),
            ("NODE_ENV", mode),
            ("ENABLE_BEARER_AUTHENTICATION", "true"),
            ("AUTHENTICATION_VALIDATOR_URL", &validator),
        ])
        .await;
        let client = reqwest::Client::new();
        // A missing mapUrl yields 400 only after authentication, without fetching a map.
        let check = async |domain: &str, token: &str| {
            client
                .get(format!("{maps}/validate"))
                .header("x-forwarded-host", domain)
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .status()
        };
        for _ in 0..2 {
            assert_eq!(check("a.test", "one").await, 400);
        }
        assert_eq!(calls.load(Ordering::SeqCst), expected);
        assert_eq!(check("b.test", "one").await, 400);
        assert_eq!(check("a.test", "two").await, 400);
        for _ in 0..2 {
            assert_eq!(check("a.test", "denied").await, 401);
            assert_eq!(check("a.test", "truncated").await, 401);
        }
        let pair =
            tokio::time::timeout(WAIT, async { tokio::join!(check("a.test", "fresh"), check("a.test", "fresh")) })
                .await
                .unwrap();
        assert_eq!(pair, (StatusCode::BAD_REQUEST, StatusCode::BAD_REQUEST));
        assert_eq!(calls.load(Ordering::SeqCst), expected + 8);
        task.abort();
    }
}

#[tokio::test]
async fn direct_writes_notify_the_authorized_world_instead_of_the_upload_proxy() {
    let mut fixture = Fixture::start().await;
    let http = reqwest::Client::new();
    let url = format!("{}/maps/team.wam", fixture.maps);
    let request = |builder: reqwest::RequestBuilder| {
        builder
            .header("x-forwarded-host", "proxy.test")
            .header("x-map-storage-host", "tenant.test:8443")
            .header("authorization", "bEaReR delegated")
    };
    let single = json!({"action":"update","domain":"tenant.test:8443","mapPath":"maps/team.wam"});
    let rebuild = json!({"action":"update","domain":"tenant.test:8443"});
    let put = request(http.put(&url)).header("content-type", "application/octet-stream").body(WAM);
    assert_eq!(put.send().await.unwrap().status(), 200);
    assert_eq!(fixture.event().await, single);
    assert_eq!(request(http.patch(&url)).json(&json!([])).send().await.unwrap().status(), 200);
    assert_eq!(fixture.event().await, single);
    for (op, source, destination, status) in
        [("copy", "maps/team.wam", "copy.wam", 201), ("move", "copy.wam", "moved.wam", 200)]
    {
        let response = request(http.post(format!("{}/{op}", fixture.maps)))
            .json(&json!({"source":source,"destination":destination}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(fixture.event().await, rebuild);
    }
    assert_eq!(request(http.delete(&url)).send().await.unwrap().status(), 204);
    assert_eq!(fixture.event().await, rebuild);
}

#[tokio::test]
async fn map_listing_counts_only_searchable_descriptions_after_put() {
    let fixture = Fixture::start().await;
    let mut wam: Value = serde_json::from_str(WAM).unwrap();
    wam["areas"] = json!([{"id":"a","name":"A","x":0,"y":0,"width":32,"height":32,"visible":true,
        "properties":[{"id":"s","type":"silent","searchable":true}]}]);
    wam["entities"] = json!({"chair":{"prefabRef":{"id":"chair","collectionName":"office"},"x":0,"y":0,
        "properties":[{"id":"w","type":"openWebsite","searchable":true}]}});
    let http = reqwest::Client::new();
    for expected in [0, 1] {
        if expected == 1 {
            wam["areas"][0]["properties"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":"area","type":"areaDescriptionProperties","searchable":true}));
            wam["entities"]["chair"]["properties"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":"entity","type":"entityDescriptionProperties","searchable":true}));
        }
        let response = http
            .put(format!("{}/maps/team.wam", fixture.maps))
            .header("host", "tenant.test:8443")
            .bearer_auth("local")
            .header("content-type", "application/octet-stream")
            .body(wam.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let list = fixture.list().await;
        let metadata = &list["maps"]["maps/team.wam"]["metadata"];
        assert_eq!(metadata["areasSearchable"], expected);
        assert_eq!(metadata["entitiesSearchable"], expected);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn public_map_list_and_room_picker_skip_links_and_private_maps() {
    use super::harness::{answer_to, bot};
    use std::os::unix::fs::symlink;
    use wa_proto::messages::{RoomsFromSameWorldQuery, answer_message::Answer, query_message::Query};

    let fixture = Fixture::start().await;
    let root = &fixture.dir;
    std::fs::create_dir_all(root.join("office")).unwrap();
    std::fs::write(root.join("office/main.wam"), WAM).unwrap();
    std::fs::write(root.join("office/old.tmj"), TILED_MAP).unwrap();
    std::fs::write(root.join("office.wam"), WAM).unwrap();
    symlink("office/main.wam", root.join("alias.wam")).unwrap();
    symlink("office", root.join("duplicate")).unwrap();
    std::fs::create_dir(root.join("Private")).unwrap();
    std::fs::write(root.join("Private/draft.wam"), WAM).unwrap();
    std::fs::write(root.join("office/main..backup.wam"), WAM).unwrap();
    std::fs::create_dir(root.join("draft..maps")).unwrap();
    std::fs::write(root.join("draft..maps/main.wam"), WAM).unwrap();
    std::fs::write(root.join(r"literal\slash.wam"), WAM).unwrap();

    let listing = fixture.list().await;
    let keys: Vec<_> = listing["maps"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["office/main.wam", "office.wam"]);
    let (mut client, mut inbox) = bot(&fixture.play, "https://play.test/~/office/main.wam", "Alice", 100, 100).await;
    let id = client.query(Query::RoomsFromSameWorldQuery(RoomsFromSameWorldQuery {})).await.unwrap();
    let Answer::RoomsFromSameWorldAnswer(answer) = inbox.expect(WAIT, answer_to(id)).await.unwrap() else {
        panic!("expected local room list")
    };
    let urls: Vec<_> = answer.room_descriptions.iter().map(|entry| entry.room_url.as_str()).collect();
    assert_eq!(urls, ["/~/office/main.wam", "/~/office.wam"]);
}

#[tokio::test]
async fn same_origin_storage_uses_only_the_configured_play_tenant() {
    use super::harness::{answer_to, bot, start_state};
    use wa_proto::messages::{RoomsFromSameWorldQuery, answer_message::Answer, query_message::Query};
    use wa_server::room_map::{details, map_ref};

    let root = std::env::temp_dir().join(format!("wa-play-tenant-{}", uuid::Uuid::new_v4()));
    for (tenant, file) in [("play.test", "office.wam"), ("other.test", "other.wam")] {
        std::fs::create_dir_all(root.join(tenant)).unwrap();
        std::fs::write(root.join(tenant).join(file), WAM).unwrap();
        std::fs::write(root.join(tenant).join("old.tmj"), TILED_MAP).unwrap();
    }
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", root.to_str().unwrap()),
        ("PLAY_URL", "https://Play.test:8443/app/"),
        ("USE_DOMAIN_NAME_IN_PATH", "true"),
    ])
    .await;
    let room = "https://play.test:8443/app/~/office.wam";
    let wam = "https://play.test:8443/office.wam";
    let response = reqwest::Client::new()
        .get(format!("{server}/map"))
        .query(&[("playUri", room)])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(response["wamUrl"], wam);
    assert_eq!(map_ref(&state, room, &details(&state, room).await).unwrap().path, "play.test/office.wam");

    let (mut client, mut inbox) = bot(&server, room, "Alice", 100, 100).await;
    let id = client.query(Query::RoomsFromSameWorldQuery(RoomsFromSameWorldQuery {})).await.unwrap();
    let Answer::RoomsFromSameWorldAnswer(answer) = inbox.expect(WAIT, answer_to(id)).await.unwrap() else {
        panic!("expected local room list")
    };
    let [entry] = answer.room_descriptions.as_slice() else { panic!("expected only the play tenant") };
    assert_eq!(entry.wam_url.as_deref(), Some(wam));
    for origin in ["https://other.test:8443", "https://play.test", "http://play.test:8443"] {
        let other = format!("{origin}/~/other.wam");
        assert!(map_ref(&state, &other, &details(&state, &other).await).is_none());
    }
    client.close().await;
    std::fs::remove_dir_all(root).unwrap();
}
