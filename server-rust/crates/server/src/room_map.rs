//! The Tiled map of a room, read on the server as the back does (MapFetcher), for the variables it declares.
//! A map-storage room reads its TMJ from the storage; another room fetches its map URL, unless it is on a
//! private network (then, as on the back, no checks and no persistence, unless STORE_VARIABLES_FOR_LOCAL_MAPS).

use std::net::IpAddr;
use std::time::Duration;

use wa_core::variables::{self, VariableDef};
use wa_core::wam::Wam;

use crate::AppState;
use crate::local_admin;

const MAX_MAP: usize = 50 * 1024 * 1024;

const LOCAL_MAP: &str = "You are loading a local map. If you use the scripting API in this map, please be aware that server-side checks and variable persistence is disabled.";
const UNREACHABLE_MAP: &str = "Your map does not seem accessible from the WorkAdventure servers. Is it behind a firewall or a proxy? Your map should be accessible from the WorkAdventure servers. If you use the scripting API in this map, please be aware that server-side checks and variable persistence is disabled.";

/// The variable definitions, or None with the warning the users get (VariablesManager with a null map).
pub type Defs = Result<Vec<VariableDef>, &'static str>;

/// GameRoom.getMapDetails: the admin's MapDetailsData (A2, from the back: no user, no language), or the
/// LocalAdmin derivation of the URL.
pub async fn details(app: &AppState, room_url: &str) -> serde_json::Value {
    match &app.admin {
        Some(admin) => admin.map_details(room_url, None, None).await,
        None => local_admin::map_details(&app.config, room_url),
    }
}

/// The room's physical WAM path and the independent key for its room-lifetime lock.
pub fn map_ref(app: &AppState, room_url: &str, details: &serde_json::Value) -> Option<crate::map_storage::MapRef> {
    match details["wamUrl"].as_str() {
        Some(url) if app.admin.is_some() || app.config.use_domain_name_in_path => {
            let path = crate::map_storage::wam_key_of_url(&app.config, url)?;
            Some(crate::map_storage::MapRef { lock: crate::map_storage::MapLock::Path(path.clone()), path })
        }
        // Local-admin rooms share the physical path but not the exact room URL's lock.
        _ => {
            let path = local_admin::wam_path(room_url)?;
            Some(crate::map_storage::MapRef { path, lock: crate::map_storage::MapLock::Room(room_url.to_owned()) })
        }
    }
}

pub async fn variable_defs(app: &AppState, room_url: &str, wam: Option<(&str, &Wam)>) -> Defs {
    Ok(variables::from_tmj(&tmj(app, room_url, wam).await?))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MapSource {
    Storage(String),
    Remote(String),
}

pub(crate) fn source(
    config: &crate::config::Config,
    details: &serde_json::Value,
    wam: Option<(&str, &Wam)>,
) -> Option<MapSource> {
    match wam {
        Some((rel, wam)) => crate::map_storage::tiled_key(config, rel, details["wamUrl"].as_str(), wam.map_url()?)
            .map(MapSource::Storage),
        None => Some(MapSource::Remote(details["mapUrl"].as_str()?.to_owned())),
    }
}

/// The room's Tiled map: from the storage for a map-storage room (its WAM given), else from its map URL.
pub async fn tmj(app: &AppState, room_url: &str, wam: Option<(&str, &Wam)>) -> Result<serde_json::Value, &'static str> {
    let details = if wam.is_none() { Some(details(app, room_url).await) } else { None };
    let empty_details = serde_json::Value::Null;
    tmj_from_details(app, details.as_ref().unwrap_or(&empty_details), wam).await
}

pub(crate) async fn tmj_from_details(
    app: &AppState,
    details: &serde_json::Value,
    wam: Option<(&str, &Wam)>,
) -> Result<serde_json::Value, &'static str> {
    load_tmj(app, source(&app.config, details, wam).as_ref()).await
}

pub(crate) async fn load_tmj(app: &AppState, source: Option<&MapSource>) -> Result<serde_json::Value, &'static str> {
    let map = match source.ok_or(UNREACHABLE_MAP)? {
        MapSource::Storage(path) => app.storage.read(path).await.ok_or(UNREACHABLE_MAP)?,
        MapSource::Remote(url) => {
            if !app.config.store_variables_for_local_maps && is_local(url).await {
                return Err(LOCAL_MAP);
            }
            fetch(app, url).await.ok_or(UNREACHABLE_MAP)?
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
    let details = match map_details {
        Some(details) => details,
        None if app.admin.is_some() => return None,
        None => {
            local = local_admin::map_details(&app.config, room_url);
            &local
        }
    };
    if details["mapUrl"].is_string() {
        return tmj_from_details(app, details, None).await.ok();
    }
    details["wamUrl"].as_str()?;
    let path = map_ref(app, room_url, details)?.path;
    let wam = Wam::parse(&app.storage.read(&path).await?)?;
    tmj_from_details(app, details, Some((&path, &wam))).await.ok()
}

async fn fetch(app: &AppState, url: &str) -> Option<Vec<u8>> {
    let response = match app.http.get(url).timeout(Duration::from_secs(10)).send().await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(%url, error = %e, "could not fetch the map");
            return None;
        }
    };
    if !response.status().is_success() || response.content_length().is_some_and(|l| l as usize > MAX_MAP) {
        tracing::warn!(%url, status = %response.status(), "the map was refused or is too big");
        return None;
    }
    let bytes = match response.bytes().await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(%url, error = %e, "the map could not be read to the end");
            return None;
        }
    };
    (bytes.len() <= MAX_MAP).then(|| bytes.to_vec())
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

    #[test]
    fn stored_tiled_sources_resolve_encoded_urls_once_and_ignore_query_and_fragment() {
        let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
        let resolve = |reference| {
            let wam = Wam::fresh(reference, b"{}");
            source(&config, &serde_json::Value::Null, Some(("maps/100%20/sub/main.wam", &wam)))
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
            crate::map_storage::tiled_key(
                &config,
                "team.test/maps/main.wam",
                Some("https://team.test/storage/maps/main.wam"),
                reference,
            )
        };
        assert_eq!(resolve("https://team.test/storage/shared.tmj?v=4").as_deref(), Some("team.test/shared.tmj"));
        assert_eq!(resolve("../shared.tmj").as_deref(), Some("team.test/shared.tmj"));
        assert_eq!(resolve("/storage/shared.tmj").as_deref(), Some("team.test/shared.tmj"));
        assert_eq!(resolve("../../../other.test/a.tmj").as_deref(), Some("team.test/other.test/a.tmj"));
        for reference in ["https://other.test/a.tmj", "//other.test/a.tmj", "a%2Fb.tmj", "a%5Cb.tmj"] {
            assert_eq!(resolve(reference), None, "{reference}");
        }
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
