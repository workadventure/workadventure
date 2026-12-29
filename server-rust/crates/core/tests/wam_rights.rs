//! Map editor scenarios with map-storage's rights: restricted areas, personal areas, entities, deletions.
//! Each one is a sequence of commands, then what the file holds.

use serde_json::{Map, Value, json};
use wa_core::wam::{Edit, Editor, FileKind, Wam, uploaded_file_path};

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn doc(w: &Wam) -> Value {
    serde_json::from_slice(&w.to_json()).unwrap()
}

const ADMIN: Editor<'static> = Editor { uuid: "admin", tags: &[], can_edit: true };

/// A restricted area (writeTags: "builder") at (0,0)-(200,200), a free personal desk at (500,0)-(600,100), and
/// a desk owned by "bob" at (700,0)-(800,100).
fn office() -> Wam {
    let v = json!({"version": "2.1.0", "mapUrl": "./a.tmj", "entityCollections": [], "entities": {}, "areas": [
        {"id": "workshop", "x": 0, "y": 0, "width": 200, "height": 200, "name": "", "visible": true,
         "properties": [{"id": "r", "type": "restrictedRightsPropertyData", "writeTags": ["builder"], "readTags": []}]},
        {"id": "desk", "x": 500, "y": 0, "width": 100, "height": 100, "name": "", "visible": true,
         "properties": [{"id": "pa", "type": "personalAreaPropertyData", "accessClaimMode": "dynamic", "allowedTags": [], "ownerId": null}]},
        {"id": "bob-desk", "x": 700, "y": 0, "width": 100, "height": 100, "name": "", "visible": true,
         "properties": [{"id": "pb", "type": "personalAreaPropertyData", "accessClaimMode": "dynamic", "allowedTags": [], "ownerId": "bob"}]}
    ]});
    Wam::parse(v.to_string().as_bytes()).unwrap()
}

fn place(id: &str, x: f64, y: f64) -> Edit {
    Edit::CreateEntity {
        id: id.into(),
        entity: obj(json!({"prefabRef": {"id": "chair", "collectionName": "basic"}, "x": x, "y": y, "properties": []})),
    }
}

fn claim(area: &str, prop: &str, owner: Option<&str>, x: f64) -> Edit {
    Edit::ModifyArea {
        id: area.into(),
        fields: obj(json!({"x": x})),
        properties: Some(vec![
            json!({"id": prop, "type": "personalAreaPropertyData", "accessClaimMode": "dynamic", "allowedTags": [], "ownerId": owner}),
        ]),
    }
}

#[test]
fn authorize_keeps_the_apply_refusal_without_mutating_the_wam() {
    let w = office();
    let visitor = Editor { uuid: "vera", tags: &[], can_edit: false };
    let edit = Edit::DeleteArea("workshop".into());
    let before = doc(&w);
    let refusal = Err("User vera is not allowed to edit the map".to_owned());

    assert_eq!(w.authorize(&edit, visitor), refusal);
    assert_eq!(w.clone().apply("c1", edit, visitor).map(|_| ()), refusal);
    assert_eq!(doc(&w), before);
}

#[test]
fn a_non_editor_cannot_modify_a_missing_area() {
    let mut w = office();
    let before = doc(&w);
    let visitor = Editor { uuid: "vera", tags: &[], can_edit: false };
    let edit = || Edit::ModifyArea { id: "missing".into(), fields: Map::new(), properties: None };

    assert!(w.authorize(&edit(), visitor).is_err());
    assert!(w.apply("c1", edit(), visitor).is_err());
    assert_eq!(doc(&w), before);
    assert!(w.apply("c2", edit(), ADMIN).is_ok());
}

#[test]
fn a_member_with_the_write_tag_builds_inside_the_restricted_area_only() {
    let mut w = office();
    let builder_tags = ["builder".to_owned()];
    let builder = Editor { uuid: "carl", tags: &builder_tags, can_edit: false };
    let visitor = Editor { uuid: "vera", tags: &[], can_edit: false };

    w.apply("c1", place("in", 50.0, 50.0), builder).unwrap();
    // Rights are at the top-left corner (the size the client sends cannot be trusted): one sticking out on the
    // right is in; one up and left of the area is out, and nothing changes.
    w.apply("c2", place("edge", 180.0, 50.0), builder).unwrap();
    assert!(w.apply("c3", place("out", -10.0, 50.0), builder).is_err());
    // Without the tag, not even inside.
    assert!(w.apply("c4", place("v", 60.0, 60.0), visitor).is_err());
    // An editor places anything anywhere.
    w.apply("c5", place("anywhere", 300.0, 300.0), ADMIN).unwrap();
    let entities = doc(&w)["entities"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(entities, ["in", "edge", "anywhere"]);
    assert_eq!(w.last_command_id(), Some("c5"));

    // Moving it out of the area is refused; within, it moves.
    let moved = |x: f64| Edit::ModifyEntity { id: "in".into(), fields: obj(json!({"x": x})), properties: None };
    assert!(w.apply("c6", moved(400.0), builder).is_err());
    w.apply("c7", moved(80.0), builder).unwrap();
    assert_eq!(doc(&w)["entities"]["in"]["x"], 80.0);
    // Deleting: the visitor may not (intentional gap: map-storage lets anyone delete any entity), the builder may.
    assert!(w.apply("c8", Edit::DeleteEntity("in".into()), visitor).is_err());
    w.apply("c9", Edit::DeleteEntity("in".into()), builder).unwrap();
    assert!(doc(&w)["entities"].get("in").is_none());
}

#[test]
fn a_free_personal_desk_is_claimed_given_back_and_built_on_by_its_owner_only() {
    let mut w = office();
    let alice = Editor { uuid: "alice", tags: &[], can_edit: false };
    let eve = Editor { uuid: "eve", tags: &[], can_edit: false };
    let owner = |w: &Wam, i: usize| doc(w)["areas"][i]["properties"][0]["ownerId"].clone();

    // A claim that also moves the desk is not a claim.
    assert!(w.apply("c1", claim("desk", "pa", Some("alice"), 510.0), alice).is_err());
    w.apply("c2", claim("desk", "pa", Some("alice"), 500.0), alice).unwrap();
    assert_eq!(owner(&w, 1), "alice");
    // Taken: Eve can neither take it nor free it; nobody takes Bob's.
    assert!(w.apply("c3", claim("desk", "pa", Some("eve"), 500.0), eve).is_err());
    assert!(w.apply("c4", claim("desk", "pa", None, 500.0), eve).is_err());
    assert!(w.apply("c5", claim("bob-desk", "pb", Some("eve"), 700.0), eve).is_err());

    // The owner builds on her desk, not on Bob's.
    w.apply("c6", place("lamp", 550.0, 50.0), alice).unwrap();
    assert!(w.apply("c7", place("lamp2", 750.0, 50.0), alice).is_err());
    assert!(w.apply("c8", place("lamp3", 550.0, 60.0), eve).is_err());

    // She gives it back; then Eve may take it.
    w.apply("c9", claim("desk", "pa", None, 500.0), alice).unwrap();
    assert_eq!(owner(&w, 1), Value::Null);
    w.apply("c10", claim("desk", "pa", Some("eve"), 500.0), eve).unwrap();
    assert_eq!(owner(&w, 1), "eve");
}

#[test]
fn localized_desk_revoke_only_changes_the_owner() {
    let mut w = office();
    let before = doc(&w);
    let bob = Editor { uuid: "bob", tags: &[], can_edit: false };
    let alice = Editor { uuid: "alice", ..bob };
    let revoke = |tags: Value| Edit::ModifyArea {
        id: "bob-desk".into(),
        fields: Map::new(),
        properties: Some(vec![json!({
            "id":"pb", "type":"personalAreaPropertyData", "accessClaimMode":"dynamic",
            "name":"Mesa pessoal", "ownerId":null, "allowedTags":tags
        })]),
    };
    assert!(w.apply("other", revoke(json!([])), alice).is_err());
    assert!(w.apply("tags", revoke(json!(["team"])), bob).is_err());
    assert_eq!(doc(&w), before);

    w.apply("release", revoke(json!([])), bob).unwrap();
    let mut expected = before["areas"][2].clone();
    expected["properties"][0]["ownerId"] = Value::Null;
    assert_eq!(w.areas()[2], expected);
    assert!(!w.can_write_at(750.0, 50.0, bob));
}

#[test]
fn writes_use_the_first_of_each_rights_type_across_all_overlapping_areas() {
    let mut original = doc(&office());
    let workshop = &mut original["areas"][0];
    workshop["properties"] = json!([
        {"id":"r", "type":"restrictedRightsPropertyData", "writeTags":["builder"], "readTags":[]},
        {"id":"r2", "type":"restrictedRightsPropertyData", "writeTags":["designer"], "readTags":[]},
        {"id":"p", "type":"personalAreaPropertyData", "accessClaimMode":"dynamic", "ownerId":"carl"},
        {"id":"p2", "type":"personalAreaPropertyData", "accessClaimMode":"dynamic", "ownerId":"eve"}
    ]);
    let mut overlay = workshop.clone();
    overlay["id"] = json!("overlay");
    overlay["x"] = json!(100);
    overlay["properties"] = json!([workshop["properties"][1]]);
    let w = Wam::parse(&serde_json::to_vec(&original).unwrap()).unwrap();
    let carl = Editor { uuid: "carl", tags: &[], can_edit: false };
    let eve = Editor { uuid: "eve", ..carl };
    let builder = Editor { uuid: "ben", tags: &["builder".into()], ..carl };
    let designer = Editor { uuid: "dan", tags: &["designer".into()], ..carl };
    let chair = place("chair", 50.0, 50.0);
    assert!(w.has_editor_access(builder));
    assert!(!w.has_editor_access(carl));
    for editor in [builder, carl] {
        assert!(w.authorize(&chair, editor).is_ok());
    }
    for editor in [designer, eve] {
        assert!(!w.has_editor_access(editor));
        assert!(w.authorize(&chair, editor).is_err());
    }
    original["areas"].as_array_mut().unwrap().push(overlay);
    let w = Wam::parse(&serde_json::to_vec(&original).unwrap()).unwrap();
    assert!(w.has_editor_access(designer));
    assert!(w.authorize(&chair, designer).is_err());
    assert!(w.authorize(&place("overlap", 150.0, 50.0), designer).is_ok());
}

#[test]
fn uploads_require_write_tags_even_for_the_owner_of_a_restricted_desk() {
    let mut map = doc(&office());
    let owner = Editor { uuid: "carl", tags: &["member".into()], can_edit: false };
    let desk = json!({"id":"p","type":"personalAreaPropertyData","accessClaimMode":"dynamic","ownerId":"carl"});
    let rights = json!({"id":"r","type":"restrictedRightsPropertyData","readTags":["member"],"writeTags":[]});
    map["areas"][0]["properties"] = json!([desk, rights]);
    let parse = |map: &serde_json::Value| Wam::parse(&serde_json::to_vec(map).unwrap()).unwrap();
    assert!(!parse(&map).has_editor_access(owner));
    map["areas"][0]["properties"][1]["readTags"] = json!([]);
    assert!(parse(&map).has_editor_access(owner));
    map["areas"][0]["properties"][1]["writeTags"] = json!(["builder"]);
    assert!(!parse(&map).has_editor_access(owner));
    map["areas"][1]["properties"] = json!([desk]);
    assert!(parse(&map).has_editor_access(owner));
}

#[test]
fn a_claim_cannot_switch_the_effective_write_tags_by_reordering_properties() {
    let mut original = doc(&office());
    let properties = original["areas"][1]["properties"].as_array_mut().unwrap();
    properties.push(json!({"id":"first","type":"restrictedRightsPropertyData","writeTags":["builder"],"readTags":[]}));
    properties
        .push(json!({"id":"second","type":"restrictedRightsPropertyData","writeTags":["designer"],"readTags":[]}));
    let mut changed = properties.clone();
    changed[0]["ownerId"] = json!("alice");
    changed.swap(1, 2);
    let mut w = Wam::parse(&serde_json::to_vec(&original).unwrap()).unwrap();
    let alice = Editor { uuid: "alice", tags: &[], can_edit: false };
    let edit = Edit::ModifyArea { id: "desk".into(), fields: Map::new(), properties: Some(changed) };
    assert!(w.authorize(&edit, alice).is_err());
    assert!(w.apply("reorder", edit, alice).is_err());
    assert_eq!(doc(&w), original);
}

#[test]
fn claiming_a_desk_preserves_legacy_fields_omitted_by_the_editor() {
    let mut original = doc(&office());
    let props = original["areas"][1]["properties"].as_array_mut().unwrap();
    props.push(json!({"id":"lock","type":"lockableAreaPropertyData","allowedTags":["staff"],"locked":false}));
    let mut submitted = props.clone();
    submitted[1].as_object_mut().unwrap().remove("locked");
    submitted[0]["ownerId"] = json!("alice");
    let alice = Editor { uuid: "alice", tags: &[], can_edit: false };
    let edit = |properties| Edit::ModifyArea { id: "desk".into(), fields: Map::new(), properties: Some(properties) };
    let mut w = Wam::parse(&serde_json::to_vec(&original).unwrap()).unwrap();
    for field in ["allowedTags", "locked"] {
        let mut changed = submitted.clone();
        changed[1][field] = if field == "locked" { json!(true) } else { json!([]) };
        assert!(w.apply("denied", edit(changed), alice).is_err());
    }
    let mut missing = submitted.clone();
    missing[1].as_object_mut().unwrap().remove("allowedTags");
    assert!(w.apply("missing", edit(missing), alice).is_err());
    assert_eq!(doc(&w), original);
    w.preflight("take", edit(submitted.clone()), alice).unwrap();
    w.apply("take", edit(submitted.clone()), alice).unwrap();
    assert_eq!(w.areas()[1]["properties"][0]["ownerId"], "alice");
    assert_eq!(w.areas()[1]["properties"][1], original["areas"][1]["properties"][1]);
    submitted[0]["ownerId"] = Value::Null;
    w.apply("release", edit(submitted), alice).unwrap();
    assert_eq!(w.areas()[1], original["areas"][1]);
}

#[test]
fn a_personal_desk_claim_accepts_default_tags_but_rejects_changed_tags() {
    let mut original = doc(&office());
    original["areas"][1]["properties"][0].as_object_mut().unwrap().remove("allowedTags");
    let mut w = Wam::parse(&serde_json::to_vec(&original).unwrap()).unwrap();
    let alice = Editor { uuid: "alice", tags: &[], can_edit: false };
    let mut changed = claim("desk", "pa", Some("alice"), 500.0);
    if let Edit::ModifyArea { properties: Some(props), .. } = &mut changed {
        props[0]["allowedTags"] = json!(["team"]);
    }
    assert!(w.apply("denied", changed, alice).is_err());
    assert_eq!(doc(&w), original);
    w.apply("claim", claim("desk", "pa", Some("alice"), 500.0), alice).unwrap();
    assert_eq!(w.areas()[1]["properties"][0]["ownerId"], "alice");

    let mut revoke = claim("desk", "pa", None, 500.0);
    if let Edit::ModifyArea { properties: Some(props), .. } = &mut revoke {
        props[0].as_object_mut().unwrap().remove("allowedTags");
    }
    w.apply("revoke", revoke, alice).unwrap();
    assert_eq!(w.areas()[1]["properties"][0]["ownerId"], Value::Null);
}

#[test]
fn area_updates_keep_the_first_singleton_and_preserve_repeatable_properties_in_order() {
    let mut w = office();
    let chat =
        |id: &str| json!({"id":id, "type":"matrixRoomPropertyData", "displayName":id, "shouldOpenAutomatically":true});
    let audio = |id: &str| json!({"id":id, "type":"playAudio", "audioLink":"https://example.test/music.mp3"});
    let fields = vec![chat("one"), audio("a"), chat("two"), audio("b")];
    let edit = Edit::ModifyArea { id: "workshop".into(), fields: Map::new(), properties: Some(fields) };
    w.apply("update", edit, ADMIN).unwrap();
    assert_eq!(w.areas()[0]["properties"], json!([chat("one"), audio("a"), audio("b")]));
}

#[test]
fn deleting_an_area_or_unlinking_a_file_names_the_private_files_to_remove() {
    let mut w = office();
    let file = |name: &str| json!({"id": "f", "type": "openFile", "link": format!("http://maps/x/{name}"), "name": name, "newTab": false});
    let area = obj(
        json!({"id": "library", "x": 0, "y": 300, "width": 50, "height": 50, "name": "", "properties": [file("doc.pdf")]}),
    );
    w.apply("c1", Edit::CreateArea(area), ADMIN).unwrap();
    // The upload is closed: the file is to remove, found from its name and property id, not from the link.
    let unlinked = json!({"id": "f", "type": "openFile", "link": "", "name": "", "newTab": false});
    let applied = w
        .apply(
            "c2",
            Edit::ModifyArea { id: "library".into(), fields: Map::new(), properties: Some(vec![unlinked]) },
            ADMIN,
        )
        .unwrap();
    assert_eq!(applied.dropped_files, ["private/files/doc-f.pdf"]);

    // Deleting the area: the non-editor is refused, the editor's command names its files.
    w.apply(
        "c3",
        Edit::ModifyArea { id: "library".into(), fields: Map::new(), properties: Some(vec![file("b.pdf")]) },
        ADMIN,
    )
    .unwrap();
    let alice = Editor { uuid: "alice", tags: &[], can_edit: false };
    assert!(w.apply("c4", Edit::DeleteArea("library".into()), alice).is_err());
    let applied = w.apply("c5", Edit::DeleteArea("library".into()), ADMIN).unwrap();
    assert_eq!(applied.dropped_files, ["private/files/b-f.pdf"]);
    assert!(doc(&w)["areas"].as_array().unwrap().iter().all(|a| a["id"] != "library"));
}

#[test]
fn an_uploaded_sound_goes_once_its_property_stops_using_it() {
    // 95f0b95567 (FileModule.test): removed, replaced by another file, swapped for a URL, or deleted with its entity.
    const SOUND: &str = "assets/sounds/gong-s.mp3";
    let uploaded = json!({"id": "s", "type": "playAudio", "audioLink": "http://maps/assets/sounds/gong-s.mp3", "audioName": "gong.mp3"});
    let linked = json!({"id": "s", "type": "playAudio", "audioLink": "https://x.test/a.mp3"});
    let mut w = office();
    let entity =
        obj(json!({"prefabRef": {"id": "radio", "collectionName": "basic"}, "x": 300, "y": 300, "properties": []}));
    w.apply("c0", Edit::CreateEntity { id: "e".into(), entity }, ADMIN).unwrap();
    let mut set = |props: Vec<Value>| {
        let edit = Edit::ModifyEntity { id: "e".into(), fields: Map::new(), properties: Some(props) };
        w.apply("c", edit, ADMIN).unwrap().dropped_files
    };
    let quieter = {
        let mut p = uploaded.clone();
        p["volume"] = json!(0.5);
        p
    };
    let bell = {
        let mut p = uploaded.clone();
        p["audioName"] = json!("bell.mp3");
        p
    };
    // Still used: kept. A URL has no file. Then replaced, then swapped for a URL.
    assert!(set(vec![uploaded.clone()]).is_empty());
    assert!(set(vec![quieter]).is_empty());
    assert_eq!(set(vec![bell]), [SOUND]);
    assert_eq!(set(vec![linked.clone()]), ["assets/sounds/bell-s.mp3"]);
    assert!(set(vec![]).is_empty());
    set(vec![uploaded]);
    let applied = w.apply("c9", Edit::DeleteEntity("e".into()), ADMIN).unwrap();
    assert_eq!(applied.dropped_files, [SOUND]);
}

#[test]
fn an_uploaded_file_stays_in_its_folder_whatever_the_client_names() {
    // 8bc544ce0f: the property id comes from the client; with USE_DOMAIN_NAME_IN_PATH, `/../other.domain` would
    // reach another world's folder.
    use FileKind::{Document, Sound};
    assert_eq!(uploaded_file_path("doc.PDF", "p-1", Document).unwrap(), "private/files/doc-p-1.PDF");
    assert_eq!(uploaded_file_path("../../a.b.png", "p", Document).unwrap(), "private/files/a.b-p.png");
    for id in ["/../../../../other.domain", "..\\other", "a/b"] {
        assert!(uploaded_file_path("doc.pdf", id, Document).is_err(), "{id}");
        assert!(uploaded_file_path("gong.mp3", id, Sound).is_err(), "{id}");
    }
    for name in ["page.html", ".pdf", "pdf", "doc.pdf.exe"] {
        assert!(uploaded_file_path(name, "p", Document).is_err(), "{name}");
    }
}

#[test]
fn each_kind_of_upload_has_its_folder_and_formats() {
    // e2c5f174df: the client says what the file is for; it can only choose between the two lists.
    use FileKind::{Document, Sound};
    assert_eq!(uploaded_file_path("gong.mp3", "p", Sound).unwrap(), "assets/sounds/gong-p.mp3");
    for ext in ["ogg", "wav", "M4A", "flac"] {
        assert!(uploaded_file_path(&format!("a.{ext}"), "p", Sound).unwrap().starts_with("assets/sounds/"));
    }
    assert_eq!(uploaded_file_path("doc.pdf", "p", Document).unwrap(), "private/files/doc-p.pdf");
    for (name, kind) in [("x.pdf", Sound), ("x.png", Sound), ("x.mp3", Document), ("x.html", Sound)] {
        assert!(uploaded_file_path(name, "p", kind).is_err(), "{name} as {kind:?}");
    }
}

#[test]
fn a_deleted_custom_entity_takes_its_placed_copies_with_it() {
    let mut w = office();
    let custom = |id: &str, prefab: &str| Edit::CreateEntity {
        id: id.into(),
        entity: obj(
            json!({"prefabRef": {"id": prefab, "collectionName": "custom entities"}, "x": 300, "y": 300, "properties": []}),
        ),
    };
    w.apply("c1", custom("a", "statue"), ADMIN).unwrap();
    w.apply("c2", custom("b", "statue"), ADMIN).unwrap();
    w.apply("c3", custom("c", "fountain"), ADMIN).unwrap();
    w.apply("c4", Edit::DeleteCustomEntity("statue".into()), ADMIN).unwrap();
    let left = doc(&w)["entities"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(left, ["c"]);
}

#[test]
fn a_command_that_breaks_the_file_is_refused_and_changes_nothing() {
    let mut w = office();
    let before = doc(&w);
    let broken = Edit::ModifyArea { id: "workshop".into(), fields: obj(json!({"width": "wide"})), properties: None };
    let refused = w.apply("c1", broken, ADMIN).unwrap_err();
    assert_eq!(refused, "Code: invalid_type ~ Path: areas[0].width ~ Message: Expected number, received string");
    assert_eq!(doc(&w), before);
    assert_eq!(w.last_command_id(), None);
}

#[test]
fn a_zone_editor_neither_pulls_an_entity_into_their_zone_nor_edits_one_outside_it() {
    let mut w = office();
    let builder_tags = ["builder".to_owned()];
    let builder = Editor { uuid: "carl", tags: &builder_tags, can_edit: false };
    w.apply("c1", place("statue", 300.0, 300.0), ADMIN).unwrap();
    let before = doc(&w);
    let modify = |fields: Value| Edit::ModifyEntity { id: "statue".into(), fields: obj(fields), properties: None };

    // Into the zone, or renamed where it stands: refused, the file unchanged.
    assert!(w.apply("c2", modify(json!({"x": 50, "y": 50})), builder).is_err());
    assert!(w.apply("c3", modify(json!({"x": 300, "y": 300, "name": "mine"})), builder).is_err());
    assert_eq!(doc(&w), before);
    // Nor deleted.
    assert!(w.apply("c4", Edit::DeleteEntity("statue".into()), builder).is_err());
    assert_eq!(doc(&w), before);
}

#[test]
fn only_someone_who_edits_somewhere_may_upload() {
    let w = office();
    let builder_tags = ["builder".to_owned()];
    assert!(w.has_editor_access(ADMIN));
    assert!(w.has_editor_access(Editor { uuid: "carl", tags: &builder_tags, can_edit: false }));
    // Bob owns a desk.
    assert!(w.has_editor_access(Editor { uuid: "bob", tags: &[], can_edit: false }));
    assert!(!w.has_editor_access(Editor { uuid: "vera", tags: &[], can_edit: false }));
}

#[test]
fn a_desk_claim_compares_livekit_and_access_defaults_without_changing_permissions() {
    let mut original = doc(&office());
    let properties = original["areas"][1]["properties"].as_array_mut().unwrap();
    properties.push(json!({"id":"rights","type":"restrictedRightsPropertyData","writeTags":["staff"]}));
    properties.push(json!({"id":"call","type":"livekitRoomProperty","roomName":"Desk",
        "livekitRoomConfig":{"startWithAudioMuted":false,"startWithVideoMuted":false}}));
    properties.push(json!({"id":"tip","type":"tooltipPropertyData","content":"Desk","duration":5000.0}));
    let mut submitted = properties.clone();
    submitted[3]["duration"] = json!(5000);
    submitted[0]["ownerId"] = json!("alice");
    submitted[1]["readTags"] = json!([]);
    submitted[2]["livekitRoomConfig"]["disableChat"] = json!(false);
    submitted[2]["livekitRoomConfig"]["raiseHandEnabled"] = json!(true);
    let mut w = Wam::parse(&serde_json::to_vec(&original).unwrap()).unwrap();
    let alice = Editor { uuid: "alice", tags: &[], can_edit: false };
    let edit = |properties| Edit::ModifyArea { id: "desk".into(), fields: Map::new(), properties: Some(properties) };
    for value in [json!(false), Value::Null] {
        let mut changed = submitted.clone();
        changed[2]["livekitRoomConfig"]["raiseHandEnabled"] = value;
        assert!(w.authorize(&edit(changed), alice).is_err());
    }
    let mut changed = submitted.clone();
    changed[3]["duration"] = json!(5001);
    assert!(w.authorize(&edit(changed), alice).is_err());
    let mut changed = submitted.clone();
    changed[1]["writeTags"] = json!(["visitor"]);
    assert!(w.authorize(&edit(changed), alice).is_err());
    assert_eq!(doc(&w), original);
    w.apply("claim", edit(submitted), alice).unwrap();
    assert_eq!(w.areas()[1]["properties"][0]["ownerId"], "alice");
}

#[test]
fn a_chat_room_opens_only_through_an_area_the_player_may_enter() {
    let chat = |room: &str| {
        json!({"id":room,"type":"matrixRoomPropertyData","shouldOpenAutomatically":false,
        "displayName":"","serverData":{"matrixRoomId":room}})
    };
    let rights = |read: Value, write: Value| json!({"id":"r","type":"restrictedRightsPropertyData","readTags":read,"writeTags":write});
    let area = |id: &str, properties: Value| json!({"id":id,"x":0,"y":0,"width":9,"height":9,"name":"","visible":true,"properties":properties});
    let w = Wam::parse(
        json!({"version":"2.1.0","mapUrl":"./a.tmj","entityCollections":[],"entities":{},"areas":[
            area("open", json!([chat("!open:d")])),
            area("untagged", json!([rights(json!([]), json!([])), chat("!untagged:d")])),
            area("readers", json!([rights(json!(["staff"]), json!(["boss"])), chat("!staff:d"), chat("!shared:d")])),
            area("lobby", json!([chat("!shared:d")])),
            area("new", json!([{"id":"n","type":"matrixRoomPropertyData","shouldOpenAutomatically":false,"displayName":""}])),
        ]})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let opens = |room: &str, tags: &[&str], can_edit| {
        let tags: Vec<String> = tags.iter().map(|tag| (*tag).to_owned()).collect();
        w.opens_chat_room(room, &tags, can_edit)
    };
    for room in ["!open:d", "!untagged:d", "!shared:d"] {
        assert!(opens(room, &[], false), "{room}");
    }
    assert!(!opens("!staff:d", &["visitor"], false));
    assert!(opens("!staff:d", &["staff"], false));
    assert!(opens("!staff:d", &["boss"], false));
    assert!(opens("!staff:d", &[], true), "map editors enter every area");
    assert!(!opens("!elsewhere:d", &["staff"], true));
    assert!(!opens("", &[], true));
}
