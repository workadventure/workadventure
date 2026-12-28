use std::time::Duration;

use axum::http::{StatusCode, header};
use parking_lot::RwLock;

use crate::AppState;
use crate::config::Config;
use crate::mustache::Template;

pub struct FrontAssets {
    pub(super) template: RwLock<Option<Template>>,
    /// The front's apiVersionHash: API_VERSION_HASH, or else the one of the first template served.
    api_version: RwLock<Option<String>>,
}

impl FrontAssets {
    pub fn new(config: &Config) -> Self {
        Self {
            template: RwLock::new(None),
            api_version: RwLock::new(config.raw.get("API_VERSION_HASH").filter(|v| !v.is_empty()).cloned()),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.template.read().is_some()
    }

    pub fn api_version(&self) -> Option<String> {
        self.api_version.read().clone()
    }
}

/// `./assets/...` and the dev `/src/`, `/@vite/` paths point to the front's public URL.
pub(super) fn rewrite_asset_urls(html: &str, assets_url: &str) -> String {
    // The manifest embeds the room URL as a query parameter. Keep social links and page metadata unencoded.
    let mut out = html
        .replace("/manifest.json?url={{ url }}", "/manifest.json?url={{ manifestRoomUrl }}")
        .replace("/manifest.json?url={{url}}", "/manifest.json?url={{ manifestRoomUrl }}");
    for ws in [' ', '\n', '\t', '\r'] {
        for attr in ["src", "href"] {
            out = out.replace(&format!("{ws}{attr}=\"./assets/"), &format!("{ws}{attr}=\"{assets_url}/assets/"));
            for dev in ["src/", "@vite/"] {
                out = out.replace(&format!("{ws}{attr}=\"/{dev}"), &format!("{ws}{attr}=\"{assets_url}/{dev}"));
            }
        }
    }
    out
}

fn api_version_of(html: &str) -> Option<&str> {
    let i = html.find(r#"name="wa-api-version" content=""#)? + r#"name="wa-api-version" content=""#.len();
    let end = html[i..].find('"')?;
    Some(&html[i..i + end])
}

/// Keeps the template up to date. Runs for the life of the process.
pub async fn poll_template(state: AppState) {
    let Some(internal) = state.config.assets_internal_url.clone() else {
        tracing::warn!("ASSETS_URL is not set: no front container to serve the page from");
        return;
    };
    // Without ASSETS_URL (ASSETS_INTERNAL_URL only), the assets stay on this origin and go through the proxy.
    let public = state.config.assets_url.clone().unwrap_or_default();
    let client = reqwest::Client::new();
    let mut etag: Option<String> = None;
    loop {
        let mut req = client.get(format!("{internal}/index.html")).timeout(Duration::from_secs(10));
        if let Some(e) = &etag {
            req = req.header(header::IF_NONE_MATCH, e);
        }
        match req.send().await {
            Ok(r) if r.status() == StatusCode::NOT_MODIFIED => {}
            Ok(r) if r.status().is_success() => {
                let new_etag = r.headers().get(header::ETAG).and_then(|v| v.to_str().ok()).map(str::to_owned);
                if let Ok(html) = r.text().await {
                    let version = api_version_of(&html).map(str::to_owned);
                    let expected = state.front.api_version();
                    if expected.is_some() && version.is_some() && expected != version {
                        tracing::error!(?expected, ?version, "ignoring a front template of another API version");
                    } else {
                        match Template::parse(&rewrite_asset_urls(&html, &public)) {
                            Ok(t) => {
                                *state.front.template.write() = Some(t);
                                if expected.is_none() && version.is_some() {
                                    *state.front.api_version.write() = version;
                                }
                                etag = new_etag;
                            }
                            Err(e) => tracing::error!(?e, "invalid front template"),
                        }
                    }
                }
            }
            Ok(r) => tracing::warn!(status = %r.status(), "could not load the front template"),
            Err(e) => tracing::warn!(error = %e, "could not reach the front container"),
        }
        let every = if state.front.is_ready() { 30 } else { 2 };
        tokio::time::sleep(Duration::from_secs(every)).await;
    }
}
