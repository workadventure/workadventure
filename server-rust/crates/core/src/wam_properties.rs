//! The property schemas of a WAM file: libs/map-editor's AreaDataProperty and EntityDataProperty unions.
//! map-storage stores command properties as they come, but parses the whole file (WAMFileFormat) every time it
//! loads it: a property this server accepted and the schema refuses would make the map unreadable by the
//! TypeScript servers. Fields with a default may be absent; unknown fields pass (zod strips them).

use serde_json::Value;

#[derive(Clone, Copy)]
enum Kind {
    Str,
    /// A string, or null.
    StrOrNull,
    Bool,
    Num,
    /// A number within bounds.
    Range(f64, f64),
    /// A number within bounds, or null.
    RangeOrNull(f64, f64),
    Strs,
    Trigger,
    ClaimMode,
    Object(Fields),
    /// z.unknown().
    Any,
}

use Kind::*;

const INF: f64 = f64::INFINITY;

/// (field, kind, required).
type Fields = &'static [(&'static str, Kind, bool)];

const PROPERTY_BASE: Fields =
    &[("buttonLabel", Str, false), ("hideButtonLabel", Bool, false), ("resourceUrl", Str, false)];
const JITSI_CONFIG: Kind = Object(&[("startWithAudioMuted", Bool, false), ("startWithVideoMuted", Bool, false)]);
const LIVEKIT_CONFIG: Kind = Object(&[
    ("startWithAudioMuted", Bool, true),
    ("startWithVideoMuted", Bool, true),
    ("disableChat", Bool, false),
    ("raiseHandEnabled", Bool, false),
]);
const MATRIX_SERVER_DATA: Kind = Object(&[("matrixRoomId", Str, false)]);
const DESCRIPTION: Fields = &[("description", Str, false), ("searchable", Bool, false)];
const JITSI: Fields = &[
    ("roomName", Str, true),
    ("jitsiUrl", Str, false),
    ("closable", Bool, false),
    ("trigger", Trigger, false),
    ("triggerMessage", Str, false),
    ("noPrefix", Bool, false),
    ("width", Range(1.0, 100.0), false),
    ("jitsiRoomAdminTag", Str, false),
    ("jitsiRoomConfig", JITSI_CONFIG, true),
];
const PLAY_AUDIO: Fields = &[
    ("audioLink", Str, true),
    // The file uploaded to the map-storage, which audioLink then points to; absent for a typed URL.
    ("audioName", StrOrNull, false),
    ("volume", Num, false),
    ("triggerMessage", Str, false),
    ("playForAllUsers", Bool, false),
    ("audibleRadius", RangeOrNull(0.0, INF), false),
];
const OPEN_WEBSITE: Fields = &[
    ("link", StrOrNull, false),
    ("newTab", Bool, false),
    ("closable", Bool, false),
    ("allowAPI", Bool, false),
    ("trigger", Trigger, false),
    ("triggerMessage", Str, false),
    ("width", Range(1.0, 100.0), false),
    ("policy", Str, false),
    ("position", Num, false),
    ("application", Str, false),
    ("poster", Str, false),
    ("placeholder", Str, false),
    ("icon", Str, false),
    ("label", Str, false),
    ("regexUrl", Str, false),
    ("targetEmbedableUrl", Str, false),
    ("forceNewTab", Bool, false),
    ("hideUrl", Bool, false),
];
const OPEN_FILE: Fields = &[
    ("link", StrOrNull, false),
    ("name", StrOrNull, true),
    ("newTab", Bool, false),
    ("closable", Bool, false),
    ("trigger", Trigger, false),
    ("triggerMessage", Str, false),
    ("width", Range(1.0, 100.0), false),
    ("policy", Str, false),
    ("position", Num, false),
    ("hideUrl", Bool, false),
];
const LIVEKIT: Fields = &[
    ("roomName", Str, true),
    ("triggerMessage", Str, false),
    ("livekitRoomConfig", LIVEKIT_CONFIG, false),
    ("livekitRoomAdminTag", Str, false),
];

// EntityDataProperty order also determines Zod's list of accepted discriminators.
const ENTITY_PROPERTIES: &[(&str, Fields)] = &[
    ("jitsiRoomProperty", JITSI),
    ("playAudio", PLAY_AUDIO),
    ("openWebsite", OPEN_WEBSITE),
    ("openFile", OPEN_FILE),
    ("entityDescriptionProperties", DESCRIPTION),
    ("livekitRoomProperty", LIVEKIT),
];

const AREA_PROPERTIES: &[(&str, Fields)] = &[
    ("start", &[("isDefault", Bool, false)]),
    ("exit", &[("url", Str, true), ("areaName", Str, true)]),
    ("focusable", &[("zoom_margin", Num, false)]),
    (
        "highlight",
        &[
            ("opacity", Range(0.0, 1.0), false),
            ("gradientWidth", Range(0.0, INF), false),
            ("duration", Num, false),
            ("color", Str, false),
        ],
    ),
    ("silent", &[]),
    ("jitsiRoomProperty", JITSI),
    ("playAudio", PLAY_AUDIO),
    ("openWebsite", OPEN_WEBSITE),
    ("openFile", OPEN_FILE),
    ("speakerMegaphone", &[("name", Str, true), ("chatEnabled", Bool, false), ("seeAttendees", Bool, false)]),
    (
        "listenerMegaphone",
        &[
            ("speakerZoneName", Str, true),
            ("chatEnabled", Bool, false),
            ("allowTalking", Bool, false),
            ("raiseHandEnabled", Bool, false),
            ("waitingLink", Str, false),
        ],
    ),
    ("areaDescriptionProperties", DESCRIPTION),
    ("restrictedRightsPropertyData", &[("writeTags", Strs, false), ("readTags", Strs, false)]),
    (
        "personalAreaPropertyData",
        &[("accessClaimMode", ClaimMode, true), ("allowedTags", Strs, false), ("ownerId", StrOrNull, true)],
    ),
    ("extensionModule", &[("subtype", Str, true), ("data", Any, false)]),
    (
        "matrixRoomPropertyData",
        &[
            ("serverData", MATRIX_SERVER_DATA, false),
            ("shouldOpenAutomatically", Bool, true),
            ("displayName", Str, true),
        ],
    ),
    ("tooltipPropertyData", &[("content", Str, true), ("duration", Num, false)]),
    ("livekitRoomProperty", LIVEKIT),
    ("maxUsersInAreaPropertyData", &[("maxUsers", RangeOrNull(0.0, INF), false)]),
    ("lockableAreaPropertyData", &[("allowedTags", Strs, false)]),
];

fn properties(entity: bool) -> &'static [(&'static str, Fields)] {
    if entity { ENTITY_PROPERTIES } else { AREA_PROPERTIES }
}

fn fields(kind: &str, entity: bool) -> Option<Fields> {
    properties(entity).iter().find(|(name, _)| *name == kind).map(|(_, schema)| *schema)
}

/// The editor drops unrecognized fields when parsing an older area property.
/// Only ignore omissions. Submitted changes and missing schema fields still compare normally.
pub(crate) fn omit_legacy_fields(stored: &mut Value, submitted: &Value) {
    let Some(schema) = stored["type"].as_str().and_then(|kind| fields(kind, false)) else { return };
    if let Some(object) = stored.as_object_mut() {
        object.retain(|key, _| {
            matches!(key.as_str(), "id" | "type")
                || submitted.get(key).is_some()
                || PROPERTY_BASE.iter().chain(schema).any(|(name, _, _)| *name == key)
        });
    }
}

fn fits(v: &Value, kind: Kind) -> bool {
    match kind {
        Str => v.is_string(),
        StrOrNull => v.is_string() || v.is_null(),
        Bool => v.is_boolean(),
        Num => v.is_number(),
        Range(min, max) => v.as_f64().is_some_and(|n| (min..=max).contains(&n)),
        RangeOrNull(min, max) => v.is_null() || fits(v, Range(min, max)),
        Strs => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        Trigger => matches!(v.as_str(), Some("onenter" | "onaction" | "onicon")),
        ClaimMode => matches!(v.as_str(), Some("dynamic" | "static")),
        Object(fields) => {
            v.is_object()
                && fields.iter().all(|&(key, kind, required)| v.get(key).map_or(!required, |value| fits(value, kind)))
        }
        Any => true,
    }
}

/// Zod 3 leaves an outer optional field absent, even if its inner type has a default.
pub fn apply_property_defaults(property: &mut Value) {
    let Some(fields) = property.as_object_mut() else { return };
    match fields.get("type").and_then(Value::as_str) {
        Some("livekitRoomProperty") => {
            if let Some(config) = fields.get_mut("livekitRoomConfig").and_then(Value::as_object_mut) {
                config.entry("disableChat").or_insert(false.into());
                config.entry("raiseHandEnabled").or_insert(true.into());
            }
        }
        Some("highlight") => {
            fields.entry("opacity").or_insert(0.6.into());
            fields.entry("gradientWidth").or_insert(10.into());
            fields.entry("duration").or_insert(250.into());
            fields.entry("color").or_insert_with(|| "#000000".into());
        }
        Some(kind @ ("openFile" | "openWebsite")) => {
            if kind == "openWebsite" {
                fields.entry("application").or_insert_with(|| "website".into());
                fields.entry("forceNewTab").or_insert(false.into());
            }
            fields.entry("link").or_insert_with(|| "https://workadventu.re".into());
            fields.entry("newTab").or_insert(false.into());
            fields.entry("hideUrl").or_insert(false.into());
        }
        Some("speakerMegaphone") => {
            fields.entry("chatEnabled").or_insert(false.into());
            fields.entry("seeAttendees").or_insert(false.into());
        }
        Some("listenerMegaphone") => {
            fields.entry("chatEnabled").or_insert(false.into());
            fields.entry("allowTalking").or_insert(false.into());
            fields.entry("raiseHandEnabled").or_insert(true.into());
        }
        Some("areaDescriptionProperties" | "entityDescriptionProperties") => {
            fields.entry("searchable").or_insert(false.into());
        }
        Some("restrictedRightsPropertyData") => {
            fields.entry("readTags").or_insert_with(|| Value::Array(vec![]));
            fields.entry("writeTags").or_insert_with(|| Value::Array(vec![]));
        }
        Some("personalAreaPropertyData") => {
            fields.entry("allowedTags").or_insert_with(|| Value::Array(vec![]));
        }
        Some("tooltipPropertyData") => {
            fields.entry("duration").or_insert(5000.into());
        }
        _ => {}
    }
}

/// Checks one property of an area (`entity` false) or an entity.
pub fn check(p: &Value, entity: bool, what: &str) -> Result<(), String> {
    let kind = p["type"].as_str().ok_or(format!("{what}.type must be a string"))?;
    if !p["id"].is_string() {
        return Err(format!("{what}.id must be a string"));
    }
    let fields = fields(kind, entity).ok_or_else(|| {
        format!("{what}: \"{kind}\" is not a property of an {}", if entity { "entity" } else { "area" })
    })?;
    check_fields(p, what, PROPERTY_BASE)?;
    check_fields(p, what, fields)
}

/// The Matrix resource hook returns only the fields declared by the editor.
/// Reuse the WAM schema for both validation and projection, including serverData.
pub fn matrix_room_property(input: &Value) -> Option<Value> {
    let kind = "matrixRoomPropertyData";
    if input["type"] != kind {
        return None;
    }
    check(input, false, "roomArea").ok()?;
    let mut property = serde_json::json!({"type": kind, "id": input["id"]});
    for &(name, field, _) in PROPERTY_BASE.iter().chain(fields(kind, false)?) {
        let Some(value) = input.get(name) else { continue };
        property[name] = match field {
            Object(keys) => Value::Object(
                keys.iter().filter_map(|&(k, _, _)| value.get(k).map(|v| (k.to_owned(), v.clone()))).collect(),
            ),
            _ => value.clone(),
        };
    }
    Some(property)
}

fn check_fields(p: &Value, what: &str, fields: Fields) -> Result<(), String> {
    if !p.is_object() {
        return Err(format!("{what} must be an object"));
    }
    for (name, kind, required) in fields {
        match p.get(*name) {
            // `.optional()` takes undefined, not null: a field there must have its type.
            None => {
                if *required {
                    return Err(format!("{what}.{name} is required"));
                }
            }
            Some(v) => {
                if !fits(v, *kind) {
                    return Err(format!("{what}.{name} is invalid"));
                }
            }
        }
    }
    Ok(())
}

const ENTITY_POSITION: Fields = &[("x", Num, true), ("y", Num, true), ("name", Str, false)];
const PREFAB_REF: Fields = &[("collectionName", Str, true), ("id", Str, true)];

enum Format {
    Tiled,
    Wam,
}

struct Issues {
    format: Format,
    errors: Vec<String>,
}

impl Issues {
    fn issue(&mut self, path: &str, code: &str, reason: &str) {
        self.errors.push(match self.format {
            Format::Tiled => format!(r#"For field "{path}": {reason}"#),
            Format::Wam => format!("Code: {code} ~ Path: {path} ~ Message: {reason}"),
        });
    }

    fn report(&mut self, path: &str, reason: &str) {
        self.issue(path, "invalid_type", reason);
    }

    fn finish(self) -> Result<(), String> {
        if self.errors.is_empty() {
            return Ok(());
        }
        let separator = match self.format {
            Format::Tiled => ",",
            Format::Wam => " | ",
        };
        Err(self.errors.join(separator))
    }

    fn object(&mut self, path: &str, value: Option<&Value>, validate: impl FnOnce(&mut Self, &Value)) {
        match value {
            None => self.report(path, "Required"),
            Some(v) if !v.is_object() => self.report(path, &expected("object", v)),
            Some(v) => validate(self, v),
        }
    }

    fn items(&mut self, path: &str, value: &Value, mut validate: impl FnMut(&mut Self, &str, &Value)) {
        let Some(items) = value.as_array() else {
            self.report(path, &expected("array", value));
            return;
        };
        for (i, item) in items.iter().enumerate() {
            let key = match self.format {
                Format::Tiled => format!("{path}.{i}"),
                Format::Wam => format!("{path}[{i}]"),
            };
            validate(self, &key, item);
        }
    }

    fn fields(&mut self, path: &str, object: &Value, fields: Fields) {
        for &(name, kind, required) in fields {
            let Some(value) = object.get(name) else {
                if required {
                    self.report(&format!("{path}.{name}"), "Required");
                }
                continue;
            };
            if fits(value, kind) {
                continue;
            }
            let field = format!("{path}.{name}");
            match kind {
                Num => self.report(&field, &expected("number", value)),
                Str | StrOrNull => self.report(&field, &expected("string", value)),
                Bool => self.report(&field, &expected("boolean", value)),
                Range(min, max) | RangeOrNull(min, max) => match value.as_f64() {
                    None => self.report(&field, &expected("number", value)),
                    Some(n) if n < min => {
                        self.issue(&field, "too_small", &format!("Number must be greater than or equal to {min}"))
                    }
                    Some(_) => self.issue(&field, "too_big", &format!("Number must be less than or equal to {max}")),
                },
                Object(nested) => self.object(&field, Some(value), |issues, v| issues.fields(&field, v, nested)),
                Strs => self.items(&field, value, |issues, key, tag| {
                    if !tag.is_string() {
                        issues.report(key, &expected("string", tag));
                    }
                }),
                ClaimMode => match value.as_str() {
                    Some(v) => self.issue(
                        &field,
                        "invalid_enum_value",
                        &format!("Invalid enum value. Expected 'dynamic' | 'static', received '{v}'"),
                    ),
                    None => self.report(&field, &expected("'dynamic' | 'static'", value)),
                },
                _ => self.issue(&field, "invalid_union", "Invalid input"),
            }
        }
    }

    fn prefab(&mut self, path: &str, prefab: &Value) {
        self.fields(
            path,
            prefab,
            &[("id", Str, true), ("name", Str, true), ("tags", Strs, true), ("imagePath", Str, true)],
        );
        const DIRECTIONS: &str = "'Left' | 'Up' | 'Down' | 'Right'";
        let direction = format!("{path}.direction");
        match prefab.get("direction") {
            None => self.report(&direction, "Required"),
            Some(Value::String(v)) if matches!(v.as_str(), "Left" | "Up" | "Down" | "Right") => {}
            Some(Value::String(v)) => {
                self.report(&direction, &format!("Invalid enum value. Expected {DIRECTIONS}, received '{v}'"))
            }
            Some(v) => self.report(&direction, &expected(DIRECTIONS, v)),
        }
        self.fields(path, prefab, &[("color", Str, true)]);
        if let Some(grid) = prefab.get("collisionGrid") {
            self.items(&format!("{path}.collisionGrid"), grid, |issues, key, row| {
                issues.items(key, row, |issues, key, cell| {
                    if !cell.is_number() {
                        issues.report(key, &expected("number", cell));
                    }
                });
            });
        }
        self.fields(path, prefab, &[("depthOffset", Num, false), ("ownerId", Str, false)]);
    }

    fn property(&mut self, path: &str, property: &Value, entity: bool) {
        let Some(schema) = property["type"].as_str().and_then(|kind| fields(kind, entity)) else {
            let choices = properties(entity).iter().map(|(name, _)| *name).collect::<Vec<_>>().join("' | '");
            self.issue(
                &format!("{path}.type"),
                "invalid_union_discriminator",
                &format!("Invalid discriminator value. Expected '{choices}'"),
            );
            return;
        };
        self.fields(path, property, &[("id", Str, true)]);
        self.fields(path, property, PROPERTY_BASE);
        self.fields(path, property, schema);
    }

    fn entity(&mut self, path: &str, entity: &Value) {
        if matches!(self.format, Format::Tiled) {
            self.fields(path, entity, &[("id", Str, true)]);
        }
        self.fields(path, entity, ENTITY_POSITION);
        if let Some(properties) = entity.get("properties") {
            self.items(&format!("{path}.properties"), properties, |issues, key, property| {
                issues.object(key, Some(property), |issues, p| issues.property(key, p, true));
            });
        }
        if matches!(self.format, Format::Tiled) {
            let prefab = format!("{path}.prefab");
            self.object(&prefab, entity.get("prefab"), |issues, v| issues.prefab(&prefab, v));
        }
        let reference = format!("{path}.prefabRef");
        self.object(&reference, entity.get("prefabRef"), |issues, v| issues.fields(&reference, v, PREFAB_REF));
    }
}

pub fn check_tiled_entity_at(entity: &Value, index: usize) -> Result<(), String> {
    let mut issues = Issues { format: Format::Tiled, errors: Vec::new() };
    let path = index.to_string();
    issues.object(&path, Some(entity), |issues, v| issues.entity(&path, v));
    issues.finish()
}

pub(crate) fn invalid_wam_root(value: &Value) -> String {
    format!("Code: invalid_type ~ Path:  ~ Message: {}", expected("object", value))
}

fn expected(kind: &str, value: &Value) -> String {
    let actual = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    format!("Expected {kind}, received {actual}")
}

pub fn check_tiled_entity(entity: &Value) -> Result<(), String> {
    check_tiled_entity_at(entity, 0)
}

/// CollisionGrid in the map editor is an array of rows of numbers.
pub fn check_collision_grid(grid: &Value) -> Result<(), String> {
    if !grid.as_array().is_some_and(|rows| {
        rows.iter().all(|row| row.as_array().is_some_and(|cells| cells.iter().all(Value::is_number)))
    }) {
        return Err("prefab.collisionGrid is invalid".into());
    }
    Ok(())
}

const AREA: Fields = &[
    ("x", Num, true),
    ("y", Num, true),
    ("width", Num, true),
    ("height", Num, true),
    ("id", Str, true),
    ("visible", Bool, true),
    ("name", Str, true),
];
const MEGAPHONE: Fields = &[
    ("enabled", Bool, true),
    ("title", Str, false),
    ("scope", Str, false),
    ("rights", Strs, false),
    ("audienceVideoFeedbackActivated", Bool, false),
    ("notificationSoundUrl", Str, false),
    ("enableSoundNotifications", Bool, false),
    ("recording", Object(&[("enabled", Bool, true), ("rights", Strs, false)]), false),
];
const SETTINGS: Fields = &[
    ("megaphone", Object(MEGAPHONE), false),
    ("recording", Object(&[("rights", Strs, false), ("enableSounds", Bool, false)]), false),
];
const METADATA: Fields = &[
    ("name", StrOrNull, false),
    ("description", StrOrNull, false),
    ("copyright", StrOrNull, false),
    ("thumbnail", StrOrNull, false),
    ("areasSearchable", RangeOrNull(-INF, INF), false),
    ("entitiesSearchable", RangeOrNull(-INF, INF), false),
];

impl Issues {
    fn required_items(&mut self, path: &str, value: Option<&Value>, validate: impl FnMut(&mut Self, &str, &Value)) {
        match value {
            Some(value) => self.items(path, value, validate),
            None => self.report(path, "Required"),
        }
    }

    fn area(&mut self, path: &str, area: &Value) {
        self.fields(path, area, AREA);
        self.required_items(&format!("{path}.properties"), area.get("properties"), |issues, key, property| {
            issues.object(key, Some(property), |issues, p| issues.property(key, p, false));
        });
    }
}

/// Visit WAMFileFormat in schema order so uploads and patches report the same issues.
pub(crate) fn check_wam(doc: &serde_json::Map<String, Value>) -> Result<(), String> {
    let mut issues = Issues { format: Format::Wam, errors: Vec::new() };
    for name in ["version", "mapUrl"] {
        match doc.get(name) {
            None => issues.report(name, "Required"),
            Some(v) if !v.is_string() => issues.report(name, &expected("string", v)),
            _ => {}
        }
    }
    match doc.get("entities") {
        None => issues.report("entities", "Required"),
        Some(Value::Object(entities)) => {
            for (id, entity) in crate::wam::entity_entries(entities) {
                // zod-error skips empty string segments in object paths.
                let path = if id.is_empty() { "entities".to_owned() } else { format!("entities.{id}") };
                issues.object(&path, Some(entity), |issues, e| issues.entity(&path, e));
            }
        }
        Some(v) => issues.report("entities", &expected("object", v)),
    }
    issues.required_items("areas", doc.get("areas"), |issues, path, v| {
        issues.object(path, Some(v), |issues, area| issues.area(path, area));
    });
    issues.required_items("entityCollections", doc.get("entityCollections"), |issues, path, v| {
        issues.object(path, Some(v), |issues, c| {
            issues.fields(path, c, &[("url", Str, true)]);
            if !matches!(c["type"].as_str(), Some("file" | "marketplace")) {
                issues.issue(&format!("{path}.type"), "invalid_union", "Invalid input");
            }
        });
    });
    if let Some(id) = doc.get("lastCommandId").filter(|id| !id.is_string()) {
        issues.report("lastCommandId", &expected("string", id));
    }
    for (name, fields) in [("settings", SETTINGS), ("metadata", METADATA)] {
        if let Some(value) = doc.get(name) {
            issues.object(name, Some(value), |issues, v| issues.fields(name, v, fields));
        }
    }
    issues.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_entity_keys_do_not_add_an_empty_path_segment() {
        let doc = json!({
            "version": "2.1.0", "mapUrl": "./a.tmj", "areas": [], "entityCollections": [],
            "entities": {"": {"x": 0, "y": 1, "prefabRef": {"collectionName": "chairs"}}}
        });
        assert_eq!(
            check_wam(doc.as_object().unwrap()).unwrap_err(),
            "Code: invalid_type ~ Path: entities.prefabRef.id ~ Message: Required"
        );
    }

    #[test]
    fn optional_room_fields_can_be_missing_but_not_null() {
        for key in ["startWithAudioMuted", "startWithVideoMuted"] {
            assert!(!fits(&json!({(key):null}), JITSI_CONFIG));
        }
        for key in ["disableChat", "raiseHandEnabled"] {
            let config = json!({"startWithAudioMuted":true,"startWithVideoMuted":false,(key):null});
            assert!(!fits(&config, LIVEKIT_CONFIG));
        }
        assert!(fits(&json!({}), MATRIX_SERVER_DATA));
        assert!(!fits(&json!({"matrixRoomId":null}), MATRIX_SERVER_DATA));
    }

    #[test]
    fn properties_follow_the_map_editor_schemas() {
        let ok = |p: Value, entity: bool| check(&p, entity, "p").map_err(|e| format!("{p}: {e}"));
        ok(json!({"id": "a", "type": "silent"}), false).unwrap();
        ok(json!({"id": "a", "type": "highlight", "opacity": 0.6, "color": "#fff"}), false).unwrap();
        ok(json!({"id": "a", "type": "openFile", "link": null, "name": null, "extra": 1}), true).unwrap();
        ok(
            json!({"id": "a", "type": "personalAreaPropertyData", "accessClaimMode": "dynamic", "ownerId": null}),
            false,
        )
        .unwrap();
        ok(json!({"id": "a", "type": "livekitRoomProperty", "roomName": "r", "livekitRoomConfig": {"startWithAudioMuted": true, "startWithVideoMuted": false}}), true).unwrap();
        ok(json!({"id": "a", "type": "maxUsersInAreaPropertyData", "maxUsers": null}), false).unwrap();
        ok(json!({"id": "a", "type": "jitsiRoomProperty", "roomName": "r", "jitsiRoomConfig": {}}), false).unwrap();
        ok(json!({"id": "a", "type": "playAudio", "audioLink": "/s.mp3", "audioName": null}), true).unwrap();
        ok(json!({"id": "a", "type": "playAudio", "audioLink": "/s.mp3", "audioName": "s.mp3"}), false).unwrap();

        for (p, entity) in [
            (json!({"id": "a", "type": "nope"}), false),
            (json!({"id": "a", "type": "silent"}), true),
            (json!({"id": "a", "type": "entityDescriptionProperties"}), false),
            (json!({"id": "a", "type": "highlight", "opacity": 2}), false),
            (json!({"id": "a", "type": "openFile"}), false),
            (json!({"id": "a", "type": "exit", "url": "/x"}), false),
            (json!({"id": "a", "type": "openWebsite", "trigger": "never"}), false),
            (
                json!({"id": "a", "type": "personalAreaPropertyData", "accessClaimMode": "sometimes", "ownerId": null}),
                false,
            ),
            (json!({"id": "a", "type": "jitsiRoomProperty", "roomName": "r"}), false),
            (json!({"id": "a", "type": "silent", "buttonLabel": null}), false),
            (json!({"id": "a", "type": "playAudio", "audioLink": "/s.mp3", "audioName": 1}), false),
            (json!({"id": 3, "type": "silent"}), false),
        ] {
            assert!(ok(p.clone(), entity).is_err(), "{p} should be refused");
        }
    }
}
