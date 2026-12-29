//! The WAM document: migrations on load, the area and settings commands, the catch-up history.

use serde_json::{Map, Value, json};
use wa_core::wam::{Edit, Editor, History, Wam};

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn wam(v: Value) -> Wam {
    Wam::parse(v.to_string().as_bytes()).unwrap()
}

const ADMIN: Editor<'static> = Editor { uuid: "admin", tags: &[], can_edit: true };
const GUEST: Editor<'static> = Editor { uuid: "guest", tags: &[], can_edit: false };

fn doc(w: &Wam) -> Value {
    serde_json::from_slice(&w.to_json()).unwrap()
}

#[test]
fn an_old_file_is_migrated_like_map_storage_does() {
    let w = wam(json!({
        "version": "1.0.0", "mapUrl": "./a.tmj", "entityCollections": [], "entities": {},
        "areas": [
            {"id": "a", "properties": [{"id": "p", "type": "livekitRoomProperty"}]},
            {"id": "b", "properties": [{"id": "j", "type": "jitsiRoomProperty", "jitsiRoomConfig": {"jitsiRoomAdminTag": "mod"}}]},
            {"id": "c", "properties": [{"id": "x", "type": "highlight"}]},
        ],
    }));
    let d = doc(&w);
    assert_eq!(d["version"], "2.1.0");
    assert_eq!(d["areas"][0]["properties"][1], json!({"id": "p-lock", "type": "lockableAreaPropertyData"}));
    assert_eq!(d["areas"][1]["properties"][0]["jitsiRoomAdminTag"], "mod");
    assert!(d["areas"][1]["properties"][0]["jitsiRoomConfig"].get("jitsiRoomAdminTag").is_none());
    assert_eq!(d["areas"][2]["properties"].as_array().unwrap().len(), 1);
    assert!(Wam::parse(b"[1]").is_none());
}

#[test]
fn partially_migrated_areas_keep_their_lock_and_moderator_tag() {
    for version in ["1.0.0", "2.0.0"] {
        let properties = json!([
            {"id":"j","type":"jitsiRoomProperty","roomName":"meeting","jitsiRoomConfig":{},"jitsiRoomAdminTag":"hosts"},
            {"id":"custom-lock","type":"lockableAreaPropertyData","allowedTags":["staff"]}
        ]);
        let migrated = wam(json!({
            "version":version, "mapUrl":"./room.tmj", "entities":{}, "entityCollections":[],
            "areas":[{"id":"a","name":"A","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":properties}]
        }));
        migrated.check().unwrap();
        assert_eq!(migrated.areas()[0]["properties"], properties);
        assert_eq!(Wam::parse(&migrated.to_json()).unwrap().to_json(), migrated.to_json());
    }
}

#[test]
fn areas_are_created_once_and_modified_in_place() {
    let mut w = wam(
        json!({"version": "2.1.0", "mapUrl": "./a.tmj", "areas": [], "entityCollections": [], "entities": {}, "custom": 1}),
    );
    let area = obj(json!({"id": "a", "x": 32, "y": 64, "width": 10, "height": 20, "name": "", "properties": []}));
    w.apply("c1", Edit::CreateArea(area.clone()), ADMIN).unwrap();
    assert!(w.apply("c2", Edit::CreateArea(area.clone()), ADMIN).is_err());
    assert_eq!(w.last_command_id(), Some("c1"));
    assert_eq!(w.areas()[0]["visible"], true);

    let props = vec![
        json!({"id": "p", "type": "livekitRoomProperty", "roomName": "r", "serverData": {}}),
        json!({"id": "q", "type": "highlight"}),
    ];
    let modify = |name: Option<&str>, properties: Option<Vec<Value>>| Edit::ModifyArea {
        id: "a".into(),
        fields: name.map(|n| obj(json!({"name": n}))).unwrap_or_default(),
        properties,
    };
    w.apply("c3", modify(Some("Room"), Some(props)), ADMIN).unwrap();
    assert_eq!(w.areas()[0]["name"], "Room");
    assert_eq!(w.areas()[0]["x"], 32);
    assert_eq!(w.areas()[0]["properties"][1]["type"], "highlight");

    // Without modifyProperties the list stays; server data the client did not send stays too.
    w.apply("c4", modify(Some("Hall"), None), ADMIN).unwrap();
    assert_eq!(w.areas()[0]["properties"].as_array().unwrap().len(), 2);
    let mut stored = doc(&w);
    stored["areas"][0]["properties"][0]["serverData"] = json!({"room": "r1"});
    let mut w = wam(stored);
    w.apply("c5", modify(None, Some(vec![json!({"id": "p", "type": "livekitRoomProperty", "roomName": "r"})])), ADMIN)
        .unwrap();
    assert_eq!(w.areas()[0]["properties"][0]["serverData"], json!({"room": "r1"}));

    // An unknown area is not an error; fields this server does not know survive.
    w.apply("c6", Edit::ModifyArea { id: "zz".into(), fields: Map::new(), properties: None }, ADMIN).unwrap();
    assert_eq!(doc(&w)["custom"], 1);
}

#[test]
fn editing_needs_the_right_and_a_refusal_changes_nothing() {
    let mut w =
        wam(json!({"version": "2.1.0", "mapUrl": "./a.tmj", "areas": [], "entityCollections": [], "entities": {}}));
    let before = w.to_json();
    let area = obj(json!({"id": "a", "x": 0, "y": 0, "width": 1, "height": 1, "name": "", "properties": []}));
    assert!(w.apply("c1", Edit::CreateArea(area), GUEST).is_err());
    assert_eq!(w.to_json(), before);
}

#[test]
fn megaphone_settings_are_set_and_cleared() {
    let mut w =
        wam(json!({"version": "2.1.0", "mapUrl": "./a.tmj", "areas": [], "entityCollections": [], "entities": {}}));
    let on =
        Edit::Settings { key: "megaphone", value: Some(json!({"enabled": true, "title": "Live", "scope": "WORLD"})) };
    w.apply("c1", on, ADMIN).unwrap();
    assert_eq!(w.settings().unwrap()["megaphone"]["title"], "Live");
    let before = doc(&w);
    for key in ["megaphone", "recording"] {
        assert!(w.apply("bad", Edit::Settings { key, value: Some(json!(null)) }, ADMIN).is_err());
        assert_eq!(doc(&w), before);
    }
    assert!(w.apply("c2", Edit::Settings { key: "megaphone", value: Some(json!("x")) }, ADMIN).is_err());
    w.apply("c3", Edit::Settings { key: "megaphone", value: None }, ADMIN).unwrap();
    assert!(w.settings().unwrap().get("megaphone").is_none());
}

#[test]
fn a_fresh_file_takes_its_metadata_from_the_map() {
    let tmj = json!({"properties": [
        {"name": "mapName", "type": "string", "value": "Office"},
        {"name": "mapImage", "type": "int", "value": 3},
        {"name": "mapImage", "type": "string", "value": "duplicate.png"},
        {"name": "mapDescription", "type": "string"},
    ]});
    let d = doc(&Wam::fresh("./office.tmj", tmj.to_string().as_bytes()));
    assert_eq!(d["mapUrl"], "./office.tmj");
    assert_eq!(d["version"], "2.1.0");
    assert_eq!(d["metadata"], json!({"name": "Office"}));
    assert_eq!(d["areas"], json!([]));
}

#[test]
fn fresh_redo_id_preserves_intervening_edits_on_reconnect() {
    let mut h = History::default();
    h.push(0, "create".into(), "create lobby");
    h.push(1, "undo".into(), "delete lobby");
    h.push(2, "desk".into(), "create desk");
    h.push(3, "redo".into(), "create lobby");

    assert_eq!(h.after(3, Some("create")), [&"delete lobby", &"create desk", &"create lobby"]);
    assert!(h.after(3, Some("redo")).is_empty());
}

#[test]
fn redo_reuses_the_cursor_without_hiding_intervening_edits() {
    let mut h = History::default();
    h.push(0, "a".into(), "create");
    h.push(1, "undo".into(), "delete");
    h.push(2, "b".into(), "another author");
    h.push(3, "a".into(), "redo");
    assert!(h.after(3, Some("a")).is_empty());

    h.push(4, "asset".into(), "upload");
    assert_eq!(h.after(4, Some("a")), [&"delete", &"another author", &"redo", &"upload"]);
    assert!(h.after(4, Some("asset")).is_empty());
    // Once the original cursor expires, the redo is the earliest remaining match.
    assert_eq!(h.after(30_000, Some("a")), [&"upload"]);
}

#[test]
fn a_late_client_gets_the_commands_its_file_misses() {
    let mut h = History::default();
    for (i, id) in ["a", "b", "c"].into_iter().enumerate() {
        h.push(1_000 * i as u64, id.to_owned(), id);
    }
    assert_eq!(h.after(2000, Some("c")), Vec::<&&str>::new());
    assert_eq!(h.after(2000, Some("a")), vec![&"b", &"c"]);
    assert_eq!(h.after(2000, Some("gone")), vec![&"a", &"b", &"c"]);
    assert_eq!(h.after(2000, None).len(), 3);
    // The idle room receives no command between reads.
    assert_eq!(h.after(30_000, None), vec![&"b", &"c"]);
    assert!(h.after(32_001, Some("gone")).is_empty());
    h.push(40_000, "d".into(), "d");
    assert_eq!(h.after(40_000, None), vec![&"d"]);
}

// The space of a meeting room is slugifyJitsiRoomName(roomName, roomUrl) (the property id for an unnamed room), and
// its livekitRoomAdminTag moderates it.
#[test]
fn the_meeting_room_admin_tag_is_found_by_space_name() {
    use wa_core::wam::{Wam, short_hash, slugify, slugify_jitsi_room_name};
    // The values of shared-utils, as the Go candidate checks them.
    assert_eq!(slugify("  Réunion d'équipe !  "), "reunion-dequipe-");
    assert_eq!(short_hash(""), "");
    let url = "http://play.test/~/maps/office.wam";
    let wam = Wam::parse(
        br#"{"version":"2.1.0","mapUrl":"./office.tmj","entityCollections":[],
        "areas":[{"id":"a1","name":"","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":[
            {"id":"p1","type":"livekitRoomProperty","roomName":"Board","livekitRoomAdminTag":"chair"},
            {"id":"p2","type":"livekitRoomProperty","roomName":" \uFEFF ","livekitRoomAdminTag":"host"}]}],
        "entities":{"e1":{"x":0,"y":0,"prefabRef":{"id":"t","collectionName":"c"},"properties":[
            {"id":"p3","type":"livekitRoomProperty","roomName":"Desk","livekitRoomAdminTag":"owner"}]}}}"#,
    )
    .unwrap();
    let tag = |room: &str| wam.livekit_room_admin_tag(url, &slugify_jitsi_room_name(room, url));
    assert_eq!(tag("Board").as_deref(), Some("chair"));
    assert_eq!(tag("p2").as_deref(), Some("host"));
    assert_eq!(tag("Desk").as_deref(), Some("owner"));
    assert_eq!(tag("Elsewhere"), None);
}

#[test]
fn the_meeting_room_slugs_are_the_ts_ones() {
    use wa_core::wam::slugify_jitsi_room_name;
    for (url, want) in [
        ("http://play.test/~/maps/office.wam", "c85ern-reunion-equipe-"),
        ("https://play.workadventu.re/@/tcm/workadventure/wa-village", "433ydk-reunion-equipe-"),
    ] {
        assert_eq!(slugify_jitsi_room_name("Réunion Équipe 😀", url), want);
    }
}

#[test]
fn tiled_meeting_tags_use_nested_areas_and_tiles_in_registration_order() {
    use wa_core::wam::{meeting_tag, slugify_jitsi_room_name};
    let map = json!({
        "layers":[{"type":"group","layers":[
            {"type":"tilelayer","properties":[{"name":"jitsiRoom","value":"Café"},{"name":"jitsiRoomAdminTag","value":"hosts"}]},
            {"type":"objectgroup","objects":[
                {"class":"area","properties":[{"name":"bbbMeeting","value":"Team A"},{"name":"bbbMeetingAdminTag","value":"staff"}]},
                {"type":"other","properties":[{"name":"bbbMeeting","value":"Team A"},{"name":"bbbMeetingAdminTag","value":"ignored"}]}
            ]}
        ]}],
        "tilesets":[{"tiles":[{"properties":[
            {"name":"jitsiRoom","value":"Café"},{"name":"jitsiRoomAdminTag","value":"tile"},{"name":"jitsiNoPrefix","value":false}
        ]}]}]
    });
    let tag = |name: &str, jitsi| meeting_tag(&map, None, "room", name, jitsi);
    assert_eq!(tag(&slugify_jitsi_room_name("Café", "room"), true).as_deref(), Some("hosts"));
    assert_eq!(tag("cafe", true).as_deref(), Some("tile"));
    assert_eq!(tag("Team A", false).as_deref(), Some("staff"));
    assert_eq!(tag("team-a", false), None);
}

#[test]
fn only_jitsi_uses_wam_overrides_and_entities_win_over_areas() {
    use wa_core::wam::{meeting_tag, slugify_jitsi_room_name};
    let map = json!({"layers":[{"type":"tilelayer","properties":[
        {"name":"jitsiRoom","value":"Board"},{"name":"jitsiRoomAdminTag","value":"map"}
    ]}]});
    let w = wam(json!({"version":"2.1.0","mapUrl":"./office.tmj","entityCollections":[],
        "areas":[{"id":"a","properties":[{"type":"jitsiRoomProperty","roomName":"Board","jitsiRoomAdminTag":"area"}]},
            {"id":"b","properties":[{"type":"jitsiRoomProperty","roomName":"Public","noPrefix":true,"jitsiRoomAdminTag":"hosts"}]}],
        "entities":{"e":{"properties":[{"type":"jitsiRoomProperty","roomName":"Board","noPrefix":false,"jitsiRoomAdminTag":"entity"}]}}
    }));
    let tag = |name: &str, jitsi| meeting_tag(&map, Some(&w), "room", name, jitsi);
    assert_eq!(tag(&slugify_jitsi_room_name("Board", "room"), true).as_deref(), Some("entity"));
    assert_eq!(tag("public", true).as_deref(), Some("hosts"));
    assert_eq!(tag("board", true), None);
    assert_eq!(tag("public", false), None);
}

#[test]
fn wam_collections_settings_and_metadata_match_the_editor_contract() {
    let mut valid = doc(&Wam::fresh("./a.tmj", b"{}"));
    valid["entityCollections"] = json!([{"url":"items.json","type":"file"},{"url":"shop","type":"marketplace"}]);
    valid["metadata"] = json!({"name":null,"entitiesSearchable":3,"custom":true});
    valid["settings"] = json!({"megaphone":{"enabled":true,"recording":{"enabled":false,"rights":["admin"]}},
        "recording":{"enableSounds":false}});
    wam(valid.clone()).check().unwrap();
    for (path, value) in [
        ("/entityCollections/0/type", json!("local")),
        ("/metadata/entitiesSearchable", json!("many")),
        ("/settings/megaphone/recording/rights", json!([1])),
        ("/settings/recording/enableSounds", Value::Null),
        ("/settings", Value::Null),
    ] {
        let mut invalid = valid.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        assert!(wam(invalid).check().is_err(), "{path}");
    }
    let mut w = wam(valid.clone());
    let bad = Edit::Settings { key: "recording", value: Some(json!({"rights":true})) };
    assert!(w.apply("rejected", bad, ADMIN).is_err());
    assert_eq!(doc(&w), valid);
    valid.as_object_mut().unwrap().remove("entityCollections");
    assert!(wam(valid).check().is_err());
}

#[test]
fn tiled_entities_require_full_prefabs_and_valid_references() {
    use wa_core::wam_properties::check_tiled_entity;
    let valid = json!({"id":"chair","x":0,"y":1,"prefabRef":{"id":"1","collectionName":"office"},
        "prefab":{"id":"1","imagePath":"chair.png","name":"Chair","color":"red","tags":[],
            "direction":"Up","collisionGrid":[[1,0]]}});
    check_tiled_entity(&valid).unwrap();
    for path in ["/prefabRef/id", "/prefab/direction", "/prefab/collisionGrid/0/1", "/prefab/tags"] {
        let mut invalid = valid.clone();
        *invalid.pointer_mut(path).unwrap() = Value::Null;
        assert!(check_tiled_entity(&invalid).is_err(), "{path}");
    }
    let mut invalid = valid;
    invalid["prefab"]["tags"] = json!(["chair", null]);
    invalid["prefab"]["direction"] = json!("Sideways");
    invalid["prefab"]["collisionGrid"] = json!([[true]]);
    assert_eq!(
        wa_core::wam_properties::check_tiled_entity_at(&invalid, 2).unwrap_err(),
        concat!(
            r#"For field "2.prefab.tags.1": Expected string, received null,"#,
            r#"For field "2.prefab.direction": Invalid enum value. Expected 'Left' | 'Up' | 'Down' | 'Right', received 'Sideways',"#,
            r#"For field "2.prefab.collisionGrid.0.0": Expected number, received boolean"#,
        )
    );
}

#[test]
fn migration_preserves_unknown_versions_and_refuses_malformed_documents() {
    let mut input = doc(&Wam::fresh("./a.tmj", b"{}"));
    input["version"] = json!("3.0.0");
    assert_eq!(doc(&wam(input.clone()))["version"], "3.0.0");
    input["version"] = json!(12);
    assert!(wam(input.clone()).check().is_err());
    input["version"] = Value::Null;
    input["areas"] = json!("invalid");
    assert!(wam(input).check().is_err());
    assert!(wam(json!({})).check().is_err());
    let migrated = doc(&wam(json!({"version":"2.0.0","areas":[{"properties":[
        {"type":"speakerMegaphone","id":"speaker"},{"type":"jitsiRoomProperty","id":"jitsi"},
        {"type":"livekitRoomProperty","id":"live"}
    ]}]})));
    assert_eq!(migrated["areas"][0]["properties"][3]["id"], "live-lock");
}

#[test]
fn entity_moderators_follow_javascript_order_after_edit_and_reload() {
    use wa_core::wam::{meeting_tag, slugify_jitsi_room_name};
    let meeting = slugify_jitsi_room_name("Board", "room");
    for (keys, first, last) in [(["z", "a"], "z", "a"), (["10", "2"], "2", "10"), (["01", "3"], "3", "01")] {
        let mut file = doc(&Wam::fresh("./a.tmj", b"{}"));
        for id in ["drop", keys[0], keys[1]] {
            file["entities"][id] = json!({"x":0,"y":0,"prefabRef":{"id":"t","collectionName":"c"},"properties":[
                {"id":"l","type":"livekitRoomProperty","roomName":"Board","livekitRoomAdminTag":id},
                {"id":"j","type":"jitsiRoomProperty","roomName":"Board","jitsiRoomAdminTag":id,"jitsiRoomConfig":{}}
            ]});
        }
        let mut w = wam(file);
        w.apply("delete", Edit::DeleteEntity("drop".into()), ADMIN).unwrap();
        let saved = Wam::parse(&w.to_json()).unwrap();
        assert_eq!(saved.livekit_room_admin_tag("room", &meeting).as_deref(), Some(first));
        assert_eq!(meeting_tag(&json!({}), Some(&saved), "room", &meeting, true).as_deref(), Some(last));
    }
}

#[test]
fn deleting_an_entity_from_a_file_without_an_entity_list_changes_nothing() {
    for entities in [None, Some(Value::Null), Some(json!([])), Some(json!("chairs"))] {
        let mut file = doc(&Wam::fresh("./a.tmj", b"{}"));
        let fields = file.as_object_mut().unwrap();
        fields.shift_remove("entities");
        fields.extend(entities.map(|value| ("entities".to_owned(), value)));
        let mut w = wam(file.clone());
        let refusal = w.apply("delete", Edit::DeleteEntity("chair".into()), ADMIN).unwrap_err();
        assert!(refusal.contains("entities"), "{refusal}");
        assert_eq!(doc(&w), file);
    }
}

#[test]
fn area_updates_keep_server_data_for_empty_editor_values_but_accept_replacements() {
    let mut w = wam(json!({
        "version":"2.1.0", "mapUrl":"./a.tmj", "entityCollections":[], "entities":{},
        "areas":[{"id":"a","name":"Room","x":0,"y":0,"width":32,"height":32,"visible":true,
            "properties":[{"id":"p","type":"livekitRoomProperty","roomName":"r","serverData":{"room":"saved"}}]}]
    }));
    let saved = json!({"room":"saved"});
    for (index, (value, expected)) in [
        (Value::Null, saved.clone()),
        (json!(false), saved.clone()),
        (json!(0), saved.clone()),
        (json!(""), saved.clone()),
        (json!({}), saved),
        (json!([]), json!([])),
        (json!({"room":"new"}), json!({"room":"new"})),
    ]
    .into_iter()
    .enumerate()
    {
        let property = json!({"id":"p","type":"livekitRoomProperty","roomName":"r","serverData":value});
        let edit = Edit::ModifyArea { id: "a".into(), fields: Map::new(), properties: Some(vec![property]) };
        w.apply(&index.to_string(), edit, ADMIN).unwrap();
        assert_eq!(w.areas()[0]["properties"][0]["serverData"], expected, "input {value}");
    }
}

#[test]
fn a_reused_property_id_does_not_transfer_data_to_a_different_resource() {
    let original =
        json!({"id":"p","type":"silent","resourceUrl":"https://example.test/a","serverData":{"room":"saved"}});
    let mut updates = vec![
        json!({"id":"p","type":"silent","resourceUrl":"https://example.test/b"}),
        json!({"id":"p","type":"start","resourceUrl":"https://example.test/a"}),
    ];
    wa_core::wam::normalize_area_update(&[original], &mut updates);
    assert_eq!(updates.len(), 2);
    assert!(updates.iter().all(|property| property.get("serverData").is_none()));
}

#[test]
fn a_matrix_update_cannot_hide_invalid_server_data_behind_a_saved_room() {
    let mut property = json!({"id":"chat","type":"matrixRoomPropertyData","displayName":"Chat",
        "shouldOpenAutomatically":true,"serverData":{"matrixRoomId":"!saved:d"}});
    let mut w = wam(json!({
        "version":"2.1.0", "mapUrl":"./a.tmj", "entityCollections":[], "entities":{},
        "areas":[{"id":"a","name":"Room","x":0,"y":0,"width":32,"height":32,"visible":true,"properties":[property]}]
    }));
    let before = w.to_json();
    property["serverData"] = Value::Null;
    let edit = Edit::ModifyArea { id: "a".into(), fields: Map::new(), properties: Some(vec![property]) };
    assert!(w.apply("invalid", edit, ADMIN).unwrap_err().contains("serverData"));
    assert_eq!(w.to_json(), before);
}

#[test]
fn jitsi_moderation_uses_browser_whitespace_rules() {
    use wa_core::wam::slugify;
    let name = "Board \u{feff}";
    assert_eq!(slugify(name), "board");
    assert_eq!(slugify("Board \u{85}"), "board-");
    let file = wam(json!({"version":"2.1.0","mapUrl":"./room.tmj","entityCollections":[],
        "areas":[{"id":"a","properties":[{"type":"jitsiRoomProperty","roomName":name,"noPrefix":true,"jitsiRoomAdminTag":"chair"}]}]
    }));
    assert_eq!(file.jitsi_room_admin_tag("room", "board").as_deref(), Some("chair"));
}

#[test]
fn search_notifications_follow_description_counts_only() {
    let mut map = wam(json!({"version":"2.1.0","mapUrl":"./a.tmj","areas":[],"entities":{},"entityCollections":[]}));
    let silent = json!({"id":"s","type":"silent","searchable":true});
    let area = obj(json!({"id":"a","name":"A","x":0,"y":0,"width":32,"height":32,"properties":[silent]}));
    assert!(!map.apply("create", Edit::CreateArea(area), ADMIN).unwrap().search_counts_changed);
    assert_eq!(map.search_counts(), (0, 0));
    let update = |properties| Edit::ModifyArea { id: "a".into(), fields: Map::new(), properties: Some(properties) };
    let description = json!({"id":"d","type":"areaDescriptionProperties","searchable":true});
    assert!(map.apply("show", update(vec![silent.clone(), description]), ADMIN).unwrap().search_counts_changed);
    assert_eq!(map.search_counts(), (1, 0));
    assert!(map.apply("hide", update(vec![silent]), ADMIN).unwrap().search_counts_changed);
    assert_eq!(map.search_counts(), (0, 0));
}

#[test]
fn metadata_changes_preserve_opaque_vendor_values_and_reject_incompatible_tags() {
    let rename = |tags| Edit::Metadata { fields: obj(json!({"name":"Library","description":null})), tags };
    for vendor in [json!([{"id":"acl-1"}]), json!("legacy"), json!(false), json!(0), json!("")] {
        let mut map = wam(json!({
            "version":"2.1.0","mapUrl":"./a.tmj","entityCollections":[],"areas":[],"entities":{},
            "metadata":{"description":"Old","areasSearchable":3},"vendor":vendor
        }));
        map.apply("rename", rename(vec![]), ADMIN).unwrap();
        let saved = doc(&map);
        assert_eq!(saved["metadata"], json!({"name":"Library","areasSearchable":3}));
        assert_eq!(saved["vendor"], vendor);
        assert!(map.apply("tag", rename(vec!["team".into()]), ADMIN).is_err());
        assert_eq!(doc(&map), saved);
    }
    for vendor in [json!(null), json!({"custom":true,"tags":["old"]})] {
        let mut map = wam(json!({
            "version":"2.1.0","mapUrl":"./a.tmj","entityCollections":[],"areas":[],"entities":{},"vendor":vendor
        }));
        map.apply("tag", rename(vec!["team".into()]), ADMIN).unwrap();
        assert_eq!(doc(&map)["vendor"]["tags"], json!(["team"]));
        map.apply("clear", rename(vec![]), ADMIN).unwrap();
        assert_eq!(doc(&map)["vendor"]["tags"], json!([]));
        assert_eq!(doc(&map)["vendor"]["custom"], vendor["custom"]);
    }
}
