use crate::harness::*;
use wa_server::config::{Config, Env};
use wa_server::{AppState, router};

#[tokio::test]
async fn guest_login_and_profile_accept_trailing_slashes_without_redirects() {
    let server = start().await;
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let login = client.post(format!("{server}/anonymLogin/")).send().await.unwrap();
    assert_eq!(login.status(), 200);
    let guest = login.json::<serde_json::Value>().await.unwrap();
    let token = guest["authToken"].as_str().unwrap();
    let profile = client
        .get(format!("{server}/me/"))
        .query(&[("token", token), ("playUri", "http://play.test/_/global/maps.test/office.json")])
        .send()
        .await
        .unwrap();
    assert_eq!(profile.status(), 200);
    let user = profile.json::<serde_json::Value>().await.unwrap();
    assert_eq!(user["userUuid"].as_str().unwrap(), guest["userUuid"].as_str().unwrap());
}

#[tokio::test]
async fn login_uses_the_configured_discovery_document_and_keeps_its_query() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}/tenant", listener.local_addr().unwrap());
    let doc = serde_json::json!({
        "issuer": issuer, "authorization_endpoint": format!("{issuer}/auth"),
        "token_endpoint": format!("{issuer}/token"), "userinfo_endpoint": format!("{issuer}/userinfo")
    });
    let path = "/tenant/.well-known/openid-configuration";
    let app = axum::Router::new().route(
        path,
        axum::routing::get(move |uri: axum::http::Uri| async move {
            assert_eq!(uri.query(), Some("policy=work"));
            axum::Json(doc)
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let discovery = format!("{issuer}/.well-known/openid-configuration?policy=work");
    let (server, _) = start_with(&[
        ("SECRET_KEY", "test"),
        ("PUSHER_URL", "https://play.test"),
        ("OPENID_CLIENT_ID", "c"),
        ("OPENID_CLIENT_ISSUER", &discovery),
    ])
    .await;
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let response = http
        .get(format!("{server}/login-screen"))
        .query(&[("playUri", "https://play.test/room")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 302);
    assert!(response.headers()["location"].to_str().unwrap().starts_with(&format!("{issuer}/auth?")));
    task.abort();
}

#[tokio::test]
async fn the_profile_pages_ask_the_provider_who_the_token_is() {
    // A provider that knows one access token.
    let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", provider.local_addr().unwrap());
    let doc = serde_json::json!({
        "issuer": issuer, "authorization_endpoint": format!("{issuer}/auth"), "token_endpoint": format!("{issuer}/token"),
        "userinfo_endpoint": format!("{issuer}/userinfo"),
    });
    let app = axum::Router::new()
        .route("/.well-known/openid-configuration", axum::routing::get(move || async move { axum::Json(doc) }))
        .route(
            "/userinfo",
            axum::routing::get(|headers: axum::http::HeaderMap| async move {
                if headers["authorization"] != "Bearer good" {
                    return Err(axum::http::StatusCode::UNAUTHORIZED);
                }
                Ok(axum::Json(
                    serde_json::json!({"sub": "s", "email": "a@b.c", "name": "<b>Al</b>", "tags": ["admin", "x"]}),
                ))
            }),
        );
    tokio::spawn(async move { axum::serve(provider, app).await });
    let vars = [
        ("SECRET_KEY", "test"),
        ("PUSHER_URL", "https://play.test"),
        ("OPENID_CLIENT_ID", "c"),
        ("OPENID_CLIENT_ISSUER", issuer.as_str()),
        ("PLAY_URL", "https://play.test"),
        ("LIVEKIT_HOST", "wss://livekit.test"),
        ("LIVEKIT_API_KEY", "fixture"),
        ("LIVEKIT_API_SECRET", "fixture"),
        ("LIVEKIT_RECORDING_S3_ENDPOINT", "https://storage.test"),
        ("LIVEKIT_RECORDING_S3_BUCKET", "recordings"),
        ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "fixture"),
        ("LIVEKIT_RECORDING_S3_SECRET_KEY", "fixture"),
        ("LIVEKIT_RECORDING_S3_REGION", "us-east-1"),
    ];
    let server = start_with(&vars).await.0;
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();

    let page = http.get(format!("{server}/profile?accessToken=good")).send().await.unwrap().text().await.unwrap();
    assert!(
        page.contains("a@b.c")
            && page.contains("admin, x")
            && page.contains("&lt;b&gt;Al&lt;")
            && page.contains(&issuer),
        "{page}"
    );
    assert_eq!(http.get(format!("{server}/profile?accessToken=bad")).send().await.unwrap().status(), 500);

    // Without an admin, the callback leads to that page.
    let claims =
        wa_server::jwt::Claims { identifier: "a@b.c".into(), access_token: Some("good".into()), ..Default::default() };
    let token = wa_server::jwt::create("test", claims);
    let r =
        http.get(format!("{server}/profile-callback?token={token}&playUri=http://play.test/r")).send().await.unwrap();
    assert_eq!(
        (r.status().as_u16(), r.headers()["location"].to_str().unwrap()),
        (302, "/profile?accessToken=good&playUri=http%3A%2F%2Fplay.test%2Fr")
    );
    let guest =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "guest".into(), ..Default::default() });
    let refused =
        http.get(format!("{server}/profile-callback?token={guest}&playUri=http://play.test/r")).send().await.unwrap();
    assert_eq!(refused.status(), 500);
    assert!(!refused.headers().contains_key("location"));
    assert_eq!(refused.text().await.unwrap(), "Token cannot be checked on OpenID connect provider");
    for (auth, can_record) in [(&guest, false), (&token, true)] {
        let profile = http
            .get(format!("{server}/me"))
            .query(&[("token", auth.as_str()), ("playUri", "http://play.test/r")])
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap();
        assert_eq!(profile["canRecord"], can_record);
    }
    // Provider selection is independent of the internal Admin API address.
    for (current, legacy, admin, expected) in [
        ("https://new.test/settings?lang=fr#account", "https://old.test/user", "/admin", "https://new.test/settings"),
        ("", "https://old.test/user", "/admin", "https://old.test/user"),
        ("", "", "https://admin.test/", "https://admin.test/profile"),
        ("/account?lang=fr#account", "", "/admin", "/account"),
        ("", "", "/admin", "/admin/profile"),
    ] {
        let mut settings = vars.to_vec();
        settings.extend([
            ("OPENID_PROFILE_SCREEN_PROVIDER", current),
            ("OPID_PROFILE_SCREEN_PROVIDER", legacy),
            ("ADMIN_URL", admin),
        ]);
        let config = Config::load(Env::new(
            settings.into_iter().map(|(key, value)| (key.to_owned(), value.to_owned())).collect(),
        ))
        .unwrap();
        let mut state = AppState::new(config);
        state.admin =
            Some(wa_server::admin_api::AdminApi::with(&issuer, "test", serde_json::json!({}), reqwest::Client::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/profile-callback", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
        let play = "https://play.test/room?a=1&b=2#door";
        let response = http.get(url).query(&[("token", token.as_str()), ("playUri", play)]).send().await.unwrap();
        assert_eq!(response.status(), 302);
        let raw = response.headers()["location"].to_str().unwrap();
        assert_eq!(raw.split('?').next(), Some(expected));
        let location = response.url().join(raw).unwrap();
        let pairs: std::collections::HashMap<_, _> = location.query_pairs().collect();
        assert_eq!(pairs["accessToken"], "good");
        assert_eq!(pairs["playUri"], play);
        if !current.is_empty() {
            assert_eq!(pairs["lang"], "fr");
            assert_eq!(location.fragment(), Some("account"));
        }
    }
    let r = http.get(format!("{server}/profile-callback?token=nope&playUri=x")).send().await.unwrap();
    assert_eq!(r.status(), 500);
}

#[tokio::test]
async fn asset_proxy_preserves_byte_ranges_and_their_validators() {
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;

    let front = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let front_url = format!("http://{}", front.local_addr().unwrap());
    let app = axum::Router::new().route(
        "/static/clip.mp4",
        axum::routing::get(|headers: HeaderMap| async move {
            let value = |name: &str| headers.get(name).and_then(|h| h.to_str().ok());
            if value("if-range") != Some("\"v1\"") {
                return "fixture".into_response();
            }
            match value("range") {
                Some("bytes=1-3") => {
                    (StatusCode::PARTIAL_CONTENT, [("content-range", "bytes 1-3/7"), ("accept-ranges", "bytes")], "ixt")
                        .into_response()
                }
                Some("bytes=9-") => {
                    (StatusCode::RANGE_NOT_SATISFIABLE, [("content-range", "bytes */7")]).into_response()
                }
                _ => "fixture".into_response(),
            }
        }),
    );
    tokio::spawn(async move { axum::serve(front, app).await.unwrap() });
    let server = start_with(&[("SECRET_KEY", "test"), ("ASSETS_INTERNAL_URL", &front_url)]).await.0;
    let http = reqwest::Client::new();
    let get = |range: &str, tag: &str| {
        http.get(format!("{server}/static/clip.mp4")).header("range", range).header("if-range", tag).send()
    };
    let partial = get("bytes=1-3", "\"v1\"").await.unwrap();
    assert_eq!(partial.status(), 206);
    assert_eq!(partial.headers()["content-range"], "bytes 1-3/7");
    assert_eq!(partial.headers()["accept-ranges"], "bytes");
    assert_eq!(partial.text().await.unwrap(), "ixt");
    let invalid = get("bytes=9-", "\"v1\"").await.unwrap();
    assert_eq!(invalid.status(), 416);
    assert_eq!(invalid.headers()["content-range"], "bytes */7");
    let stale = get("bytes=1-3", "\"v0\"").await.unwrap();
    assert_eq!(stale.status(), 200);
    assert_eq!(stale.text().await.unwrap(), "fixture");
}

#[tokio::test]
async fn only_the_page_service_worker_comes_from_the_front_container() {
    let front = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let front_url = format!("http://{}", front.local_addr().unwrap());
    let app = axum::Router::new().fallback(|| async { "from the front" });
    tokio::spawn(async move { axum::serve(front, app).await });
    let server = start_with(&[("SECRET_KEY", "test"), ("ASSETS_INTERNAL_URL", front_url.as_str())]).await.0;
    let get = |path: &'static str| {
        let url = format!("{server}{path}");
        async move { reqwest::get(url).await.unwrap() }
    };
    assert_eq!(get("/service-worker-prod.js").await.text().await.unwrap(), "from the front");
    for gone in ["/service-worker-dev.js", "/notification-service-worker.js"] {
        let r = get(gone).await;
        assert_ne!(r.text().await.unwrap(), "from the front", "{gone}");
    }
}

#[tokio::test]
async fn the_manifest_uses_workadventure_brand_and_server_json_contains_only_version() {
    let server =
        start_with(&[("SECRET_KEY", "test"), ("PUSHER_URL", "http://play.test"), ("SERVER_NAME", "Ours")]).await.0;
    let http = reqwest::Client::new();
    let r = http
        .get(format!("{server}/manifest.json?url=http://play.test/_/global/maps.test/m.json"))
        .header("Host", "play.test")
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["content-type"], "application/manifest+json; charset=utf-8");
    let m: serde_json::Value = r.json().await.unwrap();
    assert_eq!(
        (m["name"].as_str(), m["start_url"].as_str()),
        (Some("WorkAdventure"), Some("/_/global/maps.test/m.json"))
    );
    assert_eq!(m["icons"][0]["src"], "/static/images/favicons/icon-512x512.png");
    assert_eq!(m["related_applications"][0]["url"], "https://workadventu.re");
    let card: serde_json::Value = http.get(format!("{server}/server.json")).send().await.unwrap().json().await.unwrap();
    assert_eq!(card, serde_json::json!({"version": option_env!("WA_RELEASE_VERSION").unwrap_or("dev")}));
}

#[tokio::test]
async fn the_manifest_accepts_exactly_one_url_string() {
    let server = start_with(&[("SECRET_KEY", "test")]).await.0;
    let http = reqwest::Client::new();
    for (query, message) in
        [("", "Parameter url: Required"), ("url=one&%75rl=two", "Parameter url: Expected string, received array")]
    {
        let response = http.get(format!("{server}/manifest.json?{query}")).send().await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(response.json::<serde_json::Value>().await.unwrap(), serde_json::json!([message]));
    }

    for (query, expected) in [
        ("url=", ""),
        ("url=not+a+url%ZZ", "not a url%ZZ"),
        ("url=https%3A%2F%2Fplay.test%2Froom%252Fname%3Fa%3D1%26b%3D2", "/room%2Fname?a=1&b=2"),
        ("url=https://play.test.example/room", "https://play.test.example/room"),
        ("url=https://play.test//example.test", "https://play.test//example.test"),
    ] {
        let response = http
            .get(format!("{server}/manifest.json?{query}"))
            .header("Host", "play.test")
            .header("X-Forwarded-Proto", "https, http")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.json::<serde_json::Value>().await.unwrap()["start_url"], expected);
    }
}

#[tokio::test]
async fn an_openid_login_needs_a_signed_id_token_with_this_logins_nonce() {
    // The provider signs its id_tokens with the client secret (HS256); `wrong` makes it send another nonce.
    let provider = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", provider.local_addr().unwrap());
    let nonce = std::sync::Arc::new(parking_lot::Mutex::new((String::new(), false)));
    let doc = serde_json::json!({
        "issuer": issuer, "authorization_endpoint": format!("{issuer}/auth"), "token_endpoint": format!("{issuer}/token"),
        "userinfo_endpoint": format!("{issuer}/userinfo"), "jwks_uri": format!("{issuer}/jwks"),
    });
    let userinfo = std::sync::Arc::new(parking_lot::Mutex::new(serde_json::json!({
        "sub": "s", "email": "a@b.c", "matrix_url": "", "roles": r#"["editor"]"#, "tags": ["other"]
    })));
    let info = userinfo.clone();
    let (iss, n) = (issuer.clone(), nonce.clone());
    let app = axum::Router::new()
        .route("/.well-known/openid-configuration", axum::routing::get(move || async move { axum::Json(doc) }))
        .route(
            "/token",
            axum::routing::post(move || {
                let (iss, n) = (iss.clone(), n.clone());
                async move {
                    let (nonce, wrong) = n.lock().clone();
                    let claims = serde_json::json!({"iss": iss, "aud": "c", "sub": "s", "exp": wa_server::jwt::now_secs() + 300,
                        "nonce": if wrong { "other".to_owned() } else { nonce }});
                    let id_token = jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &jsonwebtoken::EncodingKey::from_secret(b"sec")).unwrap();
                    axum::Json(serde_json::json!({"access_token": "good", "id_token": id_token, "token_type": "Bearer"}))
                }
            }),
        )
        .route("/userinfo", axum::routing::get(move || {
            let body = info.lock().clone();
            async move { axum::Json(body) }
        }));
    tokio::spawn(async move { axum::serve(provider, app).await });

    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play.local_addr().unwrap());
    let storage = storage_with(&["maps/test.wam"]);
    let vars = [
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", storage.as_str()),
        ("OPENID_CLIENT_ID", "c"),
        ("OPENID_CLIENT_SECRET", "sec"),
        ("OPENID_TAGS_CLAIM", "roles"),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
        ("OPENID_CLIENT_ISSUER", issuer.as_str()),
        ("PUSHER_URL", server.as_str()),
        ("MATRIX_PUBLIC_URI", "https://matrix.test"),
    ];
    let config = Config::load(Env::new(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())).unwrap();
    let state = AppState::new(config);
    tokio::spawn(async move { axum::serve(play, router(state)).await });
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let play_uri = format!("{server}/_/global/maps.test/m.json?lang=fr&token=stale#door");

    let login_for = async |world: &str, desktop: bool| {
        let mut request = http.get(format!("{server}/login-screen")).query(&[("playUri", world)]);
        if desktop {
            request = request.query(&[
                ("desktop", "true"),
                ("desktopCallbackUrl", "http://127.0.0.1:43210/auth/callback/0123456789abcdef?state=app"),
            ]);
        }
        let r = request.send().await.unwrap();
        let location = reqwest::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
        let param = |k: &str| location.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned()).unwrap();
        let cookies: Vec<String> = r
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|c| c.to_str().unwrap().split(';').next().unwrap().to_owned())
            // Browser cookie jars drop expired and oversized cookies.
            .filter(|pair| !pair.ends_with('=') && pair.len() <= 4096)
            .collect();
        (param("state"), param("nonce"), cookies.join("; "))
    };
    let login = || login_for(&play_uri, false);
    let callback = |state: String, cookies: String| {
        let http = http.clone();
        let url = format!("{server}/openid-callback?code=x&state={state}");
        async move { http.get(url).header("Cookie", cookies).send().await.unwrap() }
    };

    let (st, n, cookies) = login().await;
    *nonce.lock() = (n.clone(), false);
    let ok = callback(st, cookies.clone()).await;
    assert_eq!(ok.status(), 302, "{:?}", ok.text().await);
    let location = reqwest::Url::parse(ok.headers()["location"].to_str().unwrap()).unwrap();
    assert_eq!(location.fragment(), Some("door"));
    assert!(location.query_pairs().any(|(k, v)| k == "lang" && v == "fr"));
    let tokens: Vec<_> = location.query_pairs().filter(|(k, _)| k == "token").collect();
    assert_eq!(tokens.len(), 1);
    let token = tokens[0].1.to_string();
    let claims = wa_server::jwt::verify("test", &token).unwrap();
    assert_eq!(claims.tags, Some(vec!["editor".to_owned()]));
    let room = format!("{server}/~/maps/test.wam");
    let profile: serde_json::Value = http
        .get(format!("{server}/me"))
        .query(&[("token", &token), ("playUri", &room)])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(profile["tags"], serde_json::json!(["editor"]));
    assert_eq!(profile["canEdit"], true);
    let (editor, _inbox) = bot_with_ids(&server, &room, "Alice", 100, 100, token, "tab", "connection").await;
    assert!(editor.joined.can_edit);
    // The verifier is sealed: not in clear in the cookie.
    assert!(!cookies.contains(&n), "{cookies}");

    // The sealed desktop cookie used to exceed the browser limit on long room URLs.
    for suffix in ["a".repeat(3200), "á".repeat(900)] {
        let target = format!("{server}/_/global/maps.test/m.json?entry={suffix}#door");
        let (st, n, cookies) = login_for(&target, true).await;
        *nonce.lock() = (n, false);
        let missing_state = cookies.split("; ").filter(|c| !c.starts_with("oidc_state=")).collect::<Vec<_>>();
        assert_eq!(callback(st.clone(), missing_state.join("; ")).await.status(), 400);
        let response = callback(st.clone(), cookies.clone()).await;
        assert_eq!(response.status(), 302);
        let url = reqwest::Url::parse(response.headers()["location"].to_str().unwrap()).unwrap();
        assert_eq!(url.origin().ascii_serialization(), "http://127.0.0.1:43210");
        assert!(url.query_pairs().any(|(k, v)| k == "state" && v == "app"));
        let code = url.query_pairs().find(|(k, _)| k == "code").unwrap().1.into_owned();
        let exchange =
            || http.post(format!("{server}/desktop-auth/exchange")).json(&serde_json::json!({"code":code})).send();
        let result = exchange().await.unwrap().json::<serde_json::Value>().await.unwrap();
        assert_eq!(result["targetUrl"], target);
        assert!(wa_server::jwt::verify("test", result["token"].as_str().unwrap()).is_ok());
        assert_eq!(exchange().await.unwrap().status(), 410);
        assert_eq!(callback(st, cookies).await.status(), 400);
    }

    // An explicit empty URL skipped Matrix above. Only missing or null claims inherit the server setting.
    userinfo.lock()["matrix_identity_provider"] = serde_json::json!("oidc");
    for (claim, host) in [
        (None, "matrix.test"),
        (Some(serde_json::Value::Null), "matrix.test"),
        (Some(serde_json::json!("https://tenant.test:8448/web/?old=1#tab")), "tenant.test:8448"),
    ] {
        if let Some(value) = claim {
            userinfo.lock()["matrix_url"] = value;
        } else {
            userinfo.lock().as_object_mut().unwrap().remove("matrix_url");
        }
        let (st, n, cookies) = login().await;
        *nonce.lock() = (n, false);
        let response = callback(st, cookies).await;
        assert_eq!(response.status(), 200);
        let html = response.text().await.unwrap();
        let target = html.split_once(r#"window.location.href = ""#).unwrap().1.split('"').next().unwrap();
        let target = reqwest::Url::parse(target).unwrap();
        assert_eq!(target.origin().ascii_serialization(), format!("https://{host}"));
        assert_eq!(target.path(), "/_matrix/client/v3/login/sso/redirect/oidc");
        assert_eq!(target.fragment(), None);
        assert_eq!(target.query_pairs().count(), 1);
        assert!(target.query_pairs().any(|(k, v)| k == "redirectUrl" && v == format!("{server}/matrix-callback")));
    }

    // An account without an address or a subject cannot be identified.
    for claims in [serde_json::json!({"username": "Al"}), serde_json::json!({"email": "", "sub": ""})] {
        let known = std::mem::replace(&mut *userinfo.lock(), claims);
        let (st, n, cookies) = login().await;
        *nonce.lock() = (n, false);
        let refused = callback(st, cookies).await;
        assert_eq!(refused.status(), 500);
        assert!(!refused.headers().contains_key("location"));
        assert_eq!(refused.text().await.unwrap(), "No email in the response");
        *userinfo.lock() = known;
    }

    // Another nonce, or a cookie the browser changed: refused.
    let (st, n, cookies) = login().await;
    *nonce.lock() = (n, true);
    assert_eq!(callback(st.clone(), cookies.clone()).await.status(), 500);
    let tampered = cookies.replacen("code_verifier=", "code_verifier=A", 1);
    nonce.lock().1 = false;
    assert_eq!(callback(st.clone(), tampered).await.status(), 400);
    // Without the state cookie: refused too.
    let no_state: Vec<&str> = cookies.split("; ").filter(|c| !c.starts_with("oidc_state=")).collect();
    assert_eq!(callback(st, no_state.join("; ")).await.status(), 400);
}

/// A provider whose access tokens expire: only `fresh` is accepted, and the refresh token `r1` gets it, rotated to
/// `rotated.token`. The dot cannot occur in the base64url envelope.
#[tokio::test]
async fn an_expired_openid_access_token_is_renewed_before_the_admin_call_with_fresh_claims_and_revoked_on_logout() {
    let (issuer, revoked) = expiring_provider().await;
    let (admin_url, seen) = fake_admin().await;
    let storage = storage_with(&["maps/test.wam"]);
    let vars = [
        ("SECRET_KEY", "test"),
        ("STORAGE_DIRECTORY", storage.as_str()),
        ("OPENID_CLIENT_ID", "c"),
        ("OPENID_CLIENT_ISSUER", issuer.as_str()),
        ("OPENID_ACCESS_TYPE", "offline"),
        ("ENABLE_MAP_EDITOR", "true"),
        ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
        ("PUSHER_URL", "http://play.test"),
    ];
    let serve = |with_admin: bool| {
        let config =
            Config::load(Env::new(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())).unwrap();
        let mut state = AppState::new(config);
        if with_admin {
            state.admin = Some(wa_server::admin_api::AdminApi::with(
                &admin_url,
                "tok",
                serde_json::json!({}),
                reqwest::Client::new(),
            ));
        }
        async move {
            let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let server = format!("http://{}", play.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(play, router(state)).await });
            server
        }
    };
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let play_uri = "http://play.test/~/maps/test.wam";
    let token = |access: &str, refresh: Option<&str>| {
        wa_server::jwt::create(
            "test",
            wa_server::jwt::Claims {
                identifier: "a@b.c".into(),
                access_token: Some(access.into()),
                username: Some("Old".into()),
                tags: Some(vec!["admin".into()]),
                encrypted_refresh_token: refresh.map(|r| wa_server::oidc::seal("test", r)),
                ..Default::default()
            },
        )
    };
    let me = |server: String, token: String| {
        let http = http.clone();
        async move {
            http.get(format!("{server}/me"))
                .query(&[("token", token.as_str()), ("playUri", play_uri)])
                .send()
                .await
                .unwrap()
        }
    };

    // The login asks Google-style providers for a refresh token.
    let local = serve(false).await;
    let login = http.get(format!("{local}/login-screen")).query(&[("playUri", play_uri)]).send().await.unwrap();
    assert!(login.headers()["location"].to_str().unwrap().contains("access_type=offline"));

    // Refused access token, no refresh token: the auth token is no good.
    assert_eq!(me(local.clone(), token("stale", None)).await.status(), 401);
    // Node OpenIDClient.encrypt("persistent") with the fixture secret and IV bytes 0..15.
    let legacy = wa_server::jwt::create(
        "test",
        wa_server::jwt::Claims {
            identifier: "a@b.c".into(),
            access_token: Some("stale".into()),
            encrypted_refresh_token: Some("000102030405060708090a0b0c0d0e0f::5e9858ad266488714fe54617abf80c2e".into()),
            ..Default::default()
        },
    );
    let migrated = me(local.clone(), legacy.clone()).await;
    assert_eq!(migrated.status(), 200);
    let info: serde_json::Value = migrated.json().await.unwrap();
    let claims = wa_server::jwt::verify("test", info["authToken"].as_str().unwrap()).unwrap();
    assert_eq!(claims.access_token.as_deref(), Some("fresh"));
    assert!(!claims.encrypted_refresh_token.unwrap().contains("::"));

    // With one: renewed, and the new auth token carries the provider's current claims, not the old tags.
    let r: serde_json::Value = me(local.clone(), token("stale", Some("r1"))).await.json().await.unwrap();
    let renewed = wa_server::jwt::verify("test", r["authToken"].as_str().unwrap()).unwrap();
    assert_eq!(renewed.access_token.as_deref(), Some("fresh"));
    assert_eq!((renewed.username.as_deref(), renewed.tags.clone()), (Some("New"), Some(vec!["member".to_owned()])));
    assert_eq!(r["tags"], serde_json::json!(["member"]));
    assert_eq!(r["canEdit"], false);
    let fresh = r["authToken"].as_str().unwrap().to_owned();
    let (member, _inbox) = bot_with_ids(&local, play_uri, "Alice", 100, 100, fresh, "tab", "connection").await;
    assert!(!member.joined.can_edit);
    assert!(!renewed.encrypted_refresh_token.as_deref().unwrap().contains("rotated.token"), "sealed, not in clear");

    for error in ["invalid_token", "invalid_grant"] {
        let response = me(local.clone(), token(error, Some("r1"))).await;
        assert_eq!(response.status(), 200, "{error}");
        let info: serde_json::Value = response.json().await.unwrap();
        assert_eq!(info["tags"], serde_json::json!(["member"]));
    }
    assert_eq!(me(local.clone(), token("invalid_request", Some("r1"))).await.status(), 401);

    // With an admin, it gets the renewed access token, not the expired one.
    let with_admin = serve(true).await;
    let r = me(with_admin, token("stale", Some("r1"))).await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<serde_json::Value>().await.unwrap()["tags"], serde_json::json!(["admin", "member"]));
    let asked = seen.lock().last().cloned().unwrap();
    assert!(asked.contains("accessToken=fresh"), "{asked}");

    // An empty access token skips revocation even when a refresh token is present.
    let empty_token = token("", Some("r1"));
    let out = http
        .get(format!("{local}/logout"))
        .query(&[("playUri", play_uri), ("token", empty_token.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(out.status(), 302);
    assert!(revoked.lock().is_empty());

    // Logout revokes the access token and the (rotated) refresh token.
    let renewed_token = wa_server::jwt::create("test", renewed);
    let out = http
        .get(format!("{local}/logout"))
        .query(&[("playUri", play_uri), ("token", renewed_token.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(out.status(), 302);
    assert_eq!(*revoked.lock(), ["token=fresh", "token=rotated.token&token_type_hint=refresh_token"]);

    // Without provider rotation, both the previous JWT and the migrated JWT revoke the same token.
    for (jwt, access) in [(legacy.as_str(), "stale"), (info["authToken"].as_str().unwrap(), "fresh")] {
        revoked.lock().clear();
        let out =
            http.get(format!("{local}/logout")).query(&[("playUri", play_uri), ("token", jwt)]).send().await.unwrap();
        assert_eq!(out.status(), 302);
        assert_eq!(
            *revoked.lock(),
            [format!("token={access}"), "token=persistent&token_type_hint=refresh_token".into()]
        );
    }
}

#[tokio::test]
async fn user_choices_validate_types_and_forward_only_logged_in_users_to_admin() {
    use serde_json::{Value, json};
    use wa_server::jwt::{Claims, create};

    let (tx, mut calls) = tokio::sync::mpsc::unbounded_channel();
    let admin = axum::Router::new().route(
        "/api/{action}",
        axum::routing::post(
            move |axum::extract::Path(action): axum::extract::Path<String>,
                  headers: axum::http::HeaderMap,
                  axum::Json(body): axum::Json<Value>| async move {
                use axum::http::StatusCode;
                use axum::response::IntoResponse;
                match body["name"].as_str() {
                    Some("forbidden") => (
                        StatusCode::FORBIDDEN,
                        axum::Json(json!({
                            "status":"error","type":"error","code":"NAME_DENIED","title":"Forbidden",
                            "subtitle":"Choose another name","details":"Try again","private":"omit"
                        })),
                    )
                        .into_response(),
                    Some("missing") => (StatusCode::NOT_FOUND, "internal diagnostics").into_response(),
                    Some("empty") => StatusCode::NOT_FOUND.into_response(),
                    Some("false") => (StatusCode::NOT_FOUND, axum::Json(false)).into_response(),
                    Some("unexpected") => StatusCode::OK.into_response(),
                    _ => {
                        tx.send((action, headers["authorization"].clone(), body)).unwrap();
                        StatusCode::NO_CONTENT.into_response()
                    }
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, admin).await });
    let mut state = AppState::new(Config::load(Env::new([("SECRET_KEY".into(), "test".into())].into())).unwrap());
    let http = reqwest::Client::new();
    state.admin = Some(wa_server::admin_api::AdminApi::with(
        &url,
        "test-admin",
        json!({"api/save-name":"v1", "api/save-textures":"v1"}),
        http.clone(),
    ));
    let play = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", play.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(play, router(state)).await });
    let token = |access: &str| {
        create("test", Claims { identifier: "alice".into(), access_token: Some(access.into()), ..Default::default() })
    };
    let room = "https://play.test/@/org/world/map";
    let request = |route: &str| http.post(format!("{server}/{route}")).header("Authorization", token("logged"));
    for (route, form, field, expected) in [
        ("save-name", "name=Ana+%26+Bob", "name", json!("Ana & Bob")),
        ("save-textures", "textures=blue&textures=green", "textures", json!(["blue", "green"])),
        ("save-companion-texture", "texture=cat", "texture", json!("cat")),
    ] {
        let response = request(route)
            .header("content-type", "application/x-www-form-urlencoded; charset=UTF-8")
            .body(format!("roomUrl={room}&{form}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 204);
        let (_, _, body) = calls.try_recv().unwrap();
        assert_eq!(body, json!({"playUri":room,"userIdentifier":"alice",(field):expected}));
    }
    for (charset, field, expected) in [
        ("ISO-8859-1", "Caf%E9+%26+Th%E9", "Café & Thé"),
        ("UTF-8", "Zo%C3%AB+%2B+%26+Ren%C3%A9", "Zoë + & René"),
        ("utf-8", "New%20Yo%ZZrk", "New%20Yo%ZZrk"),
        ("utf-8", "Caf%E9+%26+Th%E9", "Caf%E9 %26 Th%E9"),
    ] {
        let response = request("save-name")
            .header("content-type", format!("application/x-www-form-urlencoded; charset=\"{charset}\""))
            .body(format!("roomUrl={room}&name={field}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 204);
        let (_, _, body) = calls.try_recv().unwrap();
        assert_eq!(body["name"], expected);
    }
    for kind in ["application/json; charset=iso-8859-1", "application/x-www-form-urlencoded; charset=utf-16"] {
        let response =
            request("save-name").header("content-type", kind).body("name=ignored&roomUrl=room").send().await.unwrap();
        assert_eq!(response.status(), 415);
        assert!(calls.try_recv().is_err());
    }
    for request in [request("save-name"), request("save-name").header("content-type", "text/plain")] {
        let body = json!({"roomUrl":room,"name":"ignored"}).to_string();
        assert_eq!(request.body(body).send().await.unwrap().status(), 400);
        assert!(calls.try_recv().is_err());
    }
    let bad = request("save-textures").json(&json!({"textures":["blue",false]})).send().await.unwrap();
    assert_eq!(bad.status(), 400);
    assert_eq!(
        bad.json::<Value>().await.unwrap(),
        json!(["Parameter textures,1: Expected string, received boolean", "Parameter roomUrl: Required"])
    );
    let save = |name: &str| request("save-name").json(&json!({"roomUrl":room,"name":name}));
    let refused = save("forbidden").send().await.unwrap();
    assert_eq!(refused.status(), 403);
    assert_eq!(
        refused.json::<Value>().await.unwrap(),
        json!({
            "status":"error","type":"error","code":"NAME_DENIED","title":"Forbidden",
            "subtitle":"Choose another name","details":"Try again"
        })
    );
    for name in ["empty", "false"] {
        let response = save(name).send().await.unwrap();
        assert_eq!(response.status(), 404);
        assert_eq!(response.text().await.unwrap(), "An error occurred: 404 Not Found");
    }
    let missing = save("missing").send().await.unwrap();
    assert_eq!(missing.status(), 404);
    assert_eq!(missing.text().await.unwrap(), "An error occurred: 404 Request failed with status code 404");
    assert_eq!(save("unexpected").send().await.unwrap().status(), 500);
    for (action, field, valid, invalid) in [
        ("save-name", "name", json!("Alice"), json!(42)),
        ("save-textures", "textures", json!(["blue", "green"]), json!(["blue", false])),
        ("save-companion-texture", "texture", json!(null), json!([])),
        ("save-companion-texture", "texture", json!("cat"), json!(false)),
    ] {
        let array = http
            .post(format!("{server}/{action}"))
            .header("Authorization", token("logged"))
            .json(&json!([]))
            .send()
            .await
            .unwrap();
        assert_eq!(array.status(), reqwest::StatusCode::BAD_REQUEST);
        assert_eq!(array.json::<Value>().await.unwrap(), json!(["Parameter : Expected object, received array"]));
        let post = |access: &str, value: &Value| {
            http.post(format!("{server}/{action}"))
                .header("Authorization", token(access))
                .json(&json!({"roomUrl":room,(field):value,"userIdentifier":"other"}))
        };
        assert_eq!(post("logged", &invalid).send().await.unwrap().status(), 400);
        assert_eq!(post("", &valid).send().await.unwrap().status(), 204);
        assert!(calls.try_recv().is_err());
        assert_eq!(post("logged", &valid).send().await.unwrap().status(), 204);
        let (endpoint, auth, payload) = calls.try_recv().unwrap();
        assert_eq!(endpoint, action);
        assert_eq!(auth, "test-admin");
        assert_eq!(payload, json!({"playUri":room,"userIdentifier":"alice",(field):valid}));
    }
}

#[tokio::test]
async fn local_front_serves_versioned_pages_and_cached_files_without_a_proxy() {
    let dir = std::env::temp_dir().join(format!("wa-front-{}", uuid::Uuid::new_v4()));
    let root = dir.join("dist/public");
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::create_dir_all(root.join("static")).unwrap();
    std::fs::write(
        root.join("index.html"),
        r#"<meta name="wa-api-version" content="test"><title>{{title}}</title><script src="./assets/app.js"></script>"#,
    )
    .unwrap();
    std::fs::write(root.join("assets/app.js"), "fixture").unwrap();
    std::fs::write(root.join("static/icon.svg"), "<svg/>").unwrap();
    std::fs::write(root.join("iframe_api.js"), "api").unwrap();
    std::fs::write(root.join("robots.txt"), "robots").unwrap();
    std::fs::write(root.join("ready"), "static file").unwrap();
    std::fs::write(dir.join("outside.txt"), "outside").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("outside.txt"), root.join("static/link.txt")).unwrap();
    for maps in [dir.clone(), root.clone(), root.join("uploads")] {
        let vars = [
            ("SECRET_KEY", "test"),
            ("FRONT_ASSETS_DIRECTORY", root.to_str().unwrap()),
            ("STORAGE_DIRECTORY", maps.to_str().unwrap()),
        ];
        let errors =
            Config::load(Env::new(vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect())).unwrap_err();
        assert!(errors.iter().any(|e| e.contains("directories overlap")));
    }
    let (bad_server, _, incompatible) = start_state(&[
        ("SECRET_KEY", "test"),
        ("FRONT_ASSETS_DIRECTORY", root.to_str().unwrap()),
        ("API_VERSION_HASH", "other"),
    ])
    .await;
    wa_server::front::poll_template(incompatible.clone()).await;
    assert!(!incompatible.is_ready());
    assert_eq!(reqwest::get(format!("{bad_server}/ready")).await.unwrap().status(), 503);
    let (server, _, state) = start_state(&[
        ("SECRET_KEY", "test"),
        ("FRONT_ASSETS_DIRECTORY", root.to_str().unwrap()),
        ("ASSETS_INTERNAL_URL", "http://127.0.0.1:1"),
        ("API_VERSION_HASH", "test"),
    ])
    .await;
    assert!(state.config.assets_internal_url.is_none());
    assert!(!state.is_ready());
    wa_server::front::poll_template(state.clone()).await;
    assert!(state.is_ready());
    assert_eq!(reqwest::get(format!("{server}/ready")).await.unwrap().text().await.unwrap(), "ready");
    let client = reqwest::Client::new();
    let page = client.get(format!("{server}/_/global/maps.test/map.json")).send().await.unwrap().text().await.unwrap();
    assert!(page.contains("<title>WorkAdventure</title>") && page.contains(r#"src="/assets/app.js""#), "{page}");
    for (path, lifetime, body) in [
        ("assets/app.js?v=1", "public, max-age=31536000, immutable", "fixture"),
        ("static/icon.svg", "public, max-age=86400", "<svg/>"),
        ("iframe_api.js", "public, max-age=3600", "api"),
        ("robots.txt", "public, max-age=3600", "robots"),
    ] {
        let url = format!("{server}/{path}");
        let response = client.get(&url).send().await.unwrap();
        assert_eq!(response.status(), 200, "{path}");
        assert_eq!(response.headers()["cache-control"], lifetime);
        let tag = response.headers()["etag"].clone();
        assert_eq!(response.text().await.unwrap(), body);
        assert_eq!(client.get(&url).header("if-none-match", tag).send().await.unwrap().status(), 304);
        let head = client.head(&url).send().await.unwrap();
        assert_eq!(head.content_length().unwrap_or(0), 0);
        assert_eq!(head.headers()["content-length"], body.len().to_string());
    }
    let url = format!("{server}/assets/app.js");
    let range = || client.get(&url).header("range", "bytes=1-3");
    let partial = range().send().await.unwrap();
    assert_eq!(partial.status(), 206);
    let modified = partial.headers()["last-modified"].clone();
    let tag = partial.headers()["etag"].clone();
    assert_eq!(partial.text().await.unwrap(), "ixt");
    let current = range().header("if-range", &modified).send().await.unwrap();
    assert_eq!(current.status(), 206);
    assert_eq!(current.headers()["content-range"], "bytes 1-3/7");
    assert_eq!(current.text().await.unwrap(), "ixt");
    for validator in
        ["Thu, 01 Jan 1970 00:00:00 GMT", "Fri, 31 Dec 9999 23:59:59 GMT", tag.to_str().unwrap(), "\"old\"", "invalid"]
    {
        let full = range().header("if-range", validator).send().await.unwrap();
        assert_eq!(full.status(), 200, "{validator}");
        assert!(!full.headers().contains_key("content-range"));
        assert_eq!(full.headers()["last-modified"], modified);
        assert_eq!(full.text().await.unwrap(), "fixture");
    }
    let unchanged = range().header("if-none-match", tag).header("if-range", "invalid").send().await.unwrap();
    assert_eq!(unchanged.status(), 304);
    assert!(unchanged.bytes().await.unwrap().is_empty());
    for path in ["static/link.txt", "static/missing", "static/..%2f..%2foutside.txt", "%69ndex.html"] {
        assert_eq!(client.get(format!("{server}/{path}")).send().await.unwrap().status(), 404, "{path}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn authentication_routes_report_all_invalid_fields_before_contacting_the_provider() {
    let server = start().await;
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    // Zod measures strings in UTF-16 code units. The final emoji occupies two.
    let long_hint =
        format!("login-screen?login_hint={}%F0%9F%98%80&desktopCallbackUrl=a&desktopCallbackUrl=b", "a".repeat(319));
    for (path, expected) in [
        (
            "login-screen?desktop=no&manuallyTriggered=true&manuallyTriggered=true&providerId=a&providerId=b&login_hint=a&login_hint=b",
            serde_json::json!([
                "Parameter playUri: Required",
                "Parameter manuallyTriggered: Invalid literal value, expected \"true\"",
                "Parameter providerId: Expected string, received array",
                "Parameter login_hint: Expected string, received array",
                "Parameter desktop: Invalid literal value, expected \"true\""
            ]),
        ),
        (
            "matrix-callback?loginToken=a&loginToken=b&localpart=x&localpart=y&chatRoomId=1&chatRoomId=2",
            serde_json::json!([
                "Parameter loginToken: Expected string, received array",
                "Parameter chatRoomId: Expected string, received array",
                "Parameter localpart: Expected string, received array"
            ]),
        ),
        (
            "logout?redirect=a&redirect=b&desktop=false&desktopCallbackUrl=a&desktopCallbackUrl=b",
            serde_json::json!([
                "Parameter playUri: Required",
                "Parameter token: Required",
                "Parameter redirect: Expected string, received array",
                "Parameter desktop: Invalid literal value, expected \"true\"",
                "Parameter desktopCallbackUrl: Expected string, received array"
            ]),
        ),
        (
            "profile-callback?token=a&token=b",
            serde_json::json!(["Parameter token: Expected string, received array", "Parameter playUri: Required"]),
        ),
        (
            long_hint.as_str(),
            serde_json::json!([
                "Parameter playUri: Required",
                "Parameter login_hint: String must contain at most 320 character(s)",
                "Parameter desktopCallbackUrl: Expected string, received array"
            ]),
        ),
    ] {
        let response = http.get(format!("{server}/{path}")).send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST, "{path}");
        assert!(!response.headers().contains_key("set-cookie"));
        assert_eq!(response.json::<serde_json::Value>().await.unwrap(), expected, "{path}");
    }
}

#[tokio::test]
async fn me_prefers_the_saved_avatar_array_over_the_legacy_alias() {
    let server = start().await;
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    let http = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    let array = ("localStorageCharacterTextureIds[]", "male1");
    let alias = ("localStorageCharacterTextureIds", "male1");
    for (textures, valid) in [
        (vec![array], true),
        (vec![alias], true),
        (vec![("localStorageCharacterTextureIds", "stale"), array], true),
        (vec![array, alias], true),
        (vec![array, array], false),
    ] {
        let response = http
            .get(format!("{server}/me"))
            .query(&[("token", token.as_str()), ("playUri", "http://play.test/_/global/example.test/map.json")])
            .query(&textures)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["isCharacterTexturesValid"], valid, "{textures:?}");
        if valid {
            assert_eq!(body["characterTextures"][0]["id"], "male1");
        }
    }
}

#[tokio::test]
async fn me_and_map_report_missing_and_repeated_scalar_parameters_before_login() {
    use reqwest::StatusCode;
    use serde_json::json;
    let server = start().await;
    let http = reqwest::Client::new();
    for (path, errors) in [
        ("me", json!(["Parameter token: Required", "Parameter playUri: Required"])),
        (
            "map?authToken=a&authToken=b",
            json!(["Parameter playUri: Required", "Parameter authToken: Expected string, received array"]),
        ),
        (
            "me?token=a&token=b&playUri=c&playUri=d",
            json!([
                "Parameter token: Expected string, received array",
                "Parameter playUri: Expected string, received array"
            ]),
        ),
        (
            "me?token=a&playUri=b&localStorageCompanionTextureId=c&localStorageCompanionTextureId=d&chatID=e&chatID=f",
            json!([
                "Parameter localStorageCompanionTextureId: Expected string, received array",
                "Parameter chatID: Expected string, received array"
            ]),
        ),
    ] {
        let response = http.get(format!("{server}/{path}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.json::<serde_json::Value>().await.unwrap(), errors);
    }
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    let response = http
        .get(format!("{server}/me"))
        .query(&[
            ("token", token.as_str()),
            ("playUri", "http://play.test/_/global/example.test/map.json"),
            ("localStorageCharacterTextureIds[]", "a"),
            ("localStorageCharacterTextureIds[]", "b"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn pusher_cors_requires_an_explicit_origin_policy() {
    use reqwest::{Method, header};

    const CALLER: &str = "https://other.test";
    let http = reqwest::Client::new();
    for (policy, fixed) in [
        (None, None),
        (Some("*"), None),
        (Some("https://play.test"), Some("https://play.test")),
        (Some("https://PLAY.test:443/"), Some("https://play.test")),
        (Some("http://[::1]:8080/"), Some("http://[::1]:8080")),
    ] {
        let mut env = vec![("SECRET_KEY", "test")];
        if let Some(value) = policy {
            env.push(("ALLOWED_CORS_ORIGIN", value));
        }
        let server = start_with(&env).await.0;
        for (method, origin) in
            [(Method::GET, true), (Method::GET, false), (Method::OPTIONS, true), (Method::OPTIONS, false)]
        {
            let mut request = http.request(method.clone(), format!("{server}/server.json"));
            if origin {
                request = request.header(header::ORIGIN, CALLER);
                if method == Method::OPTIONS {
                    request = request.header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET");
                }
            }
            let response = request.send().await.unwrap();
            let headers = response.headers();
            let expected = if policy == Some("*") { origin.then_some(CALLER) } else { fixed };
            assert_eq!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).map(|h| h.to_str().unwrap()), expected);
            assert_eq!(
                headers.get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS).map(|h| h.to_str().unwrap()),
                policy.map(|_| "true")
            );
            assert_eq!(headers.get_all(header::VARY).iter().any(|h| h == "Origin"), policy.is_some());
            let preflight = policy.is_some() && method == Method::OPTIONS;
            assert_eq!(headers.contains_key(header::ACCESS_CONTROL_ALLOW_METHODS), preflight);
            assert_eq!(headers.contains_key(header::ACCESS_CONTROL_ALLOW_HEADERS), preflight);
            assert_eq!(response.status(), if preflight { 204 } else { 200 });
        }
    }
}

#[tokio::test]
async fn local_me_refuses_a_room_without_an_origin_instead_of_an_incomplete_profile() {
    let server = start().await;
    let http = reqwest::Client::new();
    let me = async |token: &str, play_uri: &str| {
        http.get(format!("{server}/me")).query(&[("token", token), ("playUri", play_uri)]).send().await.unwrap()
    };
    let token =
        wa_server::jwt::create("test", wa_server::jwt::Claims { identifier: "alice".into(), ..Default::default() });
    for play_uri in ["", "nowhere", "/_/global/maps.test/m.json"] {
        let response = me(&token, play_uri).await;
        assert_eq!(response.status(), 400, "{play_uri}");
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap(),
            serde_json::json!(["Parameter playUri: Invalid url"])
        );
        // The browser clears a rejected token on 401, so that answer comes first.
        let response = me("invalid", play_uri).await;
        assert_eq!(response.status(), 401, "{play_uri}");
        assert_eq!(response.text().await.unwrap(), "Invalid token");
    }
    let profile = me(&token, "http://play.test/_/global/maps.test/m.json").await;
    assert_eq!(profile.status(), 200);
    assert_eq!(profile.json::<serde_json::Value>().await.unwrap()["world"], "http://play.test");
}
