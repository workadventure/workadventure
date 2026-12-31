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
    version_pinned: bool,
}

impl FrontAssets {
    pub fn new(config: &Config) -> Self {
        let version = config.raw.get("API_VERSION_HASH").filter(|v| !v.is_empty()).cloned();
        Self { template: RwLock::new(None), version_pinned: version.is_some(), api_version: RwLock::new(version) }
    }

    /// Update the ETag only when this template can replace the last working version.
    fn install_template(&self, html: &str, public: &str) -> bool {
        let version = api_version_of(html);
        let expected = self.api_version();
        if (self.version_pinned && version.is_none())
            || matches!((expected.as_deref(), version), (Some(a), Some(b)) if a != b)
        {
            tracing::error!("ignoring a front template with missing or incompatible API version");
            return false;
        }
        let template = match Template::parse(&rewrite_asset_urls(html, public)) {
            Ok(template) => template,
            Err(error) => {
                tracing::error!(?error, "invalid front template");
                return false;
            }
        };
        if expected.is_none()
            && let Some(version) = version
        {
            *self.api_version.write() = Some(version.to_owned());
        }
        *self.template.write() = Some(template);
        true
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
    let (_, rest) = html.split_once(r#"<meta name="wa-api-version" content=""#)?;
    Some(rest.split_once('"')?.0)
}

/// Keeps the template up to date. Runs for the life of the process.
pub async fn poll_template(state: AppState) {
    let Some(internal) = state.config.assets_internal_url.clone() else {
        if let Some(root) = &state.config.front_assets_directory {
            match tokio::fs::read_to_string(root.join("index.html")).await {
                Ok(html) => {
                    state.front.install_template(&html, "");
                }
                Err(error) => tracing::error!(%error, "could not load local front template"),
            }
        } else {
            tracing::error!(
                "no front configured, every page answers 503: set ASSETS_INTERNAL_URL, ASSETS_URL or FRONT_ASSETS_DIRECTORY"
            );
        }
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
                if let Ok(html) = r.text().await
                    && state.front.install_template(&html, &public)
                {
                    etag = new_etag;
                }
            }
            Ok(r) => tracing::warn!(status = %r.status(), "could not load the front template"),
            Err(e) => tracing::warn!(error = %e, "could not reach the front container"),
        }
        let every = if state.front.is_ready() { 30 } else { 2 };
        tokio::time::sleep(Duration::from_secs(every)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front(version: &str) -> FrontAssets {
        let vars = [("SECRET_KEY", "test"), ("API_VERSION_HASH", version)]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        FrontAssets::new(&Config::load(crate::config::Env::new(vars)).unwrap())
    }

    const BUILT: &str = r#"<head><meta name="wa-api-version" content="abc12345"></head>current"#;
    const OTHER: &str = r#"<head><meta name="wa-api-version" content="deadbeef"></head>other"#;

    #[test]
    fn pinned_front_requires_matching_metadata_and_keeps_the_last_good_template() {
        let front = front("abc12345");
        let invalid = [
            "<head></head>",
            r#"<meta name="wa-api-version" content="">"#,
            r#"<div name="wa-api-version" content="abc12345"></div>"#,
            OTHER,
        ];
        for html in invalid {
            assert!(!front.install_template(html, ""));
            assert!(!front.is_ready());
        }
        assert!(front.install_template(BUILT, ""));
        assert!(front.is_ready());
        for html in invalid {
            assert!(!front.install_template(html, ""));
            assert_eq!(front.template.read().as_ref().unwrap().render(&Default::default()), BUILT);
        }
        assert_eq!(front.api_version().as_deref(), Some("abc12345"));
    }

    #[test]
    fn unpinned_front_accepts_dev_templates_and_learns_the_first_built_version() {
        let front = front("");
        assert!(front.install_template("dev", ""));
        assert_eq!(front.api_version(), None);
        assert!(front.install_template(BUILT, ""));
        assert!(front.install_template("dev", ""));
        assert!(!front.install_template(OTHER, ""));
        assert_eq!(front.api_version().as_deref(), Some("abc12345"));
    }
}
