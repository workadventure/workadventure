use std::collections::HashMap;

use axum::extract::{RawQuery, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::AppState;
use crate::content_encoding::{Compression, send_document};
use crate::local_admin;
use crate::mustache::{Context, Template, Value as V};

use super::env::{default_meta, posthog_browser_context, string_palette};
use super::query_pairs;

fn host_origin(headers: &HeaderMap) -> String {
    let proto = crate::http::first_hop(headers, "x-forwarded-proto").unwrap_or("http");
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    format!("{proto}://{host}")
}

fn full_url(headers: &HeaderMap, uri: &axum::http::Uri) -> String {
    let path = uri.path_and_query().map_or("/", |p| p.as_str());
    format!("{}{path}", host_origin(headers))
}

pub(super) fn apply_map_preview(meta: &mut Value, map: &Value) {
    let property =
        |name: &str| map["properties"].as_array()?.iter().find(|property| property["name"] == name)?["value"].as_str();
    if let Some(name) = property("mapName") {
        meta["title"] = format!("WorkAdventure - {name}").into();
    }
    if let Some(description) = property("mapDescription") {
        meta["description"] = description.into();
    }
}

/// MetaTagsBuilder.getMeta: the admin's metatags (white label), else for a link preview the map's name and
/// description, else the defaults.
async fn meta_tags(state: &AppState, url: &str, map_details: Option<&Value>, user_agent: &str) -> Value {
    let mut meta = default_meta();
    let admin_meta = map_details.and_then(|details| details["metatags"].as_object());
    if let Some(tags) = admin_meta {
        for (key, value) in tags {
            if !value.is_null() {
                meta[key] = value.clone();
            }
        }
    }
    let user_agent = user_agent.to_lowercase();
    if admin_meta.is_none()
        && ["bot", "facebook", "preview"].iter().any(|bot| user_agent.contains(bot))
        && let Some(map) = crate::room_map::tmj_of_page(state, url, map_details).await
        && crate::map_storage::is_tiled_map(&map)
    {
        apply_map_preview(&mut meta, &map);
    }
    meta
}

async fn admin_details(state: &AppState, url: &str, headers: &HeaderMap) -> Option<Value> {
    let admin = state.admin.as_ref()?;
    let locale = headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
    Some(admin.map_details(url, None, locale).await)
}

fn localized_response(state: &AppState, body: impl IntoResponse) -> Response {
    let mut response = body.into_response();
    response.headers_mut().append(header::VARY, HeaderValue::from_static("User-Agent"));
    if state.admin.is_some() {
        response.headers_mut().append(header::VARY, HeaderValue::from_static("Accept-Language"));
    }
    response
}

/// `/manifest.json?url=`: the PWA manifest of that room, dressed like its page.
pub(super) async fn manifest(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    // FrontController validates a single string, without requiring a well-formed URL.
    let mut urls = form_urlencoded::parse(q.as_deref().unwrap_or_default().as_bytes()).filter(|(key, _)| key == "url");
    let Some((_, url)) = urls.next() else {
        return (StatusCode::BAD_REQUEST, axum::Json(json!(["Parameter url: Required"]))).into_response();
    };
    if urls.next().is_some() {
        return (StatusCode::BAD_REQUEST, axum::Json(json!(["Parameter url: Expected string, received array"])))
            .into_response();
    }
    let details = admin_details(&state, &url, &headers).await.filter(|d| d.get("group").is_some());
    let ua = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let meta = meta_tags(&state, &url, details.as_ref(), ua).await;
    // Keep the complete authority, including a non-default port. A // path would resolve as another host.
    let start_url = url
        .strip_prefix(&host_origin(&headers))
        .filter(|path| path.starts_with('/') && !path.starts_with("//") && !path.starts_with("/\\"))
        .unwrap_or(&url);
    let manifest = json!({
        "short_name": meta["title"], "name": meta["title"], "icons": meta["manifestIcons"],
        "start_url": start_url,
        "background_color": meta["themeColor"],
        "display_override": ["window-control-overlay", "minimal-ui"],
        "display": "standalone", "orientation": "portrait-primary", "scope": "/", "lang": "en",
        "theme_color": meta["themeColor"],
        "shortcuts": [{
            "name": meta["title"], "short_name": meta["title"], "description": meta["description"], "url": "/",
            "icons": [{"src": "/static/images/favicons/android-icon-192x192.png", "sizes": "192x192", "type": "image/png"}],
        }],
        "description": meta["description"], "screenshots": [],
        "related_applications": [{"platform": "web", "url": "https://workadventu.re"}, {"platform": "play", "url": "https://play.workadventu.re"}],
    });
    localized_response(
        &state,
        ([(header::CONTENT_TYPE, "application/manifest+json; charset=utf-8")], manifest.to_string()),
    )
}

/// `/server.json`: who this server is.
pub(super) async fn server_json() -> axum::Json<Value> {
    axum::Json(json!({"version": option_env!("WA_RELEASE_VERSION").unwrap_or("dev")}))
}

pub(super) async fn page(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let url = full_url(&parts.headers, &parts.uri);
    let auth_token = if parts.method == Method::POST {
        match crate::request_body::read(&parts.headers, body).await {
            Ok(data) => data["authToken"].as_str().map(str::to_owned),
            Err(response) => return response,
        }
    } else {
        None
    };
    let template = state.front.template.read().clone();
    let Some(template) = template else {
        return crate::observability::intentional_refusal((
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "2")],
            "WorkAdventure is starting, please retry in a few seconds.",
        ));
    };
    // MetaTagsBuilder with the admin (A2): it may send the browser elsewhere, and dresses the page (white label).
    let details = admin_details(&state, &url, &parts.headers).await;
    if let Some(to) = details.as_ref().and_then(|d| d["redirectUrl"].as_str()).filter(|to| !to.is_empty()) {
        return localized_response(&state, (StatusCode::FOUND, [(header::LOCATION, to.to_owned())]));
    }
    let query = query_pairs(parts.uri.query());
    let mut access_keys = query.iter().filter(|(name, _)| name == "access_key");
    if let (Some((_, key)), None) = (access_keys.next(), access_keys.next())
        && !key.is_empty()
    {
        let Some(autologin) = state.config.autologin_url.clone() else {
            return (StatusCode::BAD_REQUEST, "AUTOLOGIN_URL is not configured.").into_response();
        };
        let mut c = Context::new();
        c.insert("AUTOLOGIN_URL", V::Str(autologin));
        let html = Template::parse(include_str!("../redirect_to_admin.html")).expect("valid template").render(&c);
        return ([(header::CACHE_CONTROL, "no-cache"), (header::CONTENT_TYPE, "text/html; charset=utf-8")], html)
            .into_response();
    }
    let map_details = details.filter(|d| d.get("group").is_some());
    let user_agent = parts.headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let meta = meta_tags(&state, &url, map_details.as_ref(), user_agent).await;
    let mut ctx = Context::new();
    for key in ["title", "description", "author", "provider", "appName", "shortAppName", "themeColor", "cardImage"] {
        ctx.insert(key, V::Str(meta[key].as_str().unwrap_or_default().to_owned()));
    }
    let fav: Vec<HashMap<&'static str, String>> = meta["favIcons"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            ["rel", "sizes", "src"].into_iter().map(|k| (k, f[k].as_str().unwrap_or_default().to_owned())).collect()
        })
        .collect();
    let tile = fav.last().and_then(|f| f.get("src").cloned()).unwrap_or_default();
    ctx.insert("favIcons", V::List(fav));
    ctx.insert("msApplicationTileImage", V::Str(tile));
    insert_page_urls(&mut ctx, url);
    ctx.insert("script", V::Str(state.page_script.to_string()));
    let env = |k: &str| state.config.raw.get(k).cloned().unwrap_or_default();
    if auth_token.is_none()
        && !query.iter().any(|(k, _)| matches!(k.as_str(), "token" | "matrixLoginToken"))
        && query.iter().any(|(k, v)| k == "logrocket" && v == "true")
        && let Some(id) = state.config.raw.get("LOGROCKET_ID").filter(|s| !s.is_empty())
    {
        ctx.insert("logRocketId", V::Str(id.clone()));
        ctx.insert("userId", V::Str(uuid::Uuid::new_v4().to_string()));
    }
    ctx.insert("posthogApiKey", V::Str(env("POSTHOG_API_KEY")));
    ctx.insert("posthogUrl", V::Str(env("POSTHOG_URL")));
    ctx.insert("posthogReplayDisabled", V::Bool(!state.config.posthog_replay_enabled));
    ctx.insert("posthogReplaySampleRate", V::Number(state.config.posthog_replay_sample_rate));
    ctx.insert("posthogContext", V::Str(posthog_browser_context(&state.config)));
    ctx.insert("googleDrivePickerClientId", V::Str(env("GOOGLE_DRIVE_PICKER_CLIENT_ID")));
    let compression = if auth_token.as_deref().is_some_and(|token| !token.is_empty()) {
        Compression::Forbidden
    } else {
        Compression::Allowed
    };
    ctx.insert("authToken", V::Str(auth_token.unwrap_or_default()));
    ctx.insert(
        "assetsOrigin",
        V::Str(state.config.assets_url.as_deref().and_then(local_admin::world_of).unwrap_or_default()),
    );
    let palettes = [("primaryColor", "secondary"), ("backgroundColor", "contrast")]
        .map(|(field, prefix)| string_palette(map_details.as_ref().and_then(|d| d[field].as_str()), prefix));
    let css = if palettes.iter().any(|p| !p.is_empty()) {
        format!(
            "<style>\n\n        :root {{\n\n            {}\n{}\n            }}\n\n        </style>",
            palettes[0], palettes[1]
        )
    } else {
        String::new()
    };
    ctx.insert("cssVariablesOverride", V::Str(css));
    localized_response(&state, send_document(&parts.headers, template.render(&ctx), compression))
}

/// The page's address as shared (`url`) and without its query string or fragment (`canonicalUrl`): a room shared with
/// `utm_*` parameters is one page for a search engine.
pub(super) fn insert_page_urls(ctx: &mut Context, url: String) {
    let canonical = url.split(['?', '#']).next().unwrap_or_default().to_owned();
    ctx.insert("canonicalUrl", V::Str(canonical));
    let encoded = form_urlencoded::byte_serialize(url.as_bytes()).collect();
    ctx.insert("manifestRoomUrl", V::Str(encoded));
    ctx.insert("url", V::Str(url));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Env};

    #[tokio::test]
    async fn local_preview_follows_start_room_and_tmj_redirects() {
        let root = std::env::temp_dir().join(format!("wa-preview-{}", uuid::Uuid::new_v4()));
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("START_ROOM_URL".into(), "/~/maps/Main Hall.tmj".into()),
                ("STORAGE_DIRECTORY".into(), root.to_string_lossy().into_owned()),
            ]
            .into(),
        ))
        .unwrap();
        let app = AppState::new(config);
        let wam = wa_core::wam::Wam::fresh("hall.tmj", b"{}");
        app.storage.put_asset("maps/Main Hall.wam".into(), wam.to_json()).await.unwrap();
        let map = json!({"type":"map","layers":[],"tilesets":[],"tiledversion":"1.11.0",
            "properties":[{"name":"mapName","type":"string","value":"Main Hall"}]});
        app.storage.put_asset("maps/hall.tmj".into(), map.to_string().into_bytes()).await.unwrap();
        for room in [
            "https://play.test/~/maps/Main%20Hall.wam",
            "https://play.test/~/maps/Main%20Hall.tmj",
            "https://play.test/?entry=lobby",
        ] {
            assert_eq!(meta_tags(&app, room, None, "Slackbot").await["title"], "WorkAdventure - Main Hall", "{room}");
            assert_eq!(meta_tags(&app, room, None, "Mozilla").await["title"], default_meta()["title"]);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn page_and_manifest_only_publish_preview_metadata_from_valid_tiled_maps() {
        let root = std::env::temp_dir().join(format!("wa-preview-{}", uuid::Uuid::new_v4()));
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("STORAGE_DIRECTORY".into(), root.to_string_lossy().into_owned())]
                .into(),
        ))
        .unwrap();
        let app = AppState::new(config);
        *app.front.template.write() = Some(Template::parse("{{ title }}").unwrap());
        let wam = wa_core::wam::Wam::fresh("./office.tmj", b"{}");
        app.storage.put_asset("office.wam".into(), wam.to_json()).await.unwrap();
        let properties = json!([{"type":"string","name":"mapName","value":"Office"}]);
        for (map, expected) in [
            (json!({"properties":properties}), "WorkAdventure"),
            (
                json!({"type":"map","layers":[],"tilesets":[],"tiledversion":"1.11.0","properties":properties}),
                "WorkAdventure - Office",
            ),
        ] {
            app.storage.put_asset("office.tmj".into(), map.to_string().into_bytes()).await.unwrap();
            let request = Request::builder()
                .uri("/~/office.wam")
                .header(header::HOST, "play.test")
                .header(header::USER_AGENT, "Slackbot")
                .body(axum::body::Body::empty())
                .unwrap();
            let headers = request.headers().clone();
            let html = page(State(app.clone()), request).await;
            let manifest =
                manifest(State(app.clone()), headers, RawQuery(Some("url=http://play.test/~/office.wam".into()))).await;
            for response in [&html, &manifest] {
                assert_eq!(response.status(), StatusCode::OK);
                assert!(response.headers().get_all(header::VARY).iter().any(|v| v == "User-Agent"));
            }
            let title = axum::body::to_bytes(html.into_body(), 4096).await.unwrap();
            assert_eq!(title.as_ref(), expected.as_bytes());
            let body = axum::body::to_bytes(manifest.into_body(), 4096).await.unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["name"], expected);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn bot_preview_reuses_admin_details_and_resolves_tenant_wam_metadata() {
        let root = std::env::temp_dir().join(format!("wa-preview-{}", uuid::Uuid::new_v4()));
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("USE_DOMAIN_NAME_IN_PATH".into(), "true".into()),
                ("PATH_PREFIX".into(), "/storage".into()),
                ("STORAGE_DIRECTORY".into(), root.to_string_lossy().into_owned()),
            ]
            .into(),
        ))
        .unwrap();
        let mut app = AppState::new(config);
        app.admin = Some(crate::admin_api::AdminApi::with("http://127.0.0.1:1", "", json!({}), app.http.clone()));
        let details = json!({"group":"rooms", "wamUrl":"https://team.test/storage/office/Main%20Hall.wam"});
        let room = "https://play.test/@/team/office";
        let wam = wa_core::wam::Wam::fresh("../shared/Team%20Room.tmj?v=2#start", b"{}");
        let map = json!({"type":"map","layers":[],"tilesets":[],"tiledversion":"1.11.0","properties":[
            {"name":"mapName","type":"string","value":"Team Room"},
            {"name":"mapDescription","type":"string","value":"Meet here"}
        ]});
        app.storage.put_asset("team.test/office/Main Hall.wam".into(), wam.to_json()).await.unwrap();
        app.storage.put_asset("team.test/shared/Team Room.tmj".into(), map.to_string().into_bytes()).await.unwrap();
        let preview = meta_tags(&app, room, Some(&details), "Slackbot").await;
        assert_eq!(preview["title"], "WorkAdventure - Team Room");
        assert_eq!(preview["description"], "Meet here");
        let branded = json!({"metatags":{"title":"Admin title"}, "wamUrl":details["wamUrl"]});
        assert_eq!(meta_tags(&app, room, Some(&branded), "Slackbot").await["title"], "Admin title");
        assert_eq!(meta_tags(&app, room, Some(&details), "Mozilla").await["title"], default_meta()["title"]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
