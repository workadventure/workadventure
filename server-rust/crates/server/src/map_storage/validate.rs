//! Authenticated validation of public Tiled maps, grouped by MapValidator section.
use std::time::Duration;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use reqwest::Url;
use serde_json::{Value, json};

use super::validation_error;
use crate::{AppState, embed::PUBLIC_HTTP, room_map::is_local};

const MAP_RULES: &str = "https://workadventu.re/map-building/wa-maps.md#workadventure-maps-rules";

fn invalid(error: Value) -> Response {
    (StatusCode::BAD_REQUEST, axum::Json(json!({"ok": false, "error": error}))).into_response()
}

pub(super) async fn handle(request: Request) -> Response {
    let mut urls = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
        .filter(|(k, _)| k == "mapUrl")
        .map(|(_, v)| v);
    let Some(raw) = urls.next() else {
        return (StatusCode::BAD_REQUEST, r#"For field "mapUrl": Required"#).into_response();
    };
    if urls.next().is_some() {
        return (StatusCode::BAD_REQUEST, r#"For field "mapUrl": Expected string, received array"#).into_response();
    }
    if raw.is_empty() {
        return (StatusCode::BAD_REQUEST, r#"For field "mapUrl": String must contain at least 1 character(s)"#)
            .into_response();
    }
    let Ok(url) = Url::parse(&raw) else {
        return invalid(validation_error("map", "Invalid map URL.", ""));
    };
    tokio::time::timeout(Duration::from_secs(30), validate(url))
        .await
        .unwrap_or_else(|_| invalid(validation_error("map", "Map validation timed out.", "")))
}

fn is_web_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https") && url.username().is_empty() && url.password().is_none()
}

async fn validate(url: Url) -> Response {
    if !is_web_url(&url) {
        return invalid(validation_error("map", "Invalid map URL.", ""));
    }
    if is_local(url.as_str()).await {
        return invalid(
            json!({"map": [{"type": "warning", "message":"Unable to validate map: Cannot access local URL.",
            "details": format!(r#"URL for map "{url}" targets a local map"#)}]}),
        );
    }
    let Some(bytes) = crate::room_map::fetch(&PUBLIC_HTTP, &url).await else {
        return invalid(validation_error("map", "Unable to load the map.", ""));
    };
    let Ok(map) = serde_json::from_slice::<Value>(&bytes) else {
        return invalid(validation_error("map", "The provided map is not in a valid JSON format.", ""));
    };
    let errors = inspect(&map, &url).await;
    if errors == json!({}) { axum::Json(json!({"ok": true})).into_response() } else { invalid(errors) }
}

async fn exists(base: &Url, path: &str) -> bool {
    let Ok(url) = base.join(path) else { return false };
    is_web_url(&url)
        && !is_local(url.as_str()).await
        && PUBLIC_HTTP.head(url).timeout(Duration::from_secs(10)).send().await.is_ok_and(|r| r.status().is_success())
}

/// Match the browser's group/name paths without cloning the tile data.
fn collect_layers<'a>(parent: &'a Value, prefix: &str, layers: &mut Vec<(String, &'a Value)>) {
    for layer in parent["layers"].as_array().into_iter().flatten() {
        let name = format!("{prefix}{}", layer["name"].as_str().unwrap_or_default());
        if layer["type"] == "group" {
            collect_layers(layer, &format!("{name}/"), layers);
        } else {
            layers.push((name, layer));
        }
    }
}

fn is_start(name: &str, layer: &Value) -> bool {
    layer["type"] == "tilelayer"
        && (name == "start"
            || name.ends_with("/start")
            || layer["properties"].as_array().into_iter().flatten().any(|property| {
                property["value"] == true
                    && property["name"]
                        .as_str()
                        .is_some_and(|key| key.eq_ignore_ascii_case("start") || key.eq_ignore_ascii_case("startLayer"))
            }))
}

async fn layer_properties(layer_name: &str, layer: &Value, url: &Url, issues: &mut Vec<Value>) {
    for property in layer["properties"].as_array().into_iter().flatten() {
        let key = property["name"].as_str().unwrap_or_default();
        let link = match key {
            "exitUrl" | "exitInstance" | "exitSceneUrl" => "entry-exit#defining-exits",
            "openWebsite" => "special-zones#opening-a-website-when-walking-on-the-map",
            "playAudio" | "playAudioLoop" => "special-zones#playing-sounds",
            _ => continue,
        };
        let value = property["value"].as_str().unwrap_or_default();
        let message = if matches!(key, "exitInstance" | "exitSceneUrl" | "playAudioLoop") {
            let replacement = if key == "playAudioLoop" { "audioLoop" } else { "exitUrl" };
            format!(
                r#"The layer named "{layer_name}" has a property named "{key}". That property is no longer supported. The property named that you need to use is : "{replacement}"."#
            )
        } else if property["type"] != "string" {
            format!(
                r#"The layer named "{layer_name}" has a property "{key}" of a different type than "string". The property "{key}" should be of type "string"."#
            )
        } else if value.is_empty() {
            format!(r#"Property "{key}" of layer "{layer_name}" is empty."#)
        } else if key == "playAudio" && !exists(url, value).await {
            format!(r#"The layer named "{layer_name}" has a property "{key}" that has a wrong url: {value}"#)
        } else {
            continue;
        };
        issues.push(json!({"type":"warning","message":message,"details":"",
            "link":format!("https://workadventu.re/map-building/{link}")}));
    }
}

fn tile_properties(tileset: &Value, name: &str, issues: &mut Vec<Value>) {
    let mut disabled = Vec::new();
    let mut wrong_type = Vec::new();
    let mut unknown = Vec::new();
    for tile in tileset["tiles"].as_array().into_iter().flatten() {
        for property in tile["properties"].as_array().into_iter().flatten() {
            if property["name"] != "collides" {
                unknown.push(tile["id"].to_string());
            } else if property["type"] != "bool" {
                wrong_type.push(tile["id"].to_string());
            } else if property["value"] == false {
                disabled.push(tile["id"].to_string());
            }
        }
    }
    for (ids, reason) in [
        (disabled, r#"property "collides" set to false. This property will have no effect in the room."#),
        (
            wrong_type,
            r#"property "collides" of a different type than "bool". The property "collides" should be of type bool."#,
        ),
        (unknown, "unknown property name."),
    ] {
        if !ids.is_empty() {
            let message = format!("The tileset named {name} has tiles that have {reason}");
            let details = format!("The tiles concerned are : {}.", ids.join(", "));
            issues.push(json!({"type":"info","message":message,"details":details}));
        }
    }
}

pub(super) fn structure(map: &Value) -> Option<Value> {
    if map["infinite"] == true {
        return Some(validation_error("map", "Infinite map size is not supported. Please use a fixed map size.", ""));
    }
    super::tiled::errors(map)
        .map(|details| validation_error("map", "Your map file contains an invalid JSON structure.", &details))
}

pub(super) fn json_extension_error(bytes: &[u8]) -> Option<Value> {
    let map = serde_json::from_slice::<Value>(bytes).ok()?;
    super::tiled::errors(&map)
        .is_none()
        .then(|| validation_error("map", r#"Invalid file extension. Maps should end with the ".tmj" extension."#, ""))
}

pub(super) fn parse_map(bytes: &[u8]) -> Result<Value, Value> {
    let map = serde_json::from_slice(bytes)
        .map_err(|_| validation_error("map", "The provided map is not in a valid JSON format.", ""))?;
    if let Some(error) = structure(&map) {
        return Err(error);
    }
    Ok(map)
}

/// Resolve relative tileset URLs inside the upload's tenant. Absolute URLs go through
/// the same public-only client as the validation endpoint.
async fn stored_image(state: &AppState, map_path: &str, image: &str) -> bool {
    if let Ok(url) = Url::parse(image) {
        return exists(&url, "").await;
    }
    let (tenant, path) = if state.config.use_domain_name_in_path {
        let Some((domain, relative)) = map_path.split_once('/') else {
            return false;
        };
        (format!("{domain}/"), relative)
    } else {
        (String::new(), map_path)
    };
    let mut base = Url::parse("https://storage.invalid/").expect("valid static base URL");
    // The incoming TMJ path is already decoded. Escape it before resolving the image URL
    // so a literal percent escape in a directory name survives the subsequent decode.
    base.set_path(&format!("{}/{}", state.config.map_storage_prefix, super::encode_path(path)));
    let Ok(url) = base.join(image) else { return false };
    if url.origin() != base.origin() {
        return false;
    }
    // Match proxyFiles: a raw plus is a space, while %2B names a literal plus.
    let Some(prefix) = super::files::decode(&state.config.map_storage_prefix) else { return false };
    let Some(relative) = super::storage_key(&prefix, "", &url.path().replace('+', " ")) else {
        return false;
    };
    if !state.storage.allows_asset_name(&relative) || super::files::is_private_path(&relative) {
        return false;
    }
    let key = format!("{tenant}{relative}");
    let Some(full) = state.storage.path(&key) else {
        return false;
    };
    match &state.storage.objects {
        Some(objects) => objects.exists(&key).await,
        None => tokio::fs::metadata(full).await.is_ok_and(|m| m.is_file()),
    }
}

pub(super) async fn stored_map(state: &AppState, path: &str, map: &Value) -> Value {
    let mut available = std::collections::HashSet::new();
    for image in map["tilesets"].as_array().into_iter().flatten().filter_map(|tile| tile["image"].as_str()) {
        if stored_image(state, path, image).await {
            available.insert(image);
        }
    }
    rules(map, false, |image| available.contains(image))
}

async fn inspect(map: &Value, url: &Url) -> Value {
    if let Some(error) = structure(map) {
        return error;
    }
    let mut available = std::collections::HashSet::new();
    for image in map["tilesets"].as_array().into_iter().flatten().filter_map(|tile| tile["image"].as_str()) {
        if exists(url, image).await {
            available.insert(image);
        }
    }
    let mut errors = rules(map, true, |image| available.contains(image));
    let mut issues = Vec::new();
    let mut layers = Vec::new();
    collect_layers(map, "", &mut layers);
    if !layers.iter().any(|(name, layer)| is_start(name, layer)) {
        issues.push(json!({"type":"warning","message":r#"Could not find a layer whose name is "start"."#,
            "details":r#"WorkAdventure uses this "start" layer as a starting position for incoming players. Without a "start" layer, players will appear in the middle of the map."#,
            "link":"https://workadventu.re/map-building/entry-exit#defining-a-default-entry-point"}));
    }
    for (name, layer) in layers {
        layer_properties(&name, layer, url, &mut issues).await;
    }
    if !issues.is_empty() {
        if let Some(list) = errors["layers"].as_array_mut() {
            list.extend(issues);
        } else {
            errors["layers"] = Value::Array(issues);
        }
    }
    errors
}

/// MapValidator reports warnings for the validation endpoint and only errors for writes.
pub(super) fn rules(map: &Value, diagnostics: bool, has_image: impl Fn(&str) -> bool) -> Value {
    let mut errors = json!({});
    let mut root = Vec::new();
    if map["orientation"] != "orthogonal" {
        root.push(json!({"type":"error","message":"The orientation of your map must be orthogonal.","details":""}));
    }
    if diagnostics && (map["tileheight"].as_f64() != Some(32.0) || map["tilewidth"].as_f64() != Some(32.0)) {
        let size = |key: &str| map[key].as_f64().map_or_else(|| "undefined".to_owned(), |n| n.to_string());
        let details = format!(
            "Your tiles are {}x{} pixels wide, but characters in WorkAdventure are 32x32 pixels. The characters will appear larger or smaller than your tiles. We recommend using tiles of 32x32 pixels.",
            size("tileheight"),
            size("tilewidth")
        );
        root.push(json!({"type":"warning","message":"The tiles on your map are not the same size as the characters.","details":details}));
    }
    if !root.is_empty() {
        errors["map"] = Value::Array(root);
    }
    let layers = map["layers"].as_array().unwrap();
    let mut issues = Vec::new();
    if !layers.iter().any(|l| l["name"] == "floorLayer" && l["type"] == "objectgroup") {
        issues.push(
            json!({"type":"error","message":r#"Your map must have a layer named "floorLayer" of type "Object Layer"."#,
            "details":"","link":MAP_RULES}),
        );
    }
    if !issues.is_empty() {
        errors["layers"] = Value::Array(issues);
    }
    if let Some(property) = map["properties"].as_array().into_iter().flatten().find(|p| p["name"] == "entities") {
        let issues: Vec<_> = match property["value"].as_array() {
            Some(entities) => entities
                .iter()
                .enumerate()
                .filter_map(|(i, entity)| wa_core::wam_properties::check_tiled_entity_at(entity, i).err())
                .collect(),
            None => vec![String::new()],
        };
        if !issues.is_empty() {
            errors["entities"] = json!([{"type":"error","message":"Your map file contains invalid entities.","details":issues.join("\n")}]);
        }
    }
    let mut external = Vec::new();
    let mut tilesets = Vec::new();
    for tile in map["tilesets"].as_array().unwrap() {
        // The schema tries embedded tilesets first and discards unknown exporter metadata.
        let Some(name) = tile["name"].as_str() else {
            if let Some(source) = tile["source"].as_str() {
                external.push(source);
            }
            continue;
        };
        if let Some(image) = tile["image"].as_str() {
            if !has_image(image) {
                let message = format!(r#"Image of the tileset "{name}": "{image}" is not loadable."#);
                tilesets.push(json!({"type":"error","message":message,"details":"","link":""}));
            }
            if diagnostics {
                tile_properties(tile, name, &mut tilesets);
            }
        } else {
            let message =
                format!(r#"The tileset "{name}" is a collection of images. Collection of images are not supported."#);
            tilesets.push(json!({"type":"error","message":message,"details":""}));
        }
    }
    if !external.is_empty() {
        let details = format!(r#"We detected the following tileset(s): "{}"."#, external.join(r#"", ""#));
        tilesets.push(json!({"type":"error","message":"Tilesets in TSX/TSJ format are not supported. You must embed the tilesets in the map directly.","details":details,"link":MAP_RULES}));
    }
    if !tilesets.is_empty() {
        errors["tilesets"] = Value::Array(tilesets);
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_property_information_is_grouped_by_reason() {
        let tileset = json!({"tiles":[
            {"id":2,"properties":[{"name":"collides","type":"bool","value":false}]},
            {"id":5,"properties":[{"name":"collides","type":"string"}]},
            {"id":7,"properties":[{"name":"custom"}]},
            {"id":8,"properties":[{"name":"collides","type":"bool","value":true}]}
        ]});
        let mut issues = Vec::new();
        tile_properties(&tileset, "ground", &mut issues);
        assert_eq!(issues.len(), 3);
        assert_eq!(issues[0]["type"], "info");
        assert_eq!(issues[0]["details"], "The tiles concerned are : 2.");
        assert_eq!(issues[1]["details"], "The tiles concerned are : 5.");
        assert_eq!(issues[2]["details"], "The tiles concerned are : 7.");
    }

    #[tokio::test]
    async fn local_map_urls_are_rejected_before_fetching() {
        let response = validate(Url::parse("http://localhost/map.tmj").unwrap()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), 2048).await.unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["map"][0]["type"], "warning");
    }

    #[tokio::test]
    async fn an_unreachable_map_is_a_validation_error() {
        let response = validate(Url::parse("https://maps.invalid/map.tmj").unwrap()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), 2048).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"ok": false, "error": {"map": [{"type": "error", "message": "Unable to load the map.", "details": ""}]}})
        );
    }

    #[tokio::test]
    async fn grouped_start_layers_and_decimal_tile_sizes_match_the_browser() {
        let url = Url::parse("https://maps.invalid/scene.tmj").unwrap();
        let mut map = json!({"type":"map","tiledversion":"1.10","orientation":"orthogonal",
        "tilewidth":32.0,"tileheight":32.0,"tilesets":[], "layers":[
            {"name":"group","type":"group","opacity":1,"visible":true,"layers":[
                {"name":"start","type":"tilelayer","width":1,"height":1,"data":[1],"id":1,"opacity":1,"visible":true}
            ]},
            {"name":"floorLayer","type":"objectgroup","objects":[],"opacity":1,"visible":true}
        ]});
        assert_eq!(inspect(&map, &url).await, json!({}));
        map["tilewidth"] = json!(31.5);
        let start = &mut map["layers"][0]["layers"][0];
        start["name"] = json!("entry");
        start["properties"] = json!([
            {"name":"startLayer","type":"bool","value":true},
            {"name":"exitUrl","type":"string"},
            {"name":"playAudio","type":"string","value":""}
        ]);
        let errors = inspect(&map, &url).await;
        assert!(errors["map"][0]["details"].as_str().unwrap().contains("32x31.5"));
        let warnings = errors["layers"].as_array().unwrap();
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0]["message"], r#"Property "exitUrl" of layer "group/entry" is empty."#);
        assert_eq!(warnings[1]["message"], r#"Property "playAudio" of layer "group/entry" is empty."#);
    }

    #[test]
    fn embedded_tilesets_take_precedence_over_exporter_source_metadata() {
        let map = json!({"type":"map","tiledversion":"1.10","orientation":"orthogonal",
            "layers":[{"name":"floorLayer","type":"objectgroup","objects":[],"opacity":1,"visible":true}],
            "tilesets":[{"name":"floor","firstgid":1,"image":"floor.png","source":"original.tsj"}]});
        assert!(structure(&map).is_none());
        assert_eq!(rules(&map, false, |name| name == "floor.png"), json!({}));
        assert!(rules(&map, false, |_| false)["tilesets"][0]["message"].as_str().unwrap().contains("floor.png"));
    }

    #[tokio::test]
    async fn validates_map_layers_and_tilesets_by_section() {
        let url = Url::parse("https://maps.invalid/scene.tmj").unwrap();
        let mut map = json!({"type":"map","tiledversion":"1.10","orientation":"orthogonal",
            "tilewidth":32,"tileheight":32,"layers":[{"name":"start","type":"tilelayer","width":1,"height":1,"data":[1],"id":1,"opacity":1,"visible":true},
            {"name":"floorLayer","type":"objectgroup","objects":[],"opacity":1,"visible":true}],"tilesets":[]});
        assert_eq!(inspect(&map, &url).await, json!({}));
        map["layers"][0]["properties"] = json!([{"name":"exitUrl","type":"string","value":""}]);
        map["properties"] = json!([{"name":"entities","type":"string","value":"invalid"}]);
        let errors = inspect(&map, &url).await;
        assert_eq!(errors["layers"][0]["type"], "warning");
        assert_eq!(errors["entities"][0]["type"], "error");
        map["orientation"] = json!("isometric");
        map["layers"] = json!([]);
        map["tilesets"] = json!([{"source":"tiles.tsj","firstgid":1}]);
        let errors = inspect(&map, &url).await;
        assert_eq!(errors["map"][0]["type"], "error");
        assert_eq!(errors["layers"][0]["type"], "error");
        assert_eq!(errors["layers"][1]["type"], "warning");
        assert_eq!(errors["tilesets"][0]["details"], r#"We detected the following tileset(s): "tiles.tsj"."#);
    }
}
