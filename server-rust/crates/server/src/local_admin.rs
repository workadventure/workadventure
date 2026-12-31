//! The OSS mode, when ADMIN_API_URL is empty (the pusher's LocalAdmin, LocalWokaService, IceServersService).
//! The SaaS admin API will be a second implementation of the same calls.

use std::collections::HashMap;
use std::sync::LazyLock;

use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha1::Sha1;
use wa_core::user::Texture;
use wa_proto::messages as pb;

use crate::admin_types::{
    MapDetailsDataRecordingButtonState as RecordingButton, RoomAccessVariant0ApplicationsItem as Application,
};
use crate::config::Config;

#[derive(Debug, Clone, Default)]
pub struct LocalAdminRoomMetadata(HashMap<String, Value>);

impl LocalAdminRoomMetadata {
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.trim().is_empty() {
            return Ok(Self::default());
        }
        let root: Value =
            serde_json::from_str(raw).map_err(|_| "LOCAL_ADMIN_ROOM_METADATA: expected valid JSON".to_owned())?;
        let rooms = root
            .as_object()
            .ok_or_else(|| "LOCAL_ADMIN_ROOM_METADATA: expected an object keyed by room path".to_owned())?;
        let mut parsed = HashMap::with_capacity(rooms.len());
        for (path, metadata) in rooms {
            if !path.starts_with('/') || path.contains('?') || path.contains('#') {
                return Err(
                    "LOCAL_ADMIN_ROOM_METADATA: room paths must begin with '/' and omit query or fragment".into()
                );
            }
            if !metadata.is_object() {
                return Err("LOCAL_ADMIN_ROOM_METADATA: each room value must be a metadata object".into());
            }
            let key = Self::room_key(path);
            if let Some(previous) = parsed.insert(key, metadata.clone())
                && previous != *metadata
            {
                return Err("LOCAL_ADMIN_ROOM_METADATA: conflicting overrides for the same room path".into());
            }
        }
        Ok(Self(parsed))
    }

    fn room_key(path: &str) -> String {
        // Only storage files share aliases. Keep the deployment prefix and external URLs distinct.
        if let Some(file) = storage_room(path)
            && let Some(key) = crate::map_storage::local_storage_key(file)
        {
            let prefix = &path[..path.len() - file.len()];
            return format!("{prefix}{}", crate::map_storage::encode_path(&key));
        }
        path.to_owned()
    }

    pub fn get(&self, path: &str) -> Option<&Value> {
        if self.is_empty() {
            return None;
        }
        self.0.get(&Self::room_key(path))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub static WOKA_JSON: &str = include_str!(concat!(env!("WA_PUSHER_DATA_DIR"), "/woka.json"));
pub static COMPANIONS_JSON: &str = include_str!(concat!(env!("WA_PUSHER_DATA_DIR"), "/companions.json"));

static WOKA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(WOKA_JSON).expect("woka.json is valid"));
static COMPANIONS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(COMPANIONS_JSON).expect("companions.json is valid"));

pub(crate) const WOKA_PARTS: [&str; 7] = ["woka", "body", "eyes", "hair", "clothes", "hat", "accessory"];

pub(crate) fn woka_catalog() -> &'static Value {
    &WOKA
}

fn texture(t: &Value) -> Option<Texture> {
    Some(Texture { id: t["id"].as_str()?.to_owned(), url: t["url"].as_str()?.to_owned() })
}

/// LocalWokaService.fetchWokaDetails: `None` if an id is unknown or repeated. The order follows the parts
/// and collections of woka.json, not the request.
pub fn resolve_textures(ids: &[String]) -> Option<Vec<Texture>> {
    let mut wanted: Vec<&String> = Vec::new();
    for id in ids {
        if !wanted.contains(&id) {
            wanted.push(id);
        }
    }
    let mut found = Vec::new();
    for part in WOKA_PARTS {
        for collection in WOKA[part]["collections"].as_array().into_iter().flatten() {
            let textures = collection["textures"].as_array();
            wanted.retain(|id| {
                match textures.into_iter().flatten().find(|t| t["id"].as_str() == Some(id.as_str())).and_then(texture) {
                    Some(t) => {
                        found.push(t);
                        false
                    }
                    None => true,
                }
            });
        }
    }
    (found.len() == ids.len()).then_some(found)
}

pub fn resolve_companion(id: &str) -> Option<Texture> {
    COMPANIONS
        .as_array()?
        .iter()
        .flat_map(|c| c["textures"].as_array().into_iter().flatten())
        .find(|t| t["id"].as_str() == Some(id))
        .and_then(texture)
}

/// The world of a room in OSS mode: the origin of its URL.
pub fn world_of(room_url: &str) -> Option<String> {
    let url = reqwest::Url::parse(room_url).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

// Storage validates the original path segments before any URL normalization.
fn path_of(url: &str) -> &str {
    let base = url.split(['?', '#']).next().unwrap_or("");
    let rest = if base.starts_with('/') { base } else { base.split_once("://").map_or(base, |(_, r)| r) };
    rest.find('/').map_or("/", |i| &rest[i..])
}

fn storage_room(path: &str) -> Option<&str> {
    // A /~/ segment inside an external map's path belongs to that map's URL.
    let (prefix, rest) = path.split_once("/~/")?;
    (!rest.is_empty() && !prefix.split('/').any(|part| part == "_")).then_some(rest)
}

// Encode the URL path without normalizing dot segments or escaping existing percent sequences.
fn encode_room_path(path: &str) -> percent_encoding::PercentEncode<'_> {
    use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
    const PATH: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>').add(b'`').add(b'{').add(b'}');
    utf8_percent_encode(path, PATH)
}

fn room_redirect(play_uri: &str, path: &str) -> Value {
    // The relative form of playUri has no origin to return to the browser.
    let origin = world_of(play_uri);
    let mut target = reqwest::Url::parse(origin.as_deref().unwrap_or("https://play.invalid")).expect("valid origin");
    target.set_path(path);
    let suffix = play_uri.find(['?', '#']).map_or("", |index| &play_uri[index..]);
    // A relative redirect must never become a network-path reference.
    let location =
        if origin.is_some() { target.to_string() } else { format!("/{}", target.path().trim_start_matches('/')) };
    json!({"redirectUrl": format!("{location}{suffix}")})
}

fn config_env<'a>(config: &'a Config, key: &str) -> Option<&'a str> {
    config.raw.get(key).map(String::as_str).filter(|v| !v.is_empty())
}

fn config_opt_flag(config: &Config, key: &str) -> Option<bool> {
    match config_env(config, key) {
        Some("true" | "1") => Some(true),
        Some("false" | "0") => Some(false),
        _ => None,
    }
}

fn config_flag(config: &Config, key: &str, default: bool) -> bool {
    config_opt_flag(config, key).unwrap_or(default)
}

/// The map-storage path of a room's WAM file (`/~/maps/a.wam` -> `maps/a.wam`), for a map-storage room.
pub fn wam_path(room_url: &str) -> Option<String> {
    crate::map_storage::local_wam_key(storage_room(path_of(room_url))?)
}

/// A direct Room API call does not follow the browser's TMJ-to-WAM redirect.
pub(crate) fn tmj_path(config: &Config, room_url: &str) -> Option<String> {
    let path = storage_room(path_of(room_url))?;
    if !path.ends_with(".tmj") {
        return None;
    }
    let key = crate::map_storage::local_storage_key(path)?;
    if config.use_domain_name_in_path {
        let tenant = crate::map_storage::world_folder(config, &storage_base(config, room_url));
        if tenant.is_empty() {
            return None;
        }
        return Some(format!("{tenant}{key}"));
    }
    config.public_map_storage_url.as_ref().map(|_| key)
}

/// Room discovery also supports WAMs served under aliases such as lobby.json.
pub(crate) fn is_storage_room(room_url: &str) -> bool {
    storage_room(path_of(room_url)).and_then(crate::map_storage::local_storage_key).is_some()
}

pub fn can_edit(config: &Config, room_url: &str, identifier: &str, tags: &[String]) -> bool {
    let editable_map = storage_room(path_of(room_url)).is_some();
    let env = |k: &str| config.raw.get(k).map(String::as_str).unwrap_or("");
    let enabled = matches!(env("ENABLE_MAP_EDITOR"), "true" | "1");
    let allow_all = !matches!(env("MAP_EDITOR_ALLOW_ALL_USERS"), "false" | "0");
    let allowed_users = env("MAP_EDITOR_ALLOWED_USERS").split(',').any(|u| !u.is_empty() && u == identifier);
    let tagged = tags.iter().any(|t| t == "admin" || t == "editor");
    editable_map && enabled && (allow_all || allowed_users || tagged)
}

fn recording_button(config: &Config) -> RecordingButton {
    let storage = ["ENDPOINT", "BUCKET", "ACCESS_KEY", "SECRET_KEY", "REGION"]
        .iter()
        .all(|k| config.raw.get(&format!("LIVEKIT_RECORDING_S3_{k}")).is_some_and(|v| !v.is_empty()));
    if !storage {
        RecordingButton::Hidden
    } else if config.recording_webhook_url.is_none() || crate::livekit::Livekit::from_config(config).is_none() {
        // Keep the recording library available even when new sessions cannot start.
        RecordingButton::Disabled
    } else {
        RecordingButton::Enabled
    }
}

pub fn can_record(config: &Config, is_logged: bool) -> bool {
    is_logged && recording_button(config) == RecordingButton::Enabled
}

/// Without a storage override, the browser resolves files at the play origin.
/// Never derive a tenant directory from an unconfigured client-provided origin.
pub(crate) fn storage_base(config: &Config, play_uri: &str) -> String {
    if config.public_map_storage_url.is_some() {
        return config.public_map_storage_base().to_owned();
    }
    world_of(play_uri)
        .filter(|origin| {
            !config.use_domain_name_in_path
                || config_env(config, "PLAY_URL").and_then(world_of).as_ref() == Some(origin)
        })
        .unwrap_or_default()
}

pub fn map_details(config: &Config, play_uri: &str) -> Value {
    let mut details = match build_base_details(config, play_uri) {
        Ok(details) => details,
        Err(early) => return early,
    };
    apply_metadata_override(config, play_uri, &mut details);
    Value::Object(details)
}

fn build_base_details(config: &Config, play_uri: &str) -> Result<serde_json::Map<String, Value>, Value> {
    let env = |k: &str| config_env(config, k).map(str::to_owned);
    let flag = |k: &str, default: bool| config_flag(config, k, default);
    let path = path_of(play_uri);
    if path == "/" {
        return Err(room_redirect(play_uri, &config.start_room_url));
    }
    let (map_url, wam_url, group) = if let Some(rest) = storage_room(path) {
        if let Some(stem) = path.strip_suffix(".tmj") {
            return Err(room_redirect(play_uri, &format!("{stem}.wam")));
        }
        let base = storage_base(config, play_uri);
        (None, Some(format!("{base}/{}", encode_room_path(rest))), json!("default"))
    } else if let Some((instance, rest)) = path.split_once("/_/").and_then(|(_, route)| route.split_once('/'))
        && !instance.is_empty()
        && !rest.is_empty()
    {
        let scheme = reqwest::Url::parse(play_uri).map_or_else(|_| "http".to_owned(), |url| url.scheme().to_owned());
        (Some(format!("{scheme}://{}", encode_room_path(rest))), None, Value::Null)
    } else {
        return Err(json!({
            "status": "error", "type": "error", "code": "UNSUPPORTED_URL_FORMAT",
            "title": "Unsupported URL format", "details": format!("Unsupported path: {path}"), "subtitle": "",
        }));
    };
    let matrix =
        ["MATRIX_PUBLIC_URI", "MATRIX_API_URI", "MATRIX_ADMIN_USER", "MATRIX_DOMAIN"].iter().all(|k| env(k).is_some())
            && (env("MATRIX_ADMIN_PASSWORD").is_some() || env("MATRIX_ADMIN_ACCESS_TOKEN").is_some());
    let mut details = serde_json::Map::new();
    if let Some(m) = map_url {
        details.insert("mapUrl".into(), m.into());
    }
    if let Some(w) = wam_url {
        details.insert("wamUrl".into(), w.into());
    }
    let wam = details.contains_key("wamUrl");
    let rest = json!({
        "canEdit": wam && flag("ENABLE_MAP_EDITOR", false),
        "authenticationMandatory": config.disable_anonymous,
        "contactPage": null,
        "group": group,
        "opidLogoutRedirectUrl": null,
        "opidUsernamePolicy": config.woka_name_policy(),
        "loadingLogo": null, "loginSceneLogo": null, "errorSceneLogo": null,
        "showPoweredBy": true,
        "loadingCowebsiteLogo": null,
        "enableChat": flag("ENABLE_CHAT", true),
        "enableChatUpload": flag("ENABLE_CHAT_UPLOAD", true),
        "enableChatOnlineList": flag("ENABLE_CHAT_ONLINE_LIST", true),
        "enableChatDisconnectedList": flag("ENABLE_CHAT_DISCONNECTED_LIST", true),
        "enableSay": flag("ENABLE_SAY", true),
        "enableIssueReport": flag("ENABLE_ISSUE_REPORT", true),
        "enableMatrixChat": matrix,
        "defaultWokaName": env("DEFAULT_WOKA_NAME"),
        "defaultWokaTexture": env("DEFAULT_WOKA_TEXTURE"),
        "skipCameraPage": flag("SKIP_CAMERA_PAGE", false),
        "defaultCameraPrivacySettings": flag("DEFAULT_CAMERA_PRIVACY_SETTINGS", false),
        "defaultMicrophonePrivacySettings": flag("DEFAULT_MICROPHONE_PRIVACY_SETTINGS", true),
        "bypassApp": config.bypass_app,
        "provideDefaultWokaName": env("PROVIDE_DEFAULT_WOKA_NAME"),
        "provideDefaultWokaTexture": env("PROVIDE_DEFAULT_WOKA_TEXTURE"),
        "recording": { "buttonState": recording_button(config), "disabledReason": null },
        "onboardingUrl": config.onboarding_url,
    });
    for (k, v) in rest.as_object().expect("object literal") {
        // JSON.stringify drops undefined values.
        if !(v.is_null()
            && matches!(
                k.as_str(),
                "defaultWokaName"
                    | "defaultWokaTexture"
                    | "provideDefaultWokaName"
                    | "provideDefaultWokaTexture"
                    | "onboardingUrl"
            ))
        {
            details.insert(k.clone(), v.clone());
        }
    }
    Ok(details)
}

fn apply_metadata_override(config: &Config, play_uri: &str, details: &mut serde_json::Map<String, Value>) {
    let enable_tutorial = config_flag(config, "ENABLE_TUTORIAL", true);
    let metadata_path = path_of(play_uri);
    let mut metadata = serde_json::Map::from_iter([("enableTutorial".into(), enable_tutorial.into())]);
    if let Some(overrides) = config.local_admin_room_metadata.get(metadata_path).and_then(Value::as_object) {
        for (key, value) in overrides {
            metadata.insert(key.clone(), value.clone());
        }
    }
    details.insert("metadata".into(), Value::Object(metadata));
}

/// The third-party applications the editor offers (LocalAdmin.fetchMemberDataByUuid), from the *_ENABLED
/// variables, in the same order.
pub(crate) fn application_definitions(config: &Config) -> impl Iterator<Item = Application> {
    [
        (
            "KLAXOON_ENABLED",
            "Klaxoon",
            "https://klaxoon.com",
            Some("https://static.klaxoon.com/favicon.ico"),
            "Klaxoon (Brainstorming, Quiz, Survey)",
        ),
        (
            "YOUTUBE_ENABLED",
            "Youtube",
            "https://youtube.com",
            Some("https://www.youtube.com/favicon.ico"),
            "Youtube (Video sharing)",
        ),
        (
            "GOOGLE_DRIVE_ENABLED",
            "Google Drive",
            "https://drive.google.com",
            None,
            "Google Drive (Docs, Sheets, Slides)",
        ),
        ("GOOGLE_DOCS_ENABLED", "Google Docs", "https://docs.google.com", None, "Google Docs (Word Processor)"),
        ("GOOGLE_SHEETS_ENABLED", "Google Sheets", "https://sheets.google.com", None, "Google Sheets (Spreadsheet)"),
        ("GOOGLE_SLIDES_ENABLED", "Google Slides", "https://slides.google.com", None, "Google Slides (Presentation)"),
        ("ERASER_ENABLED", "Eraser", "https://workadventu.re", None, "Eraser (White board)"),
        ("EXCALIDRAW_ENABLED", "Excalidraw", "https://excalidraw.com", None, "Excalidraw (White board)"),
        ("CARDS_ENABLED", "Cards", "https://workadventu.re", None, "Cards (learning tool)"),
        ("TLDRAW_ENABLED", "tldraw", "https://tldraw.com", None, "tldraw (White board)"),
    ]
    .into_iter()
    .filter(|(flag, ..)| config_flag(config, flag, false))
    .map(|(_, name, doc, image, description)| Application {
        name: name.into(),
        doc: Some(doc.into()),
        image: image.map(Into::into),
        description: Some(description.into()),
        enabled: true,
        default: true,
        force_new_tab: false,
        allow_api: false,
        policy: None,
        regex_url: None,
        script: None,
        target_url: None,
    })
}

pub fn applications(config: &Config) -> Vec<pb::ApplicationMessage> {
    application_definitions(config)
        .map(|app| pb::ApplicationMessage {
            name: app.name,
            doc: app.doc,
            image: app.image,
            description: app.description,
            enabled: Some(app.enabled),
            default: Some(app.default),
            force_new_tab: Some(app.force_new_tab),
            allow_api: Some(app.allow_api),
            policy: app.policy,
            regex_url: app.regex_url,
            script: app.script,
            target_url: app.target_url,
            image_logo: None,
        })
        .collect()
}

/// IceServersService + WebRTCCredentialsService (coturn `use-auth-secret`).
pub fn ice_servers(config: &Config, user_id: i32) -> Vec<pb::IceServer> {
    let env = |k: &str| config.raw.get(k).filter(|v| !v.is_empty()).cloned();
    let urls = |v: String| v.split(',').map(|u| u.trim().to_owned()).collect();
    let mut servers = Vec::new();
    if let Some(stun) = env("STUN_SERVER") {
        servers.push(pb::IceServer { urls: urls(stun), ..pb::IceServer::default() });
    }
    if let Some(turn) = env("TURN_SERVER") {
        let (username, credential) = match env("TURN_STATIC_AUTH_SECRET") {
            Some(secret) => {
                let expiry =
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
                        + 24 * 3600;
                let username = format!("{expiry}:{user_id}");
                let mut mac = Hmac::<Sha1>::new_from_slice(secret.as_bytes()).expect("any key length");
                mac.update(username.as_bytes());
                let credential = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
                (Some(username), Some(credential))
            }
            None => (env("TURN_USER"), env("TURN_PASSWORD")),
        };
        servers.push(pb::IceServer {
            urls: urls(turn),
            username,
            credential,
            credential_type: Some("password".into()),
        });
    }
    servers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Env;

    fn config(pairs: &[(&str, &str)]) -> Config {
        let mut vars: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        vars.push(("SECRET_KEY".into(), "s".into()));
        Config::load(Env::new(vars.into_iter().collect())).unwrap()
    }

    #[test]
    fn storage_rooms_decode_each_segment_once_and_share_the_physical_file() {
        assert_eq!(
            wam_path("https://play.test/~/maps//./caf%C3%A9%20%2520.wam?x=1").as_deref(),
            Some("maps/café %20.wam")
        );
        for invalid in ["%2e%2e/a.wam", "a%2Fb.wam", "a%5Cb.wam", "a.tmj"] {
            assert_eq!(wam_path(&format!("https://play.test/~/maps/{invalid}")), None);
        }
    }

    #[test]
    fn textures_resolve_in_woka_json_order_and_reject_unknown_or_repeated_ids() {
        let t = resolve_textures(&["male1".into()]).unwrap();
        assert_eq!(t[0].id, "male1");
        assert!(t[0].url.starts_with("resources/"));
        assert!(resolve_textures(&["nope".into()]).is_none());
        assert!(resolve_textures(&["male1".into(), "male1".into()]).is_none());
        assert_eq!(resolve_textures(&[]), Some(vec![]));
        assert!(resolve_companion("dog1").is_some());
    }

    #[test]
    fn map_urls_follow_the_local_admin_rules() {
        let play = "https://play.test:8443/~/maps/Caf%C3%A9%20Hall.wam?mode=test#start";
        assert_eq!(map_details(&config(&[]), play)["wamUrl"], "https://play.test:8443/maps/Caf%C3%A9%20Hall.wam");
        assert!(storage_base(&config(&[("USE_DOMAIN_NAME_IN_PATH", "true")]), play).is_empty());
        let tenant = config(&[("USE_DOMAIN_NAME_IN_PATH", "true"), ("PLAY_URL", "https://play.test:8443/app/")]);
        assert_eq!(tmj_path(&tenant, "https://play.test:8443/~/map.tmj").as_deref(), Some("play.test/map.tmj"));
        assert_eq!(tmj_path(&tenant, "https://other.test:8443/~/map.tmj"), None);
        let prefixed = config(&[("PUBLIC_MAP_STORAGE_URL", "https://maps.test/public maps/?version=2#fragment")]);
        assert_eq!(map_details(&prefixed, "/~/room.wam")["wamUrl"], "https://maps.test/public%20maps/room.wam");
        let c = config(&[("PUBLIC_MAP_STORAGE_URL", "http://map-storage.localhost")]);
        for name in ["Café Hall", "Caf%C3%A9%20Hall"] {
            let stored = map_details(&c, &format!("https://play.test/~/{name}.wam?entry=start"));
            assert_eq!(stored["wamUrl"], "http://map-storage.localhost/Caf%C3%A9%20Hall.wam");
            let relative = map_details(&c, &format!("/~/{name}.wam"));
            assert_eq!(relative["wamUrl"], stored["wamUrl"]);
            let external = map_details(&c, &format!("https://play.test/_/global/maps.test/{name}.tmj#door"));
            assert_eq!(external["mapUrl"], "https://maps.test/Caf%C3%A9%20Hall.tmj");
        }
        let d = map_details(&c, "http://play.localhost/_/global/maps.localhost/tests/E2E/empty.json?x=1");
        assert_eq!(d["mapUrl"], "http://maps.localhost/tests/E2E/empty.json");
        let nested = "https://play.test/_/global/maps.test/~/outside.wam";
        let external = map_details(&c, nested);
        assert_eq!(external["mapUrl"], "https://maps.test/~/outside.wam");
        assert!(external["group"].is_null());
        assert!(!is_storage_room(nested));
        assert_eq!(wam_path(nested), None);
        assert!(is_storage_room("https://play.test/base/~/maps/_/local.wam"));
        assert_eq!(d["opidUsernamePolicy"], "user_input");
        assert!(d.get("wamUrl").is_none());
        assert_eq!(
            map_details(&c, "http://play.localhost/~/maps/a.wam")["wamUrl"],
            "http://map-storage.localhost/maps/a.wam"
        );
        assert_eq!(
            map_details(&c, "http://play.localhost/")["redirectUrl"],
            "http://play.localhost/_/global/maps.workadventu.re/starter/map.json"
        );
        assert_eq!(map_details(&c, "http://play.localhost/@/org/world/room")["code"], "UNSUPPORTED_URL_FORMAT");
        assert_eq!(world_of("http://play.localhost/_/global/x.json").as_deref(), Some("http://play.localhost"));
        assert!(d.get("metatags").is_none(), "LocalAdmin must not emit default metatags");
        assert!(d.get("onboardingUrl").is_none());
        assert_eq!(d["bypassApp"], false);
    }

    #[test]
    fn map_details_reflects_bypass_app_onboarding_url_and_matrix_access_token() {
        let legacy = config(&[("BYPASS_PWA", "true")]);
        let d_legacy = map_details(&legacy, "http://play.localhost/_/global/maps.test/m.json");
        assert_eq!(d_legacy["bypassApp"], true);
        assert!(d_legacy.get("bypassPwa").is_none());

        let override_cfg = config(&[
            ("BYPASS_PWA", "true"),
            ("BYPASS_APP", "false"),
            ("ONBOARDING_URL", "https://cdn.test/onboarding.json"),
            ("MATRIX_PUBLIC_URI", "https://matrix.test"),
            ("MATRIX_API_URI", "http://synapse.test"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_ADMIN_ACCESS_TOKEN", "secret-token"),
            ("MATRIX_DOMAIN", "matrix.test"),
        ]);
        let d = map_details(&override_cfg, "http://play.localhost/_/global/maps.test/m.json");
        assert_eq!(d["bypassApp"], false);
        assert_eq!(d["onboardingUrl"], "https://cdn.test/onboarding.json");
        assert_eq!(d["enableMatrixChat"], true);
    }

    #[test]
    fn conflicting_storage_aliases_cannot_silently_replace_metadata() {
        let overrides = r#"{"/~/Main Hall.wam":{"x":1},"/~/Main%20Hall.wam":{"x":2}}"#;
        assert!(LocalAdminRoomMetadata::parse(overrides).unwrap_err().contains("conflicting"));
        let external = r#"{"/_/global/maps.test/a+b.wam":{"x":1},"/_/global/maps.test/a%2Bb.wam":{"x":2}}"#;
        let metadata = LocalAdminRoomMetadata::parse(external).unwrap();
        assert_eq!(metadata.get("/_/global/maps.test/a+b.wam"), Some(&json!({"x":1})));
        assert_eq!(metadata.get("/_/global/maps.test/a%2Bb.wam"), Some(&json!({"x":2})));
    }

    #[test]
    fn local_room_metadata_is_a_shallow_path_keyed_override() {
        let config = config(&[
            ("ENABLE_TUTORIAL", "true"),
            (
                "LOCAL_ADMIN_ROOM_METADATA",
                r#"{"/_/global/maps.test/room.json":{"enableTutorial":false,"custom":{"nested":[1,true]}}}"#,
            ),
        ]);
        let matched = map_details(&config, "https://play.test/_/global/maps.test/room.json?token=ignored#fragment");
        assert_eq!(
            matched["metadata"],
            json!({
                "enableTutorial": false,
                "custom": {"nested": [1, true]}
            })
        );

        let unmatched = map_details(&config, "https://play.test/_/global/maps.test/other.json");
        assert_eq!(unmatched["metadata"], json!({"enableTutorial": true}));
    }

    #[test]
    fn turn_credentials_use_the_static_secret() {
        let c = config(&[
            ("STUN_SERVER", "stun:a:1, stun:b:2"),
            ("TURN_SERVER", "turn:t:3"),
            ("TURN_STATIC_AUTH_SECRET", "k"),
        ]);
        let s = ice_servers(&c, 42);
        assert_eq!(s[0].urls, vec!["stun:a:1", "stun:b:2"]);
        assert_eq!(s[0].username, None);
        assert!(s[1].username.as_deref().unwrap().ends_with(":42"));
        assert_eq!(s[1].credential_type.as_deref(), Some("password"));
    }
}
