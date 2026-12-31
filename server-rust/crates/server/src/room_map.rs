//! The Tiled map of a room, read on the server as the back does (MapFetcher), for the variables it declares.
//! References inside the WAM's storage mount use storage. External references and standalone maps use HTTP.
//! Private addresses require STORE_VARIABLES_FOR_LOCAL_MAPS.

use std::net::IpAddr;
use std::time::Duration;

use wa_core::variables::{self, VariableDef};
use wa_core::wam::Wam;

use crate::AppState;
use crate::local_admin;

pub(crate) const MAX_MAP: usize = 50 * 1024 * 1024;

const LOCAL_MAP: &str = "You are loading a local map. If you use the scripting API in this map, please be aware that server-side checks and variable persistence is disabled.";
const UNREACHABLE_MAP: &str = "Your map does not seem accessible from the WorkAdventure servers. Is it behind a firewall or a proxy? Your map should be accessible from the WorkAdventure servers. If you use the scripting API in this map, please be aware that server-side checks and variable persistence is disabled.";

/// The variable definitions, or None with the warning the users get (VariablesManager with a null map).
pub type Defs = Result<Vec<VariableDef>, &'static str>;

/// GameRoom.getMapDetails: the admin's MapDetailsData (A2, from the back: no user, no language), or the
/// LocalAdmin derivation of the URL.
pub async fn details(app: &AppState, room_url: &str) -> serde_json::Value {
    match &app.admin {
        Some(admin) => admin.room_map_details(room_url).await,
        None => local_admin::map_details(&app.config, room_url),
    }
}

/// The room's physical WAM path and the independent key for its room-lifetime lock.
pub fn map_ref(app: &AppState, room_url: &str, details: &serde_json::Value) -> Option<crate::map_storage::MapRef> {
    let path = match details["wamUrl"].as_str() {
        Some(url) if app.admin.is_some() => {
            // Tenant storage keys include their host. A single-origin store has no
            // such namespace, so an external WAM cannot select a local file.
            if !app.config.use_domain_name_in_path && app.config.public_map_storage_url.is_some() {
                crate::map_storage::public_mount(&app.config, &reqwest::Url::parse(url).ok()?)?;
            }
            crate::map_storage::wam_key_of_url(&app.config, url)?
        }
        Some(url) if app.config.use_domain_name_in_path => {
            // Validate the original room path before URL parsing can erase encoded dot segments.
            let key = local_admin::wam_path(room_url)?;
            let tenant = crate::map_storage::domain_folder(reqwest::Url::parse(url).ok()?.host_str()?)?;
            format!("{tenant}{key}")
        }
        // Without a tenant's WAM URL, a local fallback could select an unscoped key.
        None if app.admin.is_some() || app.config.use_domain_name_in_path => return None,
        _ => local_admin::wam_path(room_url)?,
    };
    Some(crate::map_storage::MapRef { path, room_url: room_url.to_owned() })
}

/// Whether the room depends on a WAM that is missing or invalid. With a direct map URL, the room can still
/// read its variable declarations.
pub(crate) fn lacks_wam(details: &serde_json::Value, wam: Option<&Wam>) -> bool {
    details["wamUrl"].is_string()
        && details["mapUrl"].as_str().is_none_or(str::is_empty)
        && wam.is_none_or(|file| file.map_url().is_none_or(str::is_empty) || file.check().is_err())
}

/// A JSON document, collection or binary asset must never become editable just because
/// the room URL uses the storage route. Keep the legacy loader for canonical WAMs.
pub(crate) fn parse_wam(path: &str, bytes: &[u8]) -> Option<Wam> {
    if path.ends_with(".wam") { Wam::parse(bytes) } else { Wam::parse_checked(bytes).ok() }
}

/// An alias may have acknowledged an edit that has not reached disk or S3 yet.
pub(crate) async fn meeting_wam(
    storage: &crate::map_storage::Storage,
    path: &str,
) -> Result<Option<Wam>, &'static str> {
    let (generation, revision, bytes) = storage.read_versioned(path).await;
    if generation != storage.generation(path) || revision != storage.latest_revision(path) {
        return Err("Map changed during moderator lookup");
    }
    Ok(bytes.and_then(|data| parse_wam(path, &data)))
}

pub async fn variable_defs(app: &AppState, room_url: &str, wam: Option<(&str, &Wam)>) -> Defs {
    variables::from_tmj(&tmj(app, room_url, wam).await?)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MapSource {
    Storage(String),
    Remote(reqwest::Url),
}

pub(crate) fn source(
    app: &AppState,
    room_url: &str,
    details: &serde_json::Value,
    wam: Option<(&str, &Wam)>,
) -> Option<MapSource> {
    if let Some((rel, wam)) = wam {
        return stored_source(&app.config, rel, details["wamUrl"].as_str(), wam.map_url()?);
    }
    if app.admin.is_none()
        && let Some(key) = local_admin::tmj_path(&app.config, room_url)
    {
        return Some(MapSource::Storage(key));
    }
    remote_source(reqwest::Url::parse(details["mapUrl"].as_str()?).ok()?)
}

fn remote_source(mut url: reqwest::Url) -> Option<MapSource> {
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.set_fragment(None);
    Some(MapSource::Remote(url))
}

/// Resolve a stored WAM's mapUrl as a URL. The tenant directory is outside the URL root,
/// so even a root-relative reference or excess parent segments stay in the same tenant.
fn stored_source(
    config: &crate::config::Config,
    wam: &str,
    wam_url: Option<&str>,
    reference: &str,
) -> Option<MapSource> {
    let (tenant, path) = if config.use_domain_name_in_path {
        let (host, path) = wam.split_once('/')?;
        (crate::map_storage::domain_folder(host)?, path)
    } else {
        (String::new(), wam)
    };
    let wam_url = wam_url.and_then(|url| reqwest::Url::parse(url).ok());
    let mount = wam_url.as_ref().and_then(|url| crate::map_storage::public_mount(config, url));
    let mut base = match wam_url {
        Some(url) => url.join("/").ok()?,
        None => reqwest::Url::parse("https://storage.invalid/").ok()?,
    };
    let mounted = mount.is_some();
    let prefix = mount.or_else(|| crate::map_storage::url_prefix(config, &base))?;
    // The physical key is already decoded. Escape its segments before joining the raw reference.
    base.path_segments_mut().ok()?.extend(prefix.split('/').filter(|part| !part.is_empty())).extend(path.split('/'));
    let target = base.join(reference).ok()?;
    if target.origin() != base.origin() || (mounted && !crate::map_storage::within_mount(target.path(), &prefix)?) {
        return remote_source(target);
    }
    crate::map_storage::storage_key(&prefix, &tenant, target.path()).map(MapSource::Storage)
}

/// Load the room's Tiled map from its WAM reference or direct map URL.
pub async fn tmj(app: &AppState, room_url: &str, wam: Option<(&str, &Wam)>) -> Result<serde_json::Value, &'static str> {
    let details = if wam.is_none() { Some(details(app, room_url).await) } else { None };
    let empty_details = serde_json::Value::Null;
    tmj_from_details(app, room_url, details.as_ref().unwrap_or(&empty_details), wam).await
}

async fn tmj_from_details(
    app: &AppState,
    room_url: &str,
    details: &serde_json::Value,
    wam: Option<(&str, &Wam)>,
) -> Result<serde_json::Value, &'static str> {
    load_tmj(app, source(app, room_url, details, wam).as_ref()).await
}

pub(crate) async fn load_tmj(app: &AppState, source: Option<&MapSource>) -> Result<serde_json::Value, &'static str> {
    let map = match source.ok_or(UNREACHABLE_MAP)? {
        MapSource::Storage(path) => app.storage.read(path).await.ok_or(UNREACHABLE_MAP)?,
        MapSource::Remote(url) => {
            let http = if app.config.store_variables_for_local_maps {
                &app.http
            } else {
                if is_local(url.as_str()).await {
                    return Err(LOCAL_MAP);
                }
                &crate::embed::PUBLIC_HTTP
            };
            fetch(http, url).await.ok_or(UNREACHABLE_MAP)?
        }
    };
    serde_json::from_slice(&map).map_err(|_| UNREACHABLE_MAP)
}

/// MetaTagsBuilder for a bot (link previews): the map's `mapName` and `mapDescription`.
pub async fn tmj_of_page(
    app: &AppState,
    room_url: &str,
    map_details: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    // The page already fetched Admin details. A failed lookup must not fall back to another tenant.
    let local;
    let (room_url, details) = match map_details {
        Some(details) => (room_url, details),
        None if app.admin.is_some() => return None,
        None => {
            // Local navigation can redirect twice, from / to the start room and from .tmj to .wam.
            let mut target = room_url.to_owned();
            let mut details = local_admin::map_details(&app.config, &target);
            for _ in 0..2 {
                let Some(next) = details["redirectUrl"].as_str() else { break };
                if next == target {
                    return None;
                }
                target = next.to_owned();
                details = local_admin::map_details(&app.config, &target);
            }
            local = (target, details);
            (local.0.as_str(), &local.1)
        }
    };
    if details["mapUrl"].is_string() {
        return tmj_from_details(app, room_url, details, None).await.ok();
    }
    details["wamUrl"].as_str()?;
    let path = map_ref(app, room_url, details)?.path;
    let wam = parse_wam(&path, &app.storage.read_wam_bytes(&path).await?)?;
    tmj_from_details(app, room_url, details, Some((&path, &wam))).await.ok()
}

/// Use the same size limit for map validation and room loads, including chunked transfers.
pub(crate) async fn fetch(http: &reqwest::Client, url: &reqwest::Url) -> Option<Vec<u8>> {
    let response = match http.get(url.clone()).timeout(Duration::from_secs(10)).send().await {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(error = %error.without_url(), "could not fetch the map");
            return None;
        }
    };
    read_map(response, MAX_MAP).await
}

async fn read_map(mut response: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    if !response.status().is_success() || response.content_length().is_some_and(|len| len > limit as u64) {
        tracing::warn!(status = %response.status(), "the map was refused or is too big");
        return None;
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= limit - bytes.len() => bytes.extend_from_slice(&chunk),
            Ok(Some(_)) => {
                tracing::warn!("the streamed map is too big");
                return None;
            }
            Ok(None) => return Some(bytes),
            Err(error) => {
                tracing::warn!(error = %error.without_url(), "the map could not be read to the end");
                return None;
            }
        }
    }
}

/// MapFetcher.isLocalUrl: `localhost`, `*.localhost`, or a name with an address that is not public unicast.
pub(crate) async fn is_local(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else { return true };
    let Some(host) = parsed.host_str() else { return true };
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addresses: Vec<IpAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => match tokio::net::lookup_host((host, parsed.port_or_known_default().unwrap_or(80))).await {
            Ok(found) => found.map(|a| a.ip()).collect(),
            Err(_) => return false,
        },
    };
    addresses.into_iter().any(|ip| !is_public_unicast(ip))
}

/// ipaddr.js's "unicast" range.
pub(crate) fn is_public_unicast(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public_unicast(IpAddr::V4(v4)),
            None => {
                let first = v6.segments()[0];
                !(v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || (first & 0xfe00) == 0xfc00
                    || (first & 0xffc0) == 0xfe80
                    || first == 0x2001 && v6.segments()[1] == 0x0db8)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::config::{Config, Env};

    #[tokio::test]
    async fn local_wam_aliases_keep_the_configured_tenant_and_validate_the_original_path() {
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("USE_DOMAIN_NAME_IN_PATH".into(), "true".into()),
                ("PUBLIC_MAP_STORAGE_URL".into(), "https://team.test:8443/storage/".into()),
            ]
            .into(),
        ))
        .unwrap();
        let app = AppState::new(config);
        assert!(map_ref(&app, "https://play.test/~/lobby", &serde_json::Value::Null).is_none());
        let resolve = |path: &str| {
            let room = format!("https://play.test/~/{path}");
            map_ref(&app, &room, &local_admin::map_details(&app.config, &room)).map(|m| m.path)
        };
        assert_eq!(resolve("maps/Caf%C3%A9%20Hall.json?x=1").as_deref(), Some("team.test/maps/Café Hall.json"));
        assert_eq!(resolve("Room+1%2B.json").as_deref(), Some("team.test/Room 1+.json"));
        assert_eq!(resolve("Room+1%2B.wam").as_deref(), Some("team.test/Room+1+.wam"));
        assert_eq!(resolve("lobby").as_deref(), Some("team.test/lobby"));
        for path in ["maps/%2E%2E/lobby", "maps/a%2Fb.json", "private/files/a.json", "maps/a.tmj", "maps/"] {
            assert_eq!(resolve(path), None, "{path}");
        }
    }

    #[tokio::test]
    async fn stored_tiled_sources_resolve_encoded_urls_once_and_ignore_query_and_fragment() {
        let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
        let app = AppState::new(config);
        let resolve = |reference| {
            let wam = Wam::fresh(reference, b"{}");
            source(
                &app,
                "https://play.test/~/maps/room.wam",
                &serde_json::Value::Null,
                Some(("maps/100%20/sub/main.wam", &wam)),
            )
        };
        for (reference, key) in [
            ("../t.tmj", "maps/100%20/t.tmj"),
            ("./Team%20Room.tmj?v=2#start", "maps/100%20/sub/Team Room.tmj"),
            ("../a%2520b%23c.tmj", "maps/100%20/a%20b#c.tmj"),
            ("/shared/Team%20Room.tmj", "shared/Team Room.tmj"),
        ] {
            assert_eq!(resolve(reference), Some(MapSource::Storage(key.into())), "{reference}");
        }
    }

    #[test]
    fn public_storage_prefix_is_scoped_to_the_configured_origin_and_path_segments() {
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("USE_DOMAIN_NAME_IN_PATH".into(), "true".into()),
                ("PUBLIC_MAP_STORAGE_URL".into(), "https://team.test/my%20maps/".into()),
            ]
            .into(),
        ))
        .unwrap();
        let key = |url| crate::map_storage::wam_key_of_url(&config, url).unwrap();
        let url = "https://team.test/my%20maps/maps/main.wam";
        assert_eq!(stored_source(&config, &key(url), Some(url), "./a%2Fb.tmj"), None);
        for reference in ["/my%20maps2/a.tmj", "../../a.tmj?v=1#start"] {
            let mut expected = reqwest::Url::parse(url).unwrap().join(reference).unwrap();
            expected.set_fragment(None);
            assert_eq!(stored_source(&config, &key(url), Some(url), reference), Some(MapSource::Remote(expected)));
        }
        assert_eq!(key(url), "team.test/maps/main.wam");
        assert_eq!(key("https://team.test/my%20maps2/a.wam"), "team.test/my maps2/a.wam");
        assert_eq!(key("https://other.test/my%20maps/a.wam"), "other.test/my maps/a.wam");
        assert_eq!(key("https://team.test:8443/my%20maps/a.wam"), "team.test/my maps/a.wam");
        for reference in ["./a.tmj", "/my%20maps/maps/a.tmj", "https://team.test/my%20maps/maps/a.tmj"] {
            assert_eq!(
                stored_source(&config, &key(url), Some(url), reference),
                Some(MapSource::Storage("team.test/maps/a.tmj".into()))
            );
        }
    }

    #[test]
    fn tiled_urls_cannot_replace_the_tenant_directory() {
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("USE_DOMAIN_NAME_IN_PATH".into(), "true".into()),
                ("PATH_PREFIX".into(), "/storage".into()),
            ]
            .into(),
        ))
        .unwrap();
        let resolve = |reference| {
            stored_source(
                &config,
                "team.test/maps/main.wam",
                Some("https://team.test/storage/maps/main.wam"),
                reference,
            )
        };
        for reference in ["https://team.test/storage/shared.tmj?v=4", "../shared.tmj", "/storage/shared.tmj"] {
            assert_eq!(resolve(reference), Some(MapSource::Storage("team.test/shared.tmj".into())));
        }
        assert_eq!(resolve("../../../other.test/a.tmj"), Some(MapSource::Storage("team.test/other.test/a.tmj".into())));
        for reference in ["https://other.test/a.tmj?v=1", "//other.test/a.tmj?v=1#start"] {
            assert_eq!(resolve(reference), Some(MapSource::Remote("https://other.test/a.tmj?v=1".parse().unwrap())));
        }
        for reference in ["file:///a.tmj", "https://user@other.test/a.tmj", "a%2Fb.tmj", "a%5Cb.tmj"] {
            assert_eq!(resolve(reference), None, "{reference}");
        }
    }

    #[tokio::test]
    async fn streamed_maps_stop_at_the_limit_without_waiting_for_the_response_to_end() {
        use futures_util::{StreamExt, stream};
        let chunks = || stream::iter(["ab", "cd"].map(Ok::<_, std::io::Error>));
        let response = |body| axum::http::Response::new(body).into();
        assert_eq!(read_map(response(reqwest::Body::wrap_stream(chunks())), 4).await.unwrap(), b"abcd");
        let endless = reqwest::Body::wrap_stream(chunks().chain(stream::pending()));
        let result = tokio::time::timeout(Duration::from_secs(1), read_map(response(endless), 3)).await;
        assert_eq!(result.unwrap(), None);
    }

    #[tokio::test]
    async fn local_and_private_addresses_are_local_public_ones_are_not() {
        for url in [
            "http://localhost/map.json",
            "http://maps.workadventure.localhost/a.json",
            "http://10.1.2.3/a.json",
            "http://192.168.0.1/a.json",
            "http://127.0.0.1:8080/a.json",
            "http://100.64.0.1/a.json",
            "http://[::1]/a.json",
            "http://[fd00::1]/a.json",
        ] {
            assert!(is_local(url).await, "{url}");
        }
        assert!(!is_local("http://8.8.8.8/a.json").await);
        assert!(!is_local("http://[2a00:1450::1]/a.json").await);
    }
}
