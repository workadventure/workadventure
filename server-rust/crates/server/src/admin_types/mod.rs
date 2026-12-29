//! The admin's answers, typed from the zod schemas the pusher and the back read them with
//! (tools/gen-admin-types.sh). An answer that does not fit is refused and logged, as zod's `parse` throws.

#[allow(clippy::all, clippy::pedantic)]
mod generated;

#[cfg(test)]
mod contract;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use generated::*;

fn invalid_answer(what: &str) -> String {
    // Serde errors can include the offending value, including provider credentials.
    tracing::error!(%what, "an answer of the admin does not fit the contract");
    format!("Invalid answer from the admin to {what}")
}

/// Serde also decodes a positional array as a struct. Admin records must be JSON objects.
pub fn parse<T: DeserializeOwned>(what: &str, v: Value) -> Result<T, String> {
    if !v.is_object() {
        return Err(invalid_answer(what));
    }
    serde_json::from_value(v).map_err(|_| invalid_answer(what))
}

pub(crate) fn parse_list<T: DeserializeOwned>(what: &str, v: Value) -> Result<Vec<T>, String> {
    let Value::Array(items) = v else { return Err(invalid_answer(what)) };
    items.into_iter().map(|item| parse(what, item)).collect()
}

/// Whether `v` has `T`'s shape, without keeping it (answers relayed to the front as they came).
pub fn fits<T: DeserializeOwned>(v: &Value) -> bool {
    v.is_object() && T::deserialize(v).is_ok()
}

/// A2 chooses a single answer. Keep only fields of that variant so a map cannot
/// simultaneously act as a redirect when rendered by the browser or the HTML handler.
pub(crate) fn map_answer(raw: &Value) -> Option<Value> {
    raw.as_object()?;
    if let Some(details) = map_fields(raw) {
        return Some(details);
    }
    if let Ok(redirect) = RoomRedirect::deserialize(raw) {
        return serde_json::to_value(redirect).ok();
    }
    if raw["type"] == "error" { error_answer(raw) } else { None }
}

fn map_fields(raw: &Value) -> Option<Value> {
    let map = MapDetailsData::deserialize(raw).ok()?;
    if let Some(url) = raw.get("wamUrl") {
        reqwest::Url::parse(url.as_str()?).ok()?;
    }
    let mut result = serde_json::to_value(map).ok()?;
    // Generated Option and Vec fields can lose explicit nulls and empty arrays.
    // Use the same checked-in Zod schema to distinguish omission from these values.
    restore_explicit_fields(raw, &mut result, &SCHEMAS["MapDetailsData"])?;
    Some(result)
}

static SCHEMAS: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
    let mut schema: Value = serde_json::from_str(include_str!("../../../../tools/admin-answers.schema.json"))
        .expect("valid generated Admin schema");
    schema["definitions"].take()
});

fn restore_explicit_fields(raw: &Value, parsed: &mut Value, schema: &Value) -> Option<()> {
    let variants = schema["anyOf"].as_array().map(Vec::as_slice).unwrap_or_default();
    if raw.is_null() {
        let nullable = schema["type"].as_array().is_some_and(|types| types.iter().any(|t| t == "null"))
            || variants.iter().any(|v| v["type"] == "null");
        return nullable.then_some(());
    }
    let shape = variants.iter().find(|v| v["type"] != "null").unwrap_or(schema);
    if shape["type"] == "array" {
        let items = raw.as_array()?;
        if items.is_empty() {
            *parsed = Value::Array(vec![]);
        }
        for (item, output) in items.iter().zip(parsed.as_array_mut()?) {
            restore_explicit_fields(item, output, &shape["items"])?;
        }
    }
    if let Some(properties) = shape["properties"].as_object() {
        let fields = raw.as_object()?;
        for (key, value) in fields {
            if let Some(field) = properties.get(key) {
                if field.as_object().is_some_and(serde_json::Map::is_empty) {
                    parsed[key] = value.clone();
                } else {
                    restore_explicit_fields(value, &mut parsed[key], field)?;
                }
            }
        }
    }
    Some(())
}

/// A3's generated union is untagged and its literal discriminators became strings.
/// An error body must never authorize a join just because its status says "ok".
pub(crate) fn room_access_answer(raw: &Value) -> Option<Value> {
    match raw["status"].as_str() {
        Some("error") => return error_answer(raw),
        Some("ok") => {}
        _ => return None,
    }
    let access @ RoomAccess::Variant0 { .. } = RoomAccess::deserialize(raw).ok()? else { return None };
    let mut answer = serde_json::to_value(access).ok()?;
    restore_explicit_fields(raw, &mut answer, &SCHEMAS["RoomAccess"]["oneOf"][0])?;
    Some(answer)
}

/// Project only the fields declared by the corresponding ErrorApiData variant.
pub(crate) fn error_answer(raw: &Value) -> Option<Value> {
    if raw["status"] != "error" {
        return None;
    }
    let kind = raw["type"].as_str()?;
    if kind == "redirect" {
        return Some(
            serde_json::json!({"status":"error","type":"redirect","urlToRedirect":raw["urlToRedirect"].as_str()?}),
        );
    }
    if !matches!(kind, "error" | "unauthorized" | "retry")
        || ["image", "imageLogo"].iter().any(|key| raw.get(*key).is_some_and(|v| !v.is_string()))
    {
        return None;
    }
    let mut result = serde_json::to_value(ErrorApiData::deserialize(raw).ok()?).ok()?;
    if kind != "error"
        && let Some(button) = raw.get("buttonTitle")
    {
        if !button.is_null() && !button.is_string() {
            return None;
        }
        result["buttonTitle"] = button.clone();
    }
    if kind == "retry" {
        result["timeToRetry"] = raw["timeToRetry"].as_number()?.clone().into();
        result["canRetryManual"] = raw["canRetryManual"].as_bool()?.into();
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn map_objects_and_icon_properties_follow_the_admin_schema() {
        assert!(map_answer(&json!(["/other"])).is_none());
        for field in ["purpose", "type"] {
            let icon = json!({"sizes":"32x32","src":"/icon.png",(field):null});
            let map = json!({"group":null,"metatags":{"manifestIcons":[icon]}});
            assert!(map_answer(&map).is_none());
        }
    }

    #[test]
    fn map_answers_choose_a_single_variant_and_validate_urls() {
        let mixed = json!({"group":null,"metadata":{"custom":true},"cameraBackgrounds":[],"loadingLogo":null,
                          "redirectUrl":"/wrong","metatags":{"title":"Office","manifestIcons":[],"extra":"ignored"}});
        let map = map_answer(&mixed).unwrap();
        assert!(map.get("redirectUrl").is_none());
        assert!(map["metatags"].get("extra").is_none());
        assert_eq!(map["metadata"], mixed["metadata"]);
        assert_eq!(map.get("loadingLogo"), Some(&Value::Null));
        assert_eq!(map["metatags"]["manifestIcons"], json!([]));
        assert_eq!(map["cameraBackgrounds"], json!([]));
        for bad in [
            json!({"group":"g","wamUrl":"./room.wam"}),
            json!({"group":"g","mapUrl":null}),
            json!({"group":"g","enableChat":null}),
        ] {
            assert!(map_answer(&bad).is_none());
        }
        let redirect = json!({"group":"g","wamUrl":"invalid","redirectUrl":"/correct","ignored":1});
        assert_eq!(map_answer(&redirect), Some(json!({"redirectUrl":"/correct"})));
        assert_eq!(map_answer(&json!({"redirectUrl":"","ignored":1})), Some(json!({"redirectUrl":""})));
    }

    fn fits_room_access(raw: &Value) -> bool {
        room_access_answer(raw).is_some()
    }

    #[test]
    fn room_access_errors_require_their_own_fields() {
        let mut error = json!({"status":"error","type":"unauthorized","code":"LOGIN","title":"Login",
            "subtitle":"","details":"","buttonTitle":null});
        assert!(fits_room_access(&error));
        error["buttonTitle"] = json!(false);
        assert!(!fits_room_access(&error));
        error["type"] = json!("redirect");
        assert!(!fits_room_access(&error));
        assert!(fits_room_access(&json!({"status":"error","type":"redirect","urlToRedirect":"/login"})));
        error["type"] = json!("unknown");
        assert!(!fits_room_access(&error));
        error["type"] = json!("error");
        error["status"] = json!("unknown");
        assert!(!fits_room_access(&error));
    }

    #[test]
    fn admin_records_reject_positional_fields_and_keep_invalid_values_private() {
        assert!(!fits::<RoomRedirect>(&json!(["/room"])));
        assert!(parse_list::<IceServer>("ice", json!([[null, null, ["stun:example.test"], null]])).is_err());
        let invalid = json!({"message":"ok","token":false});
        assert_eq!(parse::<OauthRefreshToken>("oauth", invalid).unwrap_err(), "Invalid answer from the admin to oauth");
    }

    #[test]
    fn real_answers_fit_and_broken_ones_do_not() {
        let access = json!({
            "status": "ok", "email": null, "userUuid": "u", "tags": ["admin"], "visitCardUrl": null,
            "isCharacterTexturesValid": true, "characterTextures": [{"id": "w1", "url": "https://w/1.png"}],
            "isCompanionTextureValid": true, "world": "acme", "userRoomToken": "t", "canEdit": true,
            "messages": [], "anotherFieldTheAdminAdded": 1,
        });
        assert!(fits_room_access(&access), "{:?}", serde_json::from_value::<RoomAccess>(access.clone()).err());
        let projected = room_access_answer(&access).unwrap();
        assert!(projected.get("anotherFieldTheAdminAdded").is_none());
        assert!(projected.get("applications").is_none());
        let error = json!({"status": "error", "type": "error", "code": "USER_BANNED", "title": "Banned",
            "subtitle": "", "details": "You were banned", "image": ""});
        assert!(fits_room_access(&error) && fits::<ErrorApiData>(&error));
        assert!(!fits::<RoomAccess>(&json!({"status": "ok"})));
        let rooms: Vec<ShortMapDescriptionListItem> =
            parse_list("sameWorld", json!([{"name": null, "roomUrl": "http://r", "description": "d"}])).unwrap();
        assert_eq!((rooms[0].name.as_deref(), rooms[0].room_url.as_str()), (None, "http://r"));
        assert!(parse::<LivekitCredentials>("livekit", json!({"livekitHost": "h"})).is_err());
        // The world's own WebRTC threshold: a positive integer, null or absent (the server's applies).
        let livekit = |max: Value| {
            let mut v = json!({"livekitHost": "h", "livekitApiKey": "k", "livekitApiSecret": "s"});
            if !max.is_null() {
                v["maxUsersForWebrtc"] = max;
            }
            parse::<LivekitCredentials>("livekit", v).map(|c| c.max_users_for_webrtc.map(std::num::NonZeroU64::get))
        };
        assert_eq!(livekit(json!(1)), Ok(Some(1)));
        assert_eq!(livekit(Value::Null), Ok(None));
        assert!(livekit(json!(0)).is_err() && livekit(json!(2.5)).is_err());
        let null =
            json!({"livekitHost": "h", "livekitApiKey": "k", "livekitApiSecret": "s", "maxUsersForWebrtc": null});
        assert!(parse::<LivekitCredentials>("livekit", null).is_ok_and(|c| c.max_users_for_webrtc.is_none()));
        assert!(fits::<RoomRedirect>(&json!({"redirectUrl": "/x"})));
        // email and visitCardUrl may be null, not absent (z.string().nullable()).
        let minimal = json!({"status": "ok", "email": null, "visitCardUrl": null, "userUuid": "uuid-a", "tags": ["member"],
            "isCharacterTexturesValid": true, "characterTextures": [], "isCompanionTextureValid": true,
            "world": "acme", "userRoomToken": "", "canEdit": false});
        assert!(fits_room_access(&minimal));
        for key in
            ["userRoomToken", "chatID", "canRecord", "analyticsEventsEnabled", "applications", "canEdit", "username"]
        {
            let mut answer = minimal.clone();
            answer[key] = Value::Null;
            assert_eq!(fits_room_access(&answer), matches!(key, "canEdit" | "username" | "applications"), "{key}");
        }
        let mut app = minimal.clone();
        app["applications"] = Value::Null;
        assert_eq!(room_access_answer(&app).unwrap().get("applications"), Some(&Value::Null));
        for key in ["script", "doc", "image", "description", "regexUrl", "targetUrl", "policy"] {
            app["applications"] = json!([{"name":"Youtube",(key):null}]);
            assert!(!fits_room_access(&app), "{key}");
        }
        let mut absent = minimal;
        absent.as_object_mut().unwrap().remove("visitCardUrl");
        assert!(!fits::<RoomAccess>(&absent));
        assert!(fits::<MapDetailsData>(
            &json!({"group": null, "bypassApp": true, "onboardingUrl": "https://x/o.json"})
        ));
        assert!(fits::<MapDetailsData>(&json!({"group": "g", "bypassPwa": false, "onboardingUrl": null})));
    }
}
