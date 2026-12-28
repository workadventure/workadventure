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
    /// jitsiRoomConfig: optional booleans.
    JitsiConfig,
    /// livekitRoomConfig: two booleans, two optional ones.
    LivekitConfig,
    /// matrixRoomPropertyData.serverData: an optional `matrixRoomId` string.
    MatrixServerData,
    /// z.unknown().
    Any,
}

use Kind::*;

const INF: f64 = f64::INFINITY;

/// (field, kind, required).
type Fields = &'static [(&'static str, Kind, bool)];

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
    ("jitsiRoomConfig", JitsiConfig, true),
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
    ("livekitRoomConfig", LivekitConfig, false),
    ("livekitRoomAdminTag", Str, false),
];

/// The fields of a property type, for an area or an entity; None if that type is not allowed there.
fn fields(kind: &str, entity: bool) -> Option<Fields> {
    let both = match kind {
        "jitsiRoomProperty" => Some(JITSI),
        "playAudio" => Some(PLAY_AUDIO),
        "openWebsite" => Some(OPEN_WEBSITE),
        "openFile" => Some(OPEN_FILE),
        "livekitRoomProperty" => Some(LIVEKIT),
        _ => None,
    };
    if both.is_some() {
        return both;
    }
    if entity {
        return (kind == "entityDescriptionProperties").then_some(DESCRIPTION);
    }
    Some(match kind {
        "start" => &[("isDefault", Bool, false)],
        "exit" => &[("url", Str, true), ("areaName", Str, true)],
        "focusable" => &[("zoom_margin", Num, false)],
        "highlight" => &[
            ("opacity", Range(0.0, 1.0), false),
            ("gradientWidth", Range(0.0, INF), false),
            ("duration", Num, false),
            ("color", Str, false),
        ],
        "silent" => &[],
        "speakerMegaphone" => &[("name", Str, true), ("chatEnabled", Bool, false), ("seeAttendees", Bool, false)],
        "listenerMegaphone" => &[
            ("speakerZoneName", Str, true),
            ("chatEnabled", Bool, false),
            ("allowTalking", Bool, false),
            ("raiseHandEnabled", Bool, false),
            ("waitingLink", Str, false),
        ],
        "areaDescriptionProperties" => DESCRIPTION,
        "restrictedRightsPropertyData" => &[("writeTags", Strs, false), ("readTags", Strs, false)],
        "personalAreaPropertyData" => {
            &[("accessClaimMode", ClaimMode, true), ("allowedTags", Strs, false), ("ownerId", StrOrNull, true)]
        }
        "extensionModule" => &[("subtype", Str, true), ("data", Any, false)],
        "matrixRoomPropertyData" => &[
            ("shouldOpenAutomatically", Bool, true),
            ("displayName", Str, true),
            ("serverData", MatrixServerData, false),
        ],
        "tooltipPropertyData" => &[("content", Str, true), ("duration", Num, false)],
        "maxUsersInAreaPropertyData" => &[("maxUsers", RangeOrNull(0.0, INF), false)],
        "lockableAreaPropertyData" => &[("allowedTags", Strs, false)],
        _ => return None,
    })
}

fn fits(v: &Value, kind: Kind) -> bool {
    let optional_bool = |key: &str| v.get(key).is_none_or(Value::is_boolean);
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
        JitsiConfig => v.is_object() && ["startWithAudioMuted", "startWithVideoMuted"].into_iter().all(optional_bool),
        LivekitConfig => {
            v.is_object()
                && v["startWithAudioMuted"].is_boolean()
                && v["startWithVideoMuted"].is_boolean()
                && ["disableChat", "raiseHandEnabled"].into_iter().all(optional_bool)
        }
        MatrixServerData => v.is_object() && v.get("matrixRoomId").is_none_or(Value::is_string),
        Any => true,
    }
}

/// Zod 3 leaves an outer optional field absent, even if its inner type has a default.
pub(crate) fn apply_property_defaults(property: &mut Value) {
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
    let base: Fields = &[("buttonLabel", Str, false), ("hideButtonLabel", Bool, false), ("resourceUrl", Str, false)];
    check_fields(p, what, base)?;
    check_fields(p, what, fields)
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

/// Fields shared by WAMEntityData and the full Tiled EntityData.
pub(crate) fn check_entity(entity: &Value, path: &str) -> Result<(), String> {
    check_fields(entity, path, ENTITY_POSITION)?;
    check_fields(&entity["prefabRef"], &format!("{path}.prefabRef"), PREFAB_REF)?;
    if let Some(properties) = entity.get("properties") {
        for (i, p) in
            properties.as_array().ok_or_else(|| format!("{path}.properties must be an array"))?.iter().enumerate()
        {
            check(p, true, &format!("{path}.properties[{i}]"))?;
        }
    }
    Ok(())
}

/// MapValidator groups all field errors by entity index.
#[derive(Default)]
struct EntityIssues(Vec<String>);

impl EntityIssues {
    fn report(&mut self, path: &str, reason: &str) {
        self.0.push(format!(r#"For field "{path}": {reason}"#));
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
            validate(self, &format!("{path}.{i}"), item);
        }
    }

    fn fields(&mut self, path: &str, object: &Value, fields: Fields) {
        for &(name, kind, required) in fields {
            let field = format!("{path}.{name}");
            match object.get(name) {
                None if required => self.report(&field, "Required"),
                Some(value) if !fits(value, kind) => match kind {
                    Num => self.report(&field, &expected("number", value)),
                    Str => self.report(&field, &expected("string", value)),
                    Strs => self.items(&field, value, |issues, key, tag| {
                        if !tag.is_string() {
                            issues.report(key, &expected("string", tag));
                        }
                    }),
                    _ => self.report(&field, "Invalid input"),
                },
                _ => {}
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

    fn entity(&mut self, path: &str, entity: &Value) {
        self.fields(path, entity, &[("id", Str, true)]);
        self.fields(path, entity, ENTITY_POSITION);
        if let Some(properties) = entity.get("properties") {
            self.items(&format!("{path}.properties"), properties, |issues, key, property| {
                if check(property, true, "property").is_err() {
                    issues.report(key, "Invalid input");
                }
            });
        }
        let prefab = format!("{path}.prefab");
        self.object(&prefab, entity.get("prefab"), |issues, v| issues.prefab(&prefab, v));
        let reference = format!("{path}.prefabRef");
        self.object(&reference, entity.get("prefabRef"), |issues, v| issues.fields(&reference, v, PREFAB_REF));
    }
}

pub fn check_tiled_entity_at(entity: &Value, index: usize) -> Result<(), String> {
    let mut issues = EntityIssues::default();
    let path = index.to_string();
    issues.object(&path, Some(entity), |issues, v| issues.entity(&path, v));
    if issues.0.is_empty() { Ok(()) } else { Err(issues.0.join(",")) }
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

pub(crate) fn check_settings(settings: &Value) -> Result<(), String> {
    check_fields(settings, "settings", &[])?;
    if let Some(m) = settings.get("megaphone") {
        check_fields(
            m,
            "settings.megaphone",
            &[
                ("enabled", Bool, true),
                ("title", Str, false),
                ("scope", Str, false),
                ("rights", Strs, false),
                ("audienceVideoFeedbackActivated", Bool, false),
                ("notificationSoundUrl", Str, false),
                ("enableSoundNotifications", Bool, false),
            ],
        )?;
        if let Some(recording) = m.get("recording") {
            check_fields(
                recording,
                "settings.megaphone.recording",
                &[("enabled", Bool, true), ("rights", Strs, false)],
            )?;
        }
    }
    if let Some(recording) = settings.get("recording") {
        check_fields(recording, "settings.recording", &[("enableSounds", Bool, false), ("rights", Strs, false)])?;
    }
    Ok(())
}

pub(crate) fn check_metadata(metadata: &Value) -> Result<(), String> {
    check_fields(
        metadata,
        "metadata",
        &[
            ("name", StrOrNull, false),
            ("description", StrOrNull, false),
            ("copyright", StrOrNull, false),
            ("thumbnail", StrOrNull, false),
            ("areasSearchable", RangeOrNull(-INF, INF), false),
            ("entitiesSearchable", RangeOrNull(-INF, INF), false),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn optional_room_fields_can_be_missing_but_not_null() {
        for key in ["startWithAudioMuted", "startWithVideoMuted"] {
            assert!(!fits(&json!({(key):null}), JitsiConfig));
        }
        for key in ["disableChat", "raiseHandEnabled"] {
            let config = json!({"startWithAudioMuted":true,"startWithVideoMuted":false,(key):null});
            assert!(!fits(&config, LivekitConfig));
        }
        assert!(fits(&json!({}), MatrixServerData));
        assert!(!fits(&json!({"matrixRoomId":null}), MatrixServerData));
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
