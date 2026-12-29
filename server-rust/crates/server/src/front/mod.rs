//! What the browser asks before the WebSocket: the HTML page (FrontController), its assets (proxied to the
//! `front` container), the map details, the anonymous login and the woka lists.
//!
//! Read a local build once or poll the front container with its ETag every 2 s
//! until loaded, then every 30 s.

mod assets;
mod auth;
mod catalog;
mod env;
mod local;
mod meta;
mod proxy;

use axum::Router;
use axum::response::Redirect;
use axum::routing::{any, get, post};

use crate::AppState;

pub use assets::{FrontAssets, poll_template};
pub use env::{default_meta, front_env, script, string_palette};

pub fn query_pairs(raw: Option<&str>) -> Vec<(String, String)> {
    form_urlencoded::parse(raw.unwrap_or("").as_bytes()).map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
}

/// Express and the WebSocket query validator treat repeated scalar fields as arrays.
/// Read fields in schema order and report all errors before using the values.
pub(crate) struct ScalarQuery<'a> {
    pairs: &'a [(String, String)],
    errors: Vec<String>,
}

impl<'a> ScalarQuery<'a> {
    pub(crate) fn new(pairs: &'a [(String, String)]) -> Self {
        Self { pairs, errors: Vec::new() }
    }

    pub(crate) fn optional(&mut self, key: &str) -> Option<&'a str> {
        let mut values = self.pairs.iter().filter(|(name, _)| name == key);
        let (_, first) = values.next()?;
        if values.next().is_some() {
            self.errors.push(format!("Parameter {key}: Expected string, received array"));
        }
        Some(first)
    }

    pub(crate) fn optional_true(&mut self, key: &str) -> bool {
        let mut values = self.pairs.iter().filter(|(name, _)| name == key);
        let Some((_, value)) = values.next() else { return false };
        if value != "true" || values.next().is_some() {
            self.errors.push(format!(r#"Parameter {key}: Invalid literal value, expected "true""#));
            return false;
        }
        true
    }

    pub(crate) fn optional_bounded(&mut self, key: &str, max: usize) -> Option<&'a str> {
        let previous = self.errors.len();
        let value = self.optional(key)?;
        if self.errors.len() == previous && value.encode_utf16().count() > max {
            self.errors.push(format!("Parameter {key}: String must contain at most {max} character(s)"));
        }
        Some(value)
    }

    pub(crate) fn required(&mut self, key: &str) -> &'a str {
        self.optional(key).unwrap_or_else(|| {
            self.errors.push(format!("Parameter {key}: Required"));
            ""
        })
    }

    pub(crate) fn nonempty(&mut self, key: &str) -> &'a str {
        let previous = self.errors.len();
        let value = self.required(key);
        if value.is_empty() && self.errors.len() == previous {
            self.errors.push(format!("Parameter {key}: String must contain at least 1 character(s)"));
        }
        value
    }

    pub(crate) fn finish(self) -> Result<(), Vec<String>> {
        if self.errors.is_empty() { Ok(()) } else { Err(self.errors) }
    }
}

pub fn routes() -> Router<AppState> {
    let mut router = Router::new()
        .route("/", get(meta::page))
        .route("/login", get(meta::page))
        // Deprecated, still the page.
        .route("/jwt", get(meta::page))
        .route("/manifest.json", get(meta::manifest))
        .route("/server.json", get(meta::server_json))
        .route("/_/{*rest}", get(meta::page).post(meta::page))
        .route("/@/{*rest}", get(meta::page).post(meta::page))
        .route("/~/{*rest}", get(meta::page).post(meta::page))
        .route("/index.html", get(|| async { Redirect::to("/") }))
        .route("/map", get(auth::map))
        .route("/anonymLogin", post(auth::anonym_login))
        .route("/anonymLogin/", post(auth::anonym_login))
        .route("/me", get(auth::me))
        .route("/me/", get(auth::me))
        .route("/woka/list", get(catalog::woka_list))
        .route("/companion/list", get(catalog::companion_list))
        .route("/local-script", get(proxy::local_script));
    for prefix in ["/assets", "/static", "/resources", "/collections"] {
        router = router.route(&format!("{prefix}/{{*rest}}"), any(proxy::proxy));
    }
    // One service worker: the page's, which also handles notification clicks (576bcb9df6, 7dfe35f327).
    for file in ["/iframe_api.js", "/iframe_api.js.map", "/service-worker-prod.js"] {
        router = router.route(file, any(proxy::proxy));
    }
    router.fallback(local::serve)
}

#[cfg(test)]
mod tests {
    use axum::extract::RawQuery;
    use axum::http::{StatusCode, header};
    use serde_json::{Value, json};

    use super::*;
    use crate::config::{Config, Env};
    use crate::mustache::{Context, Template};
    use crate::url::host_of;

    #[test]
    fn the_canonical_link_drops_the_query_string() {
        // Master 0694ac8557.
        let tpl = Template::parse(r#"<link rel="canonical" href="{{{ canonicalUrl }}}"><meta content="{{{ url }}}">"#)
            .unwrap();
        let mut ctx = Context::new();
        meta::insert_page_urls(&mut ctx, "https://play.test/_/global/maps.test/a.json?utm_source=mail#x".to_owned());
        assert_eq!(
            tpl.render(&ctx),
            r#"<link rel="canonical" href="https://play.test/_/global/maps.test/a.json"><meta content="https://play.test/_/global/maps.test/a.json?utm_source=mail#x">"#
        );
    }

    async fn branded_server(
        admin: Router,
    ) -> (reqwest::Client, String, tokio::task::JoinHandle<()>, tokio::task::JoinHandle<()>) {
        let admin_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", admin_listener.local_addr().unwrap());
        let admin_task = tokio::spawn(async move { axum::serve(admin_listener, admin).await.unwrap() });

        let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
        let mut state = AppState::new(config);
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        state.admin =
            Some(crate::admin_api::AdminApi::with(&base, "test", json!({"api/domain/verify":"v1"}), client.clone()));
        *state.front.template.write() =
            Some(Template::parse("<title>{{ title }}</title>{{ description }}{{{ cssVariablesOverride }}}").unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });

        (client, server, task, admin_task)
    }

    #[tokio::test]
    async fn shared_room_paths_keep_each_domains_brand_and_logout_destination() {
        use axum::extract::Query;
        use std::collections::HashMap;

        const PATH: &str = "/@/shared/world/lobby";
        const TENANTS: [(&str, &str, &str); 2] =
            [("north.test", "North", "#224488"), ("south.test:8443", "South", "#884422")];
        let admin = Router::new()
            .route("/api/map", get(|Query(q): Query<HashMap<String, String>>| async move {
                let (_, title, color) = TENANTS.iter().find(|(host, _, _)| q["playUri"] == format!("https://{host}{PATH}")).unwrap();
                axum::Json(json!({"group":"shared","mapUrl":"https://maps.test/lobby.json","metatags":{"title":title,"themeColor":color}}))
            }))
            .route("/api/domain/verify", get(|Query(q): Query<HashMap<String, String>>| async move {
                if TENANTS.iter().any(|(host, _, _)| q["uri"] == format!("https://{host}{PATH}")) {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::FORBIDDEN
                }
            }));
        let (client, server, task, admin_task) = branded_server(admin).await;
        let request = |host: &str, path: &str| {
            client.get(format!("{server}{path}")).header(header::HOST, host).header("x-forwarded-proto", "https")
        };
        let token = crate::jwt::sign("test", &json!({"identifier": "u", "exp": 1}));
        let logout = |host: &str, room: &str| request(host, "/logout").query(&[("playUri", room), ("token", &token)]);
        for (host, title, color) in TENANTS {
            let room = format!("https://{host}{PATH}");
            let page = request(host, PATH).send().await.unwrap().text().await.unwrap();
            assert!(page.starts_with(&format!("<title>{title}</title>")));
            let manifest: Value =
                request(host, "/manifest.json").query(&[("url", &room)]).send().await.unwrap().json().await.unwrap();
            assert_eq!(manifest["name"], title);
            assert_eq!(manifest["theme_color"], color);
            assert_eq!(manifest["start_url"], PATH);
            let response = logout(host, &room).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::FOUND);
            assert_eq!(response.headers()[header::LOCATION], room);
        }
        let denied = logout("north.test", &format!("https://other.test{PATH}")).send().await.unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        assert!(!denied.headers().contains_key(header::LOCATION));
        task.abort();
        admin_task.abort();
    }

    #[tokio::test]
    async fn partial_admin_metatags_share_defaults_across_map_page_and_manifest() {
        let admin = Router::new().route(
            "/api/map",
            get(|headers: axum::http::HeaderMap| async move {
                let title = match headers[header::ACCEPT_LANGUAGE].to_str().unwrap() {
                    "en" => "Acme",
                    "pt-BR,pt;q=0.9" => "Acme Brasil",
                    other => panic!("unexpected locale {other}"),
                };
                axum::Json(json!({
                    "group": "acme", "mapUrl": "https://maps.test/a.json", "metatags": {"title": title},
                    "primaryColor":"rgb(255, 0, 0)", "backgroundColor":"rebeccapurple",
                    "redirectUrl": "/wrong", "unexpected": "hidden"
                }))
            }),
        );
        let (client, server, task, admin_task) = branded_server(admin).await;
        let room = format!("{server}/@/acme/world/lobby");
        let description = "Create your own digital office, Metaverse and meet online with the world.";
        let map: Value = client
            .get(format!("{server}/map"))
            .query(&[("playUri", &room)])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(map.get("redirectUrl").is_none());
        assert!(map.get("unexpected").is_none());
        for duplicate in ["playUri=first&playUri=second", "playUri=first&authToken=a&authToken=b"] {
            let response = client.get(format!("{server}/map?{duplicate}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        }
        assert_eq!(
            map["metatags"],
            json!({
                "title":"Acme", "description":description, "author":"WorkAdventure team", "provider":"WorkAdventure"
            })
        );
        for (locale, title) in [(None, "Acme"), (Some("pt-BR,pt;q=0.9"), "Acme Brasil")] {
            let mut page = client.get(&room);
            let mut manifest = client.get(format!("{server}/manifest.json")).query(&[("url", &room)]);
            if let Some(locale) = locale {
                page = page.header(header::ACCEPT_LANGUAGE, locale);
                manifest = manifest.header(header::ACCEPT_LANGUAGE, locale);
            }
            let page = page.send().await.unwrap();
            let manifest = manifest.send().await.unwrap();
            for response in [&page, &manifest] {
                assert!(response.headers().get_all(header::VARY).iter().any(|v| v == "Accept-Language"));
            }
            assert!(page.headers().get_all(header::VARY).iter().any(|v| v == "Accept-Encoding"));
            let html = page.text().await.unwrap();
            assert!(html.starts_with(&format!("<title>{title}</title>{description}<style>")));
            assert!(html.contains("--secondary-600: 0 100% 45%;"));
            assert!(html.contains("--contrast-600: 270 50% 36%;"));
            let manifest: Value = manifest.json().await.unwrap();
            assert_eq!(manifest["name"], title);
            assert_eq!(manifest["shortcuts"][0]["name"], title);
            assert_eq!(manifest["description"], description);
            assert_eq!(manifest["shortcuts"][0]["description"], description);
            assert_eq!(manifest["icons"], default_meta()["manifestIcons"]);
        }
        task.abort();
        admin_task.abort();
    }

    #[test]
    fn only_the_manifest_link_uses_the_encoded_room_url() {
        let html = r#"<meta property="og:url" content="{{ url }}"><link href="/manifest.json?url={{url}}">"#;
        assert_eq!(
            assets::rewrite_asset_urls(html, "https://front.test"),
            r#"<meta property="og:url" content="{{ url }}"><link href="/manifest.json?url={{ manifestRoomUrl }}">"#
        );
    }

    #[test]
    fn asset_urls_point_to_the_front_container() {
        let html = r#"<script type="module" src="./assets/index-1.js"></script>
<link href="./assets/a.css"><img src="./static/x.png"><script src="/@vite/client">"#;
        let out = assets::rewrite_asset_urls(html, "http://front");
        assert!(out.contains(r#"src="http://front/assets/index-1.js""#));
        assert!(out.contains(r#"href="http://front/assets/a.css""#));
        assert!(out.contains(r#"src="./static/x.png""#), "static stays relative");
        assert!(out.contains(r#"src="http://front/@vite/client""#));
    }

    #[test]
    fn local_scripts_are_only_for_localhost() {
        assert_eq!(
            host_of("http://maps.workadventure.localhost:8880/a.js").as_deref(),
            Some("maps.workadventure.localhost")
        );
        assert_eq!(host_of("http://u:p@localhost/a.js").as_deref(), Some("localhost"));
        assert_eq!(host_of("not a url"), None);
    }

    #[tokio::test]
    async fn local_script_requires_one_script_url() {
        let query = "script=http://localhost/a.js&script=http://localhost/b.js";
        let response = proxy::local_script(RawQuery(Some(query.into()))).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), 256).await.unwrap();
        assert_eq!(body, "Invalid query parameters");
    }

    #[tokio::test]
    async fn local_script_requires_http_or_https_scheme() {
        for bad in ["javascript://localhost/x", "ftp://localhost/x", "data://localhost/x"] {
            let q = format!("script={bad}");
            let resp = proxy::local_script(RawQuery(Some(q))).await;
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "expected 400 for {bad}");
        }
        for good in ["http://localhost/a.js", "HTTPS://sub.localhost:8080/a.js"] {
            let q = format!("script={good}");
            let resp = proxy::local_script(RawQuery(Some(q))).await;
            assert_eq!(resp.status(), StatusCode::OK, "expected 200 for {good}");
        }
        for bypass in [
            r"http://evil.com\@localhost/a.js",
            "http://evil.com%5C@localhost/a.js",
            "http://evil.com%5c@localhost/a.js",
        ] {
            let encoded: String = form_urlencoded::byte_serialize(bypass.as_bytes()).collect();
            let resp = proxy::local_script(RawQuery(Some(format!("script={encoded}")))).await;
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "expected 400 for {bypass}");
        }
    }

    #[test]
    fn profile_menu_distinguishes_an_empty_legacy_provider_from_an_absent_setting() {
        for (modern, legacy, expected) in [
            (None, None, None),
            (Some(""), None, None),
            (None, Some(""), Some("")),
            (Some(""), Some("/legacy"), Some("/legacy")),
            (Some("/current"), Some("/legacy"), Some("/current")),
        ] {
            let mut vars = std::collections::HashMap::from([("SECRET_KEY".to_owned(), "test".to_owned())]);
            for (name, value) in [("OPENID_PROFILE_SCREEN_PROVIDER", modern), ("OPID_PROFILE_SCREEN_PROVIDER", legacy)]
            {
                if let Some(value) = value {
                    vars.insert(name.into(), value.into());
                }
            }
            let config = Config::load(Env::new(vars)).unwrap();
            let env = front_env(&config);
            assert_eq!(env.get("OPID_PROFILE_SCREEN_PROVIDER"), expected.map(Value::from).as_ref());
        }
    }

    #[test]
    fn inline_page_settings_preserve_angle_brackets_as_data() {
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("DEFAULT_WOKA_NAME".into(), "A < B".into())].into(),
        ))
        .unwrap();
        let capabilities = json!({"api/woka/list":"v1<beta>"});
        let page = script(&config, Some(&capabilities));
        assert!(!page.contains('<'));
        let (settings, versions) =
            page.strip_prefix("window.env = ").unwrap().split_once("\nwindow.capabilities = ").unwrap();
        assert_eq!(serde_json::from_str::<Value>(settings).unwrap(), front_env(&config));
        assert_eq!(serde_json::from_str::<Value>(versions).unwrap(), capabilities);
    }

    #[test]
    fn window_env_has_real_types_and_no_undefined_keys() {
        let c = Config::load(Env::new(
            [("SECRET_KEY", "s"), ("ICON_URL", "/icon")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        ))
        .unwrap();
        let env = front_env(&c);
        assert_eq!(env["MAX_PER_GROUP"], json!(4));
        assert_eq!(env["MINIMUM_DISTANCE"], json!(64));
        assert_eq!(env["ENABLE_CHAT"], json!(true));
        assert_eq!(env["LIVEKIT_PIXEL_DENSITY"], json!(2.0 / 3.0));
        assert!(env.get("JITSI_URL").is_none());
        // The uploader is gone (master b6ada89c9f): nothing announces an UPLOADER_URL to the front.
        assert!(env.get("UPLOADER_URL").is_none());
        // The front no longer reads it (94fd550008): a server setting, not the front's.
        assert!(env.get("NODE_ENV").is_none());
        assert_eq!(env["BYPASS_APP"], json!(false));
        assert!(env.get("BYPASS_PWA").is_none());
        assert_eq!(env["ONBOARDING_START_DELAY"], json!(30));
        assert!(env.get("DESKTOP_APP_DOWNLOAD_URL").is_none());
        let app_cfg = Config::load(Env::new(
            [
                ("SECRET_KEY", "s"),
                ("BYPASS_PWA", "true"),
                ("PUBLIC_MAP_STORAGE_URL", "https://maps.test/assets/../my maps/?v=2#foo"),
                ("ONBOARDING_START_DELAY", "0"),
                ("DESKTOP_APP_DOWNLOAD_URL", "https://dl.test/wa"),
            ]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        ))
        .unwrap();
        let app_env = front_env(&app_cfg);
        assert_eq!(app_env["BYPASS_APP"], json!(true));
        assert_eq!(app_env["PUBLIC_MAP_STORAGE_PREFIX"], "/my%20maps/");
        assert_eq!(app_env["ONBOARDING_START_DELAY"], json!(0));
        assert_eq!(app_env["DESKTOP_APP_DOWNLOAD_URL"], json!("https://dl.test/wa"));
        assert!(script(&c, None).starts_with("window.env = {"));
        // White label colours as the pusher computes them (expected values printed by chroma-js).
        let p = string_palette(Some("#ff0000"), "secondary");
        assert!(p.starts_with("--secondary-50: 0 100% 91%;\n--secondary-100: 0 100% 91%;\n"), "{p}");
        assert!(p.contains("--secondary: 0 100% 55%;\n"), "{p}");
        assert!(p.ends_with("--secondary-900: 0 100% 18%;\n"), "{p}");
        let expected = "--contrast-50: 220 8% 85%;\n--contrast-100: 220 8% 85%;\n--contrast-200: 214 9% 70%;\n\
            --contrast-300: 216 9% 55%;\n--contrast-400: 216 14% 40%;\n--contrast: 217 26% 25%;\n--contrast-600: 217 40% 16%;\n\
            --contrast-700: 216 40% 13%;\n--contrast-800: 216 40% 10%;\n--contrast-900: 219 41% 7%;\n";
        assert_eq!(string_palette(Some("#1b2a41"), "contrast"), expected);
        assert_eq!(string_palette(Some("not a colour"), "x"), "");
    }

    #[test]
    fn brand_palettes_validate_alpha_but_use_only_rgb_channels() {
        let red = string_palette(Some("#ff0000"), "secondary");
        for color in [
            "#f008",
            "F00F",
            "#ff000000",
            "ff000080",
            "#FF0000FF",
            "red",
            "rgb(255, 0, 0)",
            "rgba(255, 0, 0, .5)",
            "rgb(100% 0% 0% / 0.2)",
            "hsl(0, 100%, 50%)",
        ] {
            assert_eq!(string_palette(Some(color), "secondary"), red, "{color}");
        }
        for invalid in
            ["#fffg", "#ff0000zz", "##ff0000", "#ff0é", "rgb(255, 0)", "red; color: blue", "rgb(255, 0, 0)</style>"]
        {
            assert_eq!(string_palette(Some(invalid), "secondary"), "", "{invalid}");
        }
    }

    #[test]
    fn workadventure_brand_defaults_are_exact() {
        assert_eq!(
            default_meta(),
            json!({
                "title": "WorkAdventure",
                "description": "Organize your online event in WorkAdventure to recreate spontaneous social interactions. Connect, collaborate and have fun with your teammates and attendees.",
                "author": "WorkAdventure team",
                "provider": "WorkAdventure",
                "favIcons": [{"rel": "icon", "sizes": "512x512", "src": "/static/images/favicons/favicon-512x512.svg"}],
                "manifestIcons": [{"src": "/static/images/favicons/icon-512x512.png", "sizes": "512x512", "type": "image/png"}],
                "appName": "WorkAdventure",
                "shortAppName": "WA",
                "themeColor": "#1B2A41",
                "cardImage": "https://workadventu.re/images/general/logo-og.png"
            })
        );
    }

    #[test]
    fn posthog_browser_context_preserves_field_order_and_escapes_less_than() {
        let config = Config::load(Env::new(
            [("SECRET_KEY", "s"), ("OBSERVABILITY_ENVIRONMENT", "prod"), ("OBSERVABILITY_RELEASE", "release-<script>")]
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
        ))
        .unwrap();
        let context = env::posthog_browser_context(&config);
        let escaped_less_than = [char::from(92), 'u', '0', '0', '3', 'c'].into_iter().collect::<String>();
        let expected =
            [r#"{"service":"browser","environment":"prod","release":"release-"#, &escaped_less_than, r#"script>"}"#]
                .concat();
        assert_eq!(context, expected);
    }

    #[test]
    fn map_preview_properties_override_only_title_and_description() {
        let mut meta = default_meta();
        meta::apply_map_preview(
            &mut meta,
            &json!({"properties": [
                {"name": "mapName", "value": "Team room"},
                {"name": "mapDescription", "value": "Meet here"}
            ]}),
        );
        assert_eq!(meta["title"], "WorkAdventure - Team room");
        assert_eq!(meta["description"], "Meet here");
        assert_eq!(meta["provider"], "WorkAdventure");
        assert_eq!(meta["themeColor"], "#1B2A41");
    }

    #[tokio::test]
    async fn manifest_link_preserves_the_entire_room_url_on_a_custom_port() {
        let config = Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap();
        let state = AppState::new(config);
        let source = r#"<link rel="manifest" href="/manifest.json?url={{ url }}" />"#;
        *state.front.template.write() = Some(Template::parse(&assets::rewrite_asset_urls(source, "")).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_url = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });
        let client = reqwest::Client::new();
        let room = "/_/global/maps.test/a%2Fb.json?first=x+y&url=a%26b&lang=pt";
        let html = client.get(format!("{server_url}{room}")).send().await.unwrap().text().await.unwrap();
        let link = html.split_once("href=\"").unwrap().1.split_once('"').unwrap().0;
        let manifest: Value = client.get(format!("{server_url}{link}")).send().await.unwrap().json().await.unwrap();
        assert_eq!(manifest["start_url"], room);
        task.abort();
    }

    #[tokio::test]
    async fn manifest_and_server_json_expose_the_workadventure_response_shapes() {
        let config = Config::load(Env::new(
            [("SECRET_KEY", "test")].iter().map(|(key, value)| (key.to_string(), value.to_string())).collect(),
        ))
        .unwrap();
        let state = AppState::new(config);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server_url = format!("http://{address}");
        let task = tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();

        let server: Value = client.get(format!("{server_url}/server.json")).send().await.unwrap().json().await.unwrap();
        assert_eq!(server, json!({"version": option_env!("WA_RELEASE_VERSION").unwrap_or("dev")}));

        let room_url = format!("{server_url}/_/global/maps.test/room.json");
        let manifest_response =
            client.get(format!("{server_url}/manifest.json")).query(&[("url", room_url)]).send().await.unwrap();
        assert_eq!(manifest_response.status(), StatusCode::OK);
        let manifest: Value = manifest_response.json().await.unwrap();
        assert_eq!(
            manifest,
            json!({
                "short_name": "WorkAdventure",
                "name": "WorkAdventure",
                "icons": [{"src": "/static/images/favicons/icon-512x512.png", "sizes": "512x512", "type": "image/png"}],
                "start_url": "/_/global/maps.test/room.json",
                "background_color": "#1B2A41",
                "display_override": ["window-control-overlay", "minimal-ui"],
                "display": "standalone",
                "orientation": "portrait-primary",
                "scope": "/",
                "lang": "en",
                "theme_color": "#1B2A41",
                "shortcuts": [{
                    "name": "WorkAdventure",
                    "short_name": "WorkAdventure",
                    "description": "Organize your online event in WorkAdventure to recreate spontaneous social interactions. Connect, collaborate and have fun with your teammates and attendees.",
                    "url": "/",
                    "icons": [{"src": "/static/images/favicons/android-icon-192x192.png", "sizes": "192x192", "type": "image/png"}]
                }],
                "description": "Organize your online event in WorkAdventure to recreate spontaneous social interactions. Connect, collaborate and have fun with your teammates and attendees.",
                "screenshots": [],
                "related_applications": [{"platform": "web", "url": "https://workadventu.re"}, {"platform": "play", "url": "https://play.workadventu.re"}]
            })
        );

        let ipv6_room_url = "http://[::1]:8080/@/org/world/room";
        let ipv6_manifest: Value = client
            .get(format!("{server_url}/manifest.json"))
            .header(header::HOST, "[::1]:8080")
            .query(&[("url", ipv6_room_url)])
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ipv6_manifest["start_url"], "/@/org/world/room");

        let redirect = client.get(format!("{server_url}/index.html")).send().await.unwrap();
        assert_eq!(redirect.status(), StatusCode::SEE_OTHER);
        assert_eq!(redirect.headers()[header::LOCATION], "/");
        task.abort();
    }

    #[tokio::test]
    async fn logrocket_requires_an_explicit_request_and_generates_a_fresh_identifier() {
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("LOGROCKET_ID".into(), "app/site".into())].into(),
        ))
        .unwrap();
        let state = AppState::new(config);
        *state.front.template.write() =
            Some(Template::parse("page{{#logRocketId}}|{{logRocketId}}|{{userId}}{{/logRocketId}}").unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/_/global/maps.test/room.json", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });
        let read = async |suffix: &str| reqwest::get(format!("{url}{suffix}")).await.unwrap().text().await.unwrap();
        assert_eq!(read("").await, "page");
        assert_eq!(read("?logrocket=false").await, "page");
        assert_eq!(read("?logrocket=true&token=private").await, "page");
        let first = read("?logrocket=true").await;
        let id = first.strip_prefix("page|app&#x2F;site|").unwrap();
        assert!(uuid::Uuid::parse_str(id).is_ok());
        assert_ne!(first, read("?logrocket=true").await);
    }

    #[tokio::test]
    async fn posted_room_tokens_disable_compression_and_logrocket_for_json_and_forms() {
        use std::io::Read;
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("LOGROCKET_ID".into(), "app/site".into())].into(),
        ))
        .unwrap();
        let state = AppState::new(config);
        let source = format!("{{{{authToken}}}}|{{{{logRocketId}}}}|{}", "room ".repeat(600));
        *state.front.template.write() = Some(Template::parse(&source).unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/@/org/world/room?logrocket=true", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });
        let client = reqwest::Client::new();
        let post = |kind, encoding, body| {
            client
                .post(&url)
                .header(header::CONTENT_TYPE, kind)
                .header(header::CONTENT_ENCODING, encoding)
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(body)
                .send()
        };
        let gzip = |input: &[u8]| {
            let mut bytes = Vec::new();
            flate2::read::GzEncoder::new(input, flate2::Compression::fast()).read_to_end(&mut bytes).unwrap();
            bytes
        };
        let json = "application/json; charset=utf-8";
        let token = "\u{feff}{\"authToken\":\"test+token\"}";
        for (kind, encoding, body) in [
            (json, "identity", token.as_bytes().to_vec()),
            (json, "gzip", gzip(token.as_bytes())),
            ("application/x-www-form-urlencoded", "gzip", gzip(b"authToken=test%2Btoken")),
        ] {
            let response = post(kind, encoding, body).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert!(response.headers().get(header::CONTENT_ENCODING).is_none());
            assert!(response.text().await.unwrap().starts_with("test+token||"));
        }
        let mut padded = token.as_bytes().to_vec();
        padded.resize(102400, b' ');
        assert_eq!(post(json, "identity", padded.clone()).await.unwrap().status(), 200);
        padded.push(b' ');
        assert_eq!(post(json, "identity", padded).await.unwrap().status(), 413);
        assert_eq!(post(json, "gzip", gzip(&vec![b' '; 102401])).await.unwrap().status(), 413);
        assert_eq!(post(json, "gzip", vec![1, 2, 3]).await.unwrap().status(), 400);
        assert_eq!(post(json, "unknown", b"{}".to_vec()).await.unwrap().status(), 415);
        assert_eq!(post(json, "identity", b"null".to_vec()).await.unwrap().status(), 400);
        let too_many = format!("{}a=b", "a=b&".repeat(1000));
        assert_eq!(
            post("application/x-www-form-urlencoded", "identity", too_many.into_bytes()).await.unwrap().status(),
            413
        );
    }

    #[tokio::test]
    async fn empty_autologin_disables_the_public_admin_fallback() {
        let config = Config::load(Env::new(
            [
                ("SECRET_KEY".into(), "test".into()),
                ("ADMIN_URL".into(), "https://admin.test/team".into()),
                ("AUTOLOGIN_URL".into(), String::new()),
            ]
            .into(),
        ))
        .unwrap();
        let state = AppState::new(config);
        *state.front.template.write() = Some(Template::parse("ordinary page").unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let page = format!("http://{}/_/global/maps.test/room.json?access_key=fixture", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });
        let response = reqwest::get(page).await.unwrap();
        task.abort();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.text().await.unwrap(), "AUTOLOGIN_URL is not configured.");
    }

    #[tokio::test]
    async fn access_key_login_defaults_to_the_public_admin_and_requires_a_single_key() {
        let config = Config::load(Env::new(
            [("SECRET_KEY".into(), "test".into()), ("ADMIN_URL".into(), "https://admin.test/team/".into())].into(),
        ))
        .unwrap();
        let state = AppState::new(config);
        *state.front.template.write() = Some(Template::parse("ordinary page").unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let page = format!("http://{}/_/global/maps.test/room.json", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, crate::router(state)).await.unwrap() });
        let login = reqwest::get(format!("{page}?access_key=a%2Bb%26c&lang=pt")).await.unwrap();
        assert_eq!(login.status(), StatusCode::OK);
        assert_eq!(login.headers()[header::CACHE_CONTROL], "no-cache");
        let body = login.text().await.unwrap();
        assert!(body.contains("admin.test&#x2F;team&#x2F;workadventure&#x2F;login"), "{body}");
        for query in ["access_key=", "access_key=one&access_key=two"] {
            let response = reqwest::get(format!("{page}?{query}")).await.unwrap();
            assert_eq!(response.text().await.unwrap(), "ordinary page");
        }
        task.abort();
    }

    #[tokio::test]
    async fn page_compresses_only_without_auth_token_and_keeps_direct_access_key_branch() {
        use std::io::Read;

        let config = Config::load(Env::new(
            [
                ("SECRET_KEY", "test"),
                ("ALLOWED_CORS_ORIGIN", "https://origin.test"),
                ("AUTOLOGIN_URL", "https://login.test"),
                ("POSTHOG_REPLAY_ENABLED", "1"),
                ("POSTHOG_REPLAY_SAMPLE_RATE", "0.75"),
                ("OBSERVABILITY_ENVIRONMENT", "page-<env"),
                ("OBSERVABILITY_RELEASE", "release-42"),
            ]
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
        ))
        .unwrap();
        let expected_context = env::posthog_browser_context(&config);
        let state = AppState::new(config);
        let mut source =
            "<html><body>{{{authToken}}}|{{posthogReplayDisabled}}|{{posthogReplaySampleRate}}|{{{posthogContext}}}|"
                .to_owned();
        source.push_str(&"repeated compressible page content ".repeat(100));
        source.push_str("</body></html>");
        *state.front.template.write() = Some(Template::parse(&source).unwrap());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server_url = format!("http://{}", listener.local_addr().unwrap());
        let app = crate::router(state);
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let page_url = format!("{server_url}/_/global/maps.test/room.json");
        let client = reqwest::Client::new();

        let compressed = client
            .get(&page_url)
            .header(header::ACCEPT_ENCODING, "gzip")
            .header(header::ORIGIN, "https://origin.test")
            .send()
            .await
            .unwrap();
        assert_eq!(compressed.status(), StatusCode::OK);
        assert_eq!(compressed.headers()[header::CONTENT_ENCODING], "gzip");
        let vary = compressed
            .headers()
            .get_all(header::VARY)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect::<Vec<_>>()
            .join(",");
        assert!(vary.contains("Accept-Encoding"), "{vary}");
        assert!(vary.contains("Origin"), "{vary}");
        let compressed_body = compressed.bytes().await.unwrap();
        let mut decoder = flate2::read::GzDecoder::new(compressed_body.as_ref());
        let mut decoded = String::new();
        decoder.read_to_string(&mut decoded).unwrap();
        assert!(decoded.contains("repeated compressible page content"));
        assert!(decoded.contains(&format!("false|0.75|{expected_context}|")), "{decoded}");

        let authenticated = client
            .post(&page_url)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::ACCEPT_ENCODING, "gzip")
            .body("authToken=private-token")
            .send()
            .await
            .unwrap();
        assert_eq!(authenticated.status(), StatusCode::OK);
        assert!(authenticated.headers().get(header::CONTENT_ENCODING).is_none());
        assert!(authenticated.text().await.unwrap().contains("private-token"));

        let direct = client
            .get(format!("{page_url}?access_key=map-key"))
            .header(header::ACCEPT_ENCODING, "gzip")
            .send()
            .await
            .unwrap();
        assert_eq!(direct.status(), StatusCode::OK);
        assert!(direct.headers().get(header::CONTENT_ENCODING).is_none());
        let vary = direct
            .headers()
            .get_all(header::VARY)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect::<Vec<_>>()
            .join(",");
        assert!(!vary.contains("Accept-Encoding"), "{vary}");
        assert!(direct.text().await.unwrap().contains("login.test"));
    }
}
