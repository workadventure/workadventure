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

/// Defaults materialized by WAMFileFormat.parse before JSON Patch resolves paths.
/// Zod 3 leaves an outer optional field absent, even if its inner type has a default.
pub(crate) fn apply_patch_defaults(item: &mut Value) {
    let Some(properties) = item.get_mut("properties").and_then(Value::as_array_mut) else { return };
    for property in properties {
        let Some(fields) = property.as_object_mut() else { continue };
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

/// Fields shared by WAMEntityData and the full Tiled EntityData.
pub(crate) fn check_entity(entity: &Value, path: &str) -> Result<(), String> {
    check_fields(entity, path, &[("x", Num, true), ("y", Num, true), ("name", Str, false)])?;
    check_fields(
        &entity["prefabRef"],
        &format!("{path}.prefabRef"),
        &[("id", Str, true), ("collectionName", Str, true)],
    )?;
    if let Some(properties) = entity.get("properties") {
        for (i, p) in
            properties.as_array().ok_or_else(|| format!("{path}.properties must be an array"))?.iter().enumerate()
        {
            check(p, true, &format!("{path}.properties[{i}]"))?;
        }
    }
    Ok(())
}

/// Tiled stores the entire prefab alongside the reference.
pub fn check_tiled_entity(entity: &Value) -> Result<(), String> {
    check_entity(entity, "entity")?;
    check_fields(entity, "entity", &[("id", Str, true)])?;
    let prefab = &entity["prefab"];
    check_fields(
        prefab,
        "prefab",
        &[
            ("id", Str, true),
            ("name", Str, true),
            ("tags", Strs, true),
            ("imagePath", Str, true),
            ("color", Str, true),
            ("depthOffset", Num, false),
            ("ownerId", Str, false),
        ],
    )?;
    if !matches!(prefab["direction"].as_str(), Some("Left" | "Up" | "Down" | "Right")) {
        return Err("prefab.direction is invalid".into());
    }
    if let Some(grid) = prefab.get("collisionGrid") {
        check_collision_grid(grid)?;
    }
    Ok(())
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
