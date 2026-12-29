use super::*;
use profile::{profile_html, profile_image_url};

#[test]
fn matrix_sso_keeps_the_expected_account_in_the_nested_callback() {
    let target =
        matrix_sso_url("https://matrix.test/web/", "https://play.test:8443/app/?old=1#tab", None, Some("alice+work"))
            .unwrap();
    assert_eq!(target.path(), "/_matrix/client/v3/login/sso/redirect");
    let (_, callback) = target.query_pairs().next().unwrap();
    assert_eq!(callback, "https://play.test:8443/matrix-callback?localpart=alice%2Bwork");
    assert!(matrix_sso_url("file:///web", "https://play.test", None, None).is_none());
}

#[test]
fn cookies_round_trip_through_encoding() {
    let mut h = HeaderMap::new();
    let set = set_cookie("playUri", "http://play.x/_/g/m.json?a=1&b=2");
    let value = set.split(';').next().unwrap();
    h.insert(header::COOKIE, format!("other=1; {value}").parse().unwrap());
    assert_eq!(cookie(&h, "playUri").as_deref(), Some("http://play.x/_/g/m.json?a=1&b=2"));
    assert_eq!(cookie(&h, "missing"), None);
}

#[test]
fn profile_html_uses_only_the_five_required_entities() {
    let html = profile_html("https://identity.test/a?b=c`d", &serde_json::json!({ "email": "&<>\"'/=`" }));
    assert!(html.contains("&amp;&lt;&gt;&quot;&#39;/=`</p>"), "{html}");
    assert!(html.contains("https://identity.test/a?b=c`d</span>"), "{html}");
}

#[test]
fn profile_image_urls_allow_local_paths_and_only_http_schemes() {
    assert_eq!(profile_image_url(Some(" /avatar.png ")), "/avatar.png");
    assert_eq!(profile_image_url(Some(r"/\\host")), r"/\\host");
    assert_eq!(profile_image_url(Some(" https://EXAMPLE.test/avatar.png ")), "https://example.test/avatar.png");
    for invalid in [
        "//evil.test/image.png",
        "javascript:alert(1)",
        "data:image/png;base64,abc",
        "ftp://example.test/i.png",
        "http://[:::",
    ] {
        assert_eq!(profile_image_url(Some(invalid)), "/static/images/logo-WA-min.png", "{invalid}");
    }
    assert_eq!(profile_image_url(None), "/static/images/logo-WA-min.png");
}

#[test]
fn profile_page_escapes_claims_and_renders_empty_profile_text() {
    let html = profile_html(
        "https://identity.test",
        &serde_json::json!({
            "email": "a<&>\"'",
            "name": "<script>alert(1)</script>",
            "tags": ["admin&<"],
            "profile": "javascript:alert(1)"
        }),
    );
    assert!(html.contains("Profile validated by domain:"));
    assert!(html.contains("a&lt;&amp;&gt;&quot;&#39;"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("admin&amp;&lt;"));
    assert!(html.contains("src=\"/static/images/logo-WA-min.png\""));
    assert!(!html.contains("javascript:"));

    let empty = profile_html("https://identity.test", &serde_json::json!({}));
    assert!(empty.contains("No information about your profile provided 😱"));
}

#[tokio::test]
async fn only_http_200_supplies_openid_metadata_tokens_and_claims() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let metadata = serde_json::json!({
        "issuer": issuer, "authorization_endpoint": format!("{issuer}/auth"),
        "token_endpoint": format!("{issuer}/token"), "userinfo_endpoint": format!("{issuer}/userinfo")
    });
    let status = std::sync::Arc::new(parking_lot::Mutex::new(StatusCode::BAD_GATEWAY));
    let current = status.clone();
    let app = Router::new()
        .route("/.well-known/openid-configuration", get(move || async move { axum::Json(metadata) }))
        .route("/token", axum::routing::post(|| async { axum::Json(serde_json::json!({"access_token":"fixture"})) }))
        .route("/userinfo", get(|| async { axum::Json(serde_json::json!({"sub":"user"})) }))
        .layer(axum::middleware::map_response(move |mut response: Response| {
            *response.status_mut() = *current.lock();
            async move { response }
        }));
    tokio::spawn(axum::serve(listener, app).into_future());
    let state = oidc_state(&[("OPENID_CLIENT_ISSUER", &issuer)]);
    // A well-formed body on a failed discovery must never populate the cache.
    assert!(provider(&state).await.is_err());
    assert!(state.oidc_provider.lock().is_none());
    *status.lock() = StatusCode::OK;
    let p = provider(&state).await.unwrap();
    for code in
        [StatusCode::OK, StatusCode::CREATED, StatusCode::ACCEPTED, StatusCode::BAD_REQUEST, StatusCode::BAD_GATEWAY]
    {
        *status.lock() = code;
        let accepted = code == StatusCode::OK;
        assert_eq!(token_request(&state, &p, &[]).await.is_ok(), accepted, "{code}");
        assert_eq!(userinfo(&state, &p, "fixture", None).await.is_ok(), accepted, "{code}");
    }
}

#[tokio::test]
async fn a_token_answer_missing_a_token_is_not_logged() {
    // The code exchange gets no id_token, the renewal no access_token; userinfo refuses the old access token.
    let app = Router::new()
        .route(
            "/token",
            axum::routing::post(|body: String| async move {
                axum::Json(if body.contains("grant_type=authorization_code") {
                    serde_json::json!({"access_token": "leaked-access", "refresh_token": "leaked-refresh"})
                } else {
                    serde_json::json!({"id_token": "leaked-id", "refresh_token": "leaked-rotated"})
                })
            }),
        )
        .route("/userinfo", get(|| async { StatusCode::UNAUTHORIZED }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, app).into_future());
    let vars = [("SECRET_KEY", "s"), ("OPENID_CLIENT_ID", "client"), ("PUSHER_URL", "https://play.test")];
    let env = crate::config::Env::new(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
    let state = AppState::new(crate::config::Config::load(env).unwrap());
    let p = Provider {
        issuer: base.clone(),
        jwks_uri: None,
        authorization_endpoint: format!("{base}/auth"),
        token_endpoint: format!("{base}/token"),
        userinfo_endpoint: format!("{base}/userinfo"),
        revocation_endpoint: None,
        end_session_endpoint: None,
    };
    *state.oidc_provider.lock() = Some(p.clone());

    let Err(code) = exchange_code(&state, &p, "code", "verifier").await else { panic!("exchange accepted") };
    let claims = Claims {
        access_token: Some("old".into()),
        encrypted_refresh_token: Some(seal("s", "refresh")),
        ..Default::default()
    };
    let Err(renewal) = check_with_refresh(&state, &claims).await else { panic!("renewal accepted") };
    for e in [code, renewal] {
        assert!(!e.is_empty() && !e.contains("leaked"), "{e}");
    }
}

#[test]
fn domains_compare_hosts_only() {
    assert_eq!(crate::url::host_of("http://Play.X:8880/a").as_deref(), Some("play.x"));
    assert_eq!(crate::url::host_of("nope"), None);
}

#[tokio::test]
async fn same_domain_rejects_backslash_and_non_http_bypasses() {
    let config = crate::config::Config::load(crate::config::Env::new(
        [
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("PUSHER_URL".to_owned(), "https://play.example.com".to_owned()),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    let state = AppState::new(config);
    assert!(same_domain(&state, "https://play.example.com/room").await);
    for bypass in [
        r"https://evil.com\@play.example.com/steal",
        "https://evil.com%5C@play.example.com/steal",
        "javascript://play.example.com/x",
    ] {
        assert!(!same_domain(&state, bypass).await, "expected false for {bypass}");
    }
}

pub(super) fn oidc_state(extra: &[(&str, &str)]) -> AppState {
    let mut vars: std::collections::HashMap<String, String> = [
        ("SECRET_KEY", "test-secret"),
        ("PUSHER_URL", "https://play.example.com"),
        ("FRONT_URL", "https://play.example.com"),
        ("OPENID_CLIENT_ID", "wa-client"),
        ("OPENID_CLIENT_SECRET", "wa-secret"),
        ("OPENID_CLIENT_ISSUER", "https://idp.example.com"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    for (k, v) in extra {
        vars.insert((*k).to_owned(), (*v).to_owned());
    }
    AppState::new(crate::config::Config::load(crate::config::Env::new(vars)).unwrap())
}

#[test]
fn callback_strings_round_trip_without_literal_html_tags() {
    let value = "a\"b\\c\n</script>&";
    let encoded = js_string(value);
    assert!(!encoded.contains('<'));
    assert_eq!(serde_json::from_str::<String>(&encoded).unwrap(), value);
}

#[tokio::test]
async fn verify_id_token_rejects_hmac_when_client_secret_is_empty() {
    let state = oidc_state(&[("OPENID_CLIENT_SECRET", "")]);
    let provider = Provider {
        issuer: "https://idp.example.com".into(),
        authorization_endpoint: "https://idp.example.com/auth".into(),
        token_endpoint: "https://idp.example.com/token".into(),
        userinfo_endpoint: "https://idp.example.com/userinfo".into(),
        jwks_uri: None,
        revocation_endpoint: None,
        end_session_endpoint: None,
    };
    let token = crate::jwt::sign(
        "wa-secret",
        &serde_json::json!({
            "iss": "https://idp.example.com",
            "aud": "wa-client",
            "nonce": "n1",
            "exp": crate::jwt::now_secs() + 60,
        }),
    );
    verify_id_token(&oidc_state(&[]), &provider, &token, "n1").await.unwrap();
    let err = verify_id_token(&state, &provider, &token, "n1").await.unwrap_err();
    assert!(err.contains("non-empty client secret"), "{err}");
}

/// An RSA key as a provider holds it: it signs RS256 id_tokens and publishes its public half.
struct ProviderKey(aws_lc_rs::rsa::KeyPair);

impl ProviderKey {
    fn generate() -> Self {
        Self(aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048).unwrap())
    }

    fn jwk(&self, kid: &str) -> Value {
        use aws_lc_rs::signature::KeyPair;
        let public = self.0.public_key();
        serde_json::json!({
            "kty": "RSA", "kid": kid,
            "n": URL_SAFE_NO_PAD.encode(public.modulus().big_endian_without_leading_zero()),
            "e": URL_SAFE_NO_PAD.encode(public.exponent().big_endian_without_leading_zero()),
        })
    }

    fn id_token(&self, kid: Option<&str>, claims: Value) -> String {
        let mut payload = serde_json::json!({"aud": "wa-client", "nonce": "n1", "exp": crate::jwt::now_secs() + 60});
        payload.as_object_mut().unwrap().extend(claims.as_object().unwrap().clone());
        let mut header = serde_json::json!({"alg": "RS256"});
        if let Some(kid) = kid {
            header["kid"] = kid.into();
        }
        let encode = |part: &Value| URL_SAFE_NO_PAD.encode(part.to_string());
        let signed = format!("{}.{}", encode(&header), encode(&payload));
        let mut signature = vec![0; self.0.public_modulus_len()];
        let random = aws_lc_rs::rand::SystemRandom::new();
        self.0.sign(&aws_lc_rs::signature::RSA_PKCS1_SHA256, &random, signed.as_bytes(), &mut signature).unwrap();
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature))
    }
}

/// A provider that publishes these keys.
async fn provider_with_keys(issuer: &str, keys: Vec<Value>) -> Provider {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let set = serde_json::json!({ "keys": keys });
    let app = Router::new().route("/jwks", get(move || async move { axum::Json(set) }));
    tokio::spawn(axum::serve(listener, app).into_future());
    Provider {
        issuer: issuer.into(),
        jwks_uri: Some(format!("{base}/jwks")),
        authorization_endpoint: format!("{base}/auth"),
        token_endpoint: format!("{base}/token"),
        userinfo_endpoint: format!("{base}/userinfo"),
        revocation_endpoint: None,
        end_session_endpoint: None,
    }
}

#[tokio::test]
async fn a_multi_tenant_issuer_accepts_only_the_tenant_that_signed_the_user_in() {
    let key = ProviderKey::generate();
    // The issuers in Microsoft's discovery documents for common/v2.0, organizations/v2.0 and common.
    for (template, tenant_issuer) in [
        ("https://login.microsoftonline.com/{tenantid}/v2.0", "https://login.microsoftonline.com/contoso/v2.0"),
        ("https://sts.windows.net/{tenantid}/", "https://sts.windows.net/contoso/"),
    ] {
        let provider = provider_with_keys(template, vec![key.jwk("a")]).await;
        let state = oidc_state(&[]);
        let login =
            async |claims: Value| verify_id_token(&state, &provider, &key.id_token(Some("a"), claims), "n1").await;
        let accepted = login(serde_json::json!({"iss": tenant_issuer, "tid": "contoso"})).await;
        assert_eq!(accepted.unwrap()["tid"], "contoso");
        for refused in [
            serde_json::json!({"iss": tenant_issuer, "tid": "fabrikam"}),
            serde_json::json!({"iss": tenant_issuer}),
            serde_json::json!({"iss": template}),
            serde_json::json!({"tid": "contoso"}),
        ] {
            assert!(login(refused.clone()).await.is_err(), "{refused}");
        }
    }
}

#[tokio::test]
async fn a_single_tenant_issuer_ignores_the_tenant_claim() {
    let key = ProviderKey::generate();
    let provider = provider_with_keys("https://idp.example.com", vec![key.jwk("a")]).await;
    for (issuer, accepted) in [("https://idp.example.com", true), ("https://other.example.com", false)] {
        let token = key.id_token(Some("a"), serde_json::json!({"iss": issuer, "tid": "other"}));
        assert_eq!(verify_id_token(&oidc_state(&[]), &provider, &token, "n1").await.is_ok(), accepted, "{issuer}");
    }
}

#[tokio::test]
async fn unusable_provider_keys_do_not_block_a_login_signed_with_a_supported_key() {
    let key = ProviderKey::generate();
    let unsupported = |kid: &str| {
        [
            serde_json::json!({"kty": "EC", "crv": "secp256k1", "alg": "ES256K", "kid": kid, "x": "AA", "y": "AA"}),
            serde_json::json!({"kty": "OKP", "crv": "X25519", "use": "enc", "kid": kid, "x": "AA"}),
            serde_json::json!({"kty": "OKP", "crv": "Ed448", "use": "sig", "kid": kid, "x": "AA"}),
        ]
    };
    let mut others = unsupported("other").to_vec();
    others.push(key.jwk("rsa"));
    let mut same_kid = unsupported("rsa").to_vec();
    same_kid.extend([ProviderKey::generate().jwk("rsa"), key.jwk("rsa")]);
    let mut encryption = ProviderKey::generate().jwk("encryption");
    encryption["use"] = "enc".into();
    for (case, keys, kid) in [
        ("other key ids", others.clone(), Some("rsa")),
        ("no key id in the token", others, None),
        ("a shared key id", same_kid, Some("rsa")),
        ("an encryption key first", vec![encryption, key.jwk("rsa")], None),
    ] {
        let provider = provider_with_keys("https://idp.example.com", keys).await;
        let token = key.id_token(kid, serde_json::json!({"iss": "https://idp.example.com"}));
        let result = verify_id_token(&oidc_state(&[]), &provider, &token, "n1").await;
        assert!(result.is_ok(), "{case}: {result:?}");
    }
}

#[tokio::test]
async fn an_id_token_needs_a_signature_from_a_published_key_of_that_id() {
    let (published, stranger) = (ProviderKey::generate(), ProviderKey::generate());
    let provider = provider_with_keys("https://idp.example.com", vec![published.jwk("a")]).await;
    let claims = || serde_json::json!({"iss": "https://idp.example.com"});
    for token in [
        stranger.id_token(Some("a"), claims()),
        stranger.id_token(None, claims()),
        published.id_token(Some("b"), claims()),
    ] {
        assert!(verify_id_token(&oidc_state(&[]), &provider, &token, "n1").await.is_err());
    }
}

#[test]
fn login_button_prompt_defaults_by_issuer_and_merges_without_duplicates() {
    let google = oidc_state(&[
        ("OPENID_CLIENT_ISSUER", "https://accounts.google.com"),
        ("OPID_SCOPE", ""),
        ("OPID_UNRELATED", "ignored"),
    ]);
    assert_eq!(google.oidc.as_ref().unwrap().prompt, None);
    let legacy = oidc_state(&[("OPID_SCOPE", "openid")]);
    assert_eq!(legacy.oidc.as_ref().unwrap().prompt.as_deref(), Some("login"));
    assert_eq!(google.oidc.as_ref().unwrap().login_button_prompt, "select_account");
    let ms = oidc_state(&[("OPENID_CLIENT_ISSUER", "https://login.microsoftonline.com/common/v2.0")]);
    assert_eq!(ms.oidc.as_ref().unwrap().login_button_prompt, "select_account");
    let other = oidc_state(&[("OPENID_CLIENT_ISSUER", "https://keycloak.example.com/realms/wa")]);
    assert_eq!(other.oidc.as_ref().unwrap().login_button_prompt, "login");
    let merged =
        oidc_state(&[("OPENID_PROMPT", "consent login"), ("OPENID_LOGIN_BUTTON_PROMPT", "login select_account")]);
    assert_eq!(merged.oidc.as_ref().unwrap().login_button_prompt, "consent login select_account");
}

#[tokio::test]
async fn login_screen_sends_login_button_prompt_only_when_manually_triggered() {
    let state = oidc_state(&[("OPENID_PROMPT", "none")]);
    *state.oidc_provider.lock() = Some(Provider {
        issuer: "https://idp.example.com".into(),
        jwks_uri: None,
        authorization_endpoint: "https://idp.example.com/auth".into(),
        token_endpoint: "https://idp.example.com/token".into(),
        userinfo_endpoint: "https://idp.example.com/userinfo".into(),
        revocation_endpoint: None,
        end_session_endpoint: None,
    });
    let auto =
        login_screen(State(state.clone()), RawQuery(Some("playUri=https%3A%2F%2Fplay.example.com%2Froom".into())))
            .await;
    let auto_loc = auto.headers().get(header::LOCATION).unwrap().to_str().unwrap();
    assert!(auto_loc.contains("prompt=none"), "{auto_loc}");
    assert!(!auto_loc.contains("desktop="), "{auto_loc}");

    let manual = login_screen(
        State(state),
        RawQuery(Some("playUri=https%3A%2F%2Fplay.example.com%2Froom&manuallyTriggered=true".into())),
    )
    .await;
    let manual_loc = manual.headers().get(header::LOCATION).unwrap().to_str().unwrap();
    assert!(manual_loc.contains("prompt=none+login"), "{manual_loc}");
}

async fn assert_sign_in_recovery(response: Response) {
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(response.headers()[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/html"));
    assert!(!response.headers().contains_key(header::LOCATION));
    let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
    let page = std::str::from_utf8(&body).unwrap();
    assert!(page.contains("Sign-in failed"));
    assert!(page.contains("Start signing in again from WorkAdventure"));
}

#[tokio::test]
async fn expired_callbacks_explain_how_to_restart_sign_in() {
    let state = oidc_state(&[]);
    for cookie in ["", "playUri=", "playUri=https%3A%2F%2Fplay.example.com; desktopAuth=invalid"] {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, cookie.parse().unwrap());
        let callback =
            openid_callback(State(state.clone()), headers, RawQuery(Some("error=access_denied".into()))).await;
        assert_sign_in_recovery(callback).await;
    }
}

#[tokio::test]
async fn desktop_callbacks_accept_the_previous_cookie_only_for_its_original_room() {
    let state = oidc_state(&[]);
    let world = "https://play.example.com/room";
    let callback = "http://127.0.0.1:43210/auth/callback";
    let old = serde_json::json!(["previous", world, callback]);
    let marker = seal(&state.config.secret_key, &old.to_string());
    for (room, expected) in [("https://play.example.com/other", StatusCode::BAD_REQUEST), (world, StatusCode::FOUND)] {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("playUri={room}; oidc_state=previous; desktopAuth={marker}").parse().unwrap(),
        );
        let response =
            openid_callback(State(state.clone()), headers, RawQuery(Some("state=previous&error=access_denied".into())))
                .await;
        assert_eq!(response.status(), expected);
        if expected == StatusCode::FOUND {
            assert_eq!(response.headers()[header::LOCATION], format!("{callback}?error=access_denied"));
        }
    }
}

#[tokio::test]
async fn openid_callback_returns_to_world_or_desktop_on_login_required_and_access_denied() {
    let state = oidc_state(&[]);
    let mut web_headers = HeaderMap::new();
    web_headers.insert(header::COOKIE, "playUri=https%3A%2F%2Fplay.example.com%2Froom".parse().unwrap());
    let web_resp =
        openid_callback(State(state.clone()), web_headers, RawQuery(Some("error=login_required".into()))).await;
    assert_eq!(web_resp.status(), StatusCode::FOUND);
    assert_eq!(web_resp.headers().get(header::LOCATION).unwrap().to_str().unwrap(), "https://play.example.com/room");
    let cookies: Vec<&str> =
        web_resp.headers().get_all(header::SET_COOKIE).iter().map(|v| v.to_str().unwrap()).collect();
    assert!(cookies.iter().any(|c| c.starts_with("playUri=;")));
    assert!(cookies.iter().any(|c| c.starts_with("desktopAuth=;")));

    *state.oidc_provider.lock() = Some(Provider {
        issuer: "https://idp.example.com".into(),
        jwks_uri: None,
        authorization_endpoint: "https://idp.example.com/auth".into(),
        token_endpoint: "https://idp.example.com/token".into(),
        userinfo_endpoint: "https://idp.example.com/userinfo".into(),
        revocation_endpoint: None,
        end_session_endpoint: None,
    });
    let room = "playUri=https%3A%2F%2Fplay.example.com%2Froom";
    let login = |extra: String| login_screen(State(state.clone()), RawQuery(Some(format!("{room}&{extra}"))));
    assert_eq!(login("desktop=true".into()).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(login(format!("login_hint={}", "a".repeat(321))).await.status(), StatusCode::BAD_REQUEST);
    let callback = "http://127.0.0.1:43210/auth/callback/0123456789abcdef?state=app&error=old&error=older&code=stale&origin=old&matrixLoginToken=expired#finish";
    let cb: String = form_urlencoded::byte_serialize(callback.as_bytes()).collect();
    let auth = login(format!("desktop=true&desktopCallbackUrl={cb}&login_hint=a%2Bb%40example.com")).await;
    let url = reqwest::Url::parse(auth.headers()[header::LOCATION].to_str().unwrap()).unwrap();
    assert!(url.query_pairs().any(|(k, v)| k == "login_hint" && v == "a+b@example.com"));
    assert!(!url.query_pairs().any(|(k, _)| k.starts_with("desktop")));
    let oidc_state = url.query_pairs().find(|(k, _)| k == "state").unwrap().1;
    let mut desktop_headers = HeaderMap::new();
    let cookies = auth
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().split(';').next().unwrap())
        .collect::<Vec<_>>()
        .join("; ");
    desktop_headers.insert(header::COOKIE, cookies.parse().unwrap());
    let mismatch = openid_callback(
        State(state.clone()),
        desktop_headers.clone(),
        RawQuery(Some("error=access_denied&state=wrong".into())),
    )
    .await;
    assert_sign_in_recovery(mismatch).await;
    let ambiguous = openid_callback(
        State(state.clone()),
        desktop_headers.clone(),
        RawQuery(Some(format!("error=access_denied&state={oidc_state}&state=wrong"))),
    )
    .await;
    assert_sign_in_recovery(ambiguous).await;
    let desktop_resp = openid_callback(
        State(state),
        desktop_headers,
        RawQuery(Some(format!("error=access_denied&state={oidc_state}"))),
    )
    .await;
    assert_eq!(desktop_resp.status(), StatusCode::FOUND);
    assert_eq!(
        desktop_resp.headers().get(header::LOCATION).unwrap().to_str().unwrap(),
        "http://127.0.0.1:43210/auth/callback/0123456789abcdef?state=app&error=access_denied#finish"
    );
}

#[tokio::test]
async fn provider_logout_uses_the_verified_world_page_only_for_browser_callbacks() {
    use axum::extract::Query;
    use serde_json::json;
    use std::collections::HashMap;
    let (sent, mut lookups) = tokio::sync::mpsc::unbounded_channel();
    let api = Router::new()
        .route(
            "/api/domain/verify",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                if q["uri"].starts_with("https://tenant.test/") { StatusCode::OK } else { StatusCode::FORBIDDEN }
            }),
        )
        .route(
            "/api/map",
            get(move |Query(q): Query<HashMap<String, String>>| async move {
                let play = &q["playUri"];
                sent.send(play.clone()).unwrap();
                let page = match play.rsplit('/').next().unwrap() {
                    "provider" => "https://idp.example.com:443/logout",
                    "external" => "https://customer.test/thanks",
                    "invalid" => "javascript:invalid",
                    "error" => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
                    _ => "/bye?world=office",
                };
                axum::Json(json!({"group":null, "authenticationMandatory":true,"opidLogoutRedirectUrl":page}))
                    .into_response()
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(axum::serve(listener, api).into_future());
    let mut state = oidc_state(&[("OPENID_RP_INITIATED_LOGOUT", "true")]);
    state.admin = Some(crate::admin_api::AdminApi::with(
        &base,
        "test",
        json!({"api/domain/verify":"v1"}),
        reqwest::Client::new(),
    ));
    let callback = async |play: &str, cookies: &str, query: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, format!("playUri={play}{cookies}").parse().unwrap());
        let response = logout_callback(State(state.clone()), headers, RawQuery(Some(query.into()))).await;
        assert_eq!(response.headers().get_all(header::SET_COOKIE).iter().count(), 3);
        response.headers()[header::LOCATION].to_str().unwrap().to_owned()
    };
    let play = "https://tenant.test/room";
    let signed = "; logoutState=s";
    assert_eq!(callback(play, "", "").await, play);
    assert_eq!(callback(play, signed, "state=s&state=x").await, "https://play.example.com");
    assert_eq!(callback(play, signed, "state=x").await, "https://play.example.com");
    assert_eq!(callback("https://other.test/room", signed, "state=s").await, "https://play.example.com");
    let desktop =
        callback(play, "; logoutState=s; desktopLogoutCallbackUrl=http://localhost:8010/logout/callback", "state=s")
            .await;
    assert!(desktop.starts_with("http://localhost:8010/logout/callback?url="));
    assert!(lookups.try_recv().is_err());
    for (path, destination) in [
        ("room", "https://tenant.test/bye?world=office"),
        ("external", "https://customer.test/thanks"),
        ("provider", "https://tenant.test/provider"),
        ("invalid", "https://tenant.test/invalid"),
        ("error", "https://tenant.test/error"),
    ] {
        let play = format!("https://tenant.test/{path}");
        assert_eq!(callback(&play, signed, "state=s").await, destination);
        assert_eq!(lookups.try_recv().unwrap(), play);
    }
    server.abort();
}

#[tokio::test]
async fn custom_logout_replaces_duplicate_callbacks_even_without_oidc() {
    let state = oidc_state(&[("OPENID_CLIENT_ID", "")]);
    assert!(state.oidc.is_none());
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("playUri", "https://play.example.com/map")
        .append_pair("token", &jwt::create("test-secret", Claims { identifier: "u".into(), ..Default::default() }))
        .append_pair(
            "redirect",
            "https://customer.test/bye?post_logout_redirect_uri=old&keep=y&post_logout_redirect_uri=older#done",
        )
        .finish();
    let response = logout(State(state), HeaderMap::new(), RawQuery(Some(query))).await;
    assert_eq!(
        response.headers()[header::LOCATION],
        "https://customer.test/bye?keep=y&post_logout_redirect_uri=https%3A%2F%2Fplay.example.com%2Flogout-callback#done"
    );
}

#[tokio::test]
async fn logout_answers_an_error_instead_of_redirecting_for_a_token_this_server_did_not_sign() {
    let claims = |exp: u64| serde_json::json!({"identifier": "u@example.com", "exp": exp});
    let (past, future) = (jwt::now_secs() - 60, jwt::now_secs() + 60);
    for (token, accepted) in [
        (jwt::sign("test-secret", &claims(future)), true),
        (jwt::sign("test-secret", &claims(past)), true),
        (jwt::sign("other-secret", &claims(future)), false),
        (jwt::sign("other-secret", &claims(past)), false),
        (jwt::sign("test-secret", &serde_json::json!({"exp": future})), false),
        ("not-a-token".to_owned(), false),
        (String::new(), false),
    ] {
        for extra in [
            &[][..],
            &[("redirect", "https://customer.test/bye")],
            &[("desktop", "true"), ("desktopCallbackUrl", "http://localhost:8010/logout/callback")],
        ] {
            for client_id in ["", "wa-client"] {
                let state = oidc_state(&[("OPENID_CLIENT_ID", client_id)]);
                let query = form_urlencoded::Serializer::new(String::new())
                    .append_pair("playUri", "https://play.example.com/map")
                    .append_pair("token", &token)
                    .extend_pairs(extra)
                    .finish();
                let response = logout(State(state), HeaderMap::new(), RawQuery(Some(query))).await;
                let expected = if accepted { StatusCode::FOUND } else { StatusCode::UNAUTHORIZED };
                assert_eq!(response.status(), expected, "{token} {extra:?}");
                assert_eq!(response.headers().contains_key(header::LOCATION), accepted, "{token} {extra:?}");
            }
        }
    }
}

#[tokio::test]
async fn rp_initiated_logout_redirects_and_checks_state_when_enabled() {
    let disabled = oidc_state(&[]);
    assert!(!disabled.oidc.as_ref().unwrap().rp_initiated_logout);
    *disabled.oidc_provider.lock() = Some(Provider {
        issuer: "https://idp.example.com".into(),
        jwks_uri: None,
        authorization_endpoint: "https://idp.example.com/auth".into(),
        token_endpoint: "https://idp.example.com/token".into(),
        userinfo_endpoint: "https://idp.example.com/userinfo".into(),
        revocation_endpoint: None,
        end_session_endpoint: Some(
            "https://idp.example.com/logout?state=old&client_id=old&post_logout_redirect_uri=old".into(),
        ),
    });
    let tok = jwt::create("test-secret", Claims { identifier: "u@example.com".into(), ..Default::default() });
    let q = format!("playUri=https%3A%2F%2Fplay.example.com%2Froom&token={tok}");
    let resp_off = logout(State(disabled), HeaderMap::new(), RawQuery(Some(q.clone()))).await;
    assert_eq!(resp_off.headers().get(header::LOCATION).unwrap().to_str().unwrap(), "https://play.example.com/room");

    let enabled = oidc_state(&[("OPENID_RP_INITIATED_LOGOUT", "true")]);
    *enabled.oidc_provider.lock() = Some(Provider {
        issuer: "https://idp.example.com".into(),
        jwks_uri: None,
        authorization_endpoint: "https://idp.example.com/auth".into(),
        token_endpoint: "https://idp.example.com/token".into(),
        userinfo_endpoint: "https://idp.example.com/userinfo".into(),
        revocation_endpoint: None,
        end_session_endpoint: Some(
            "https://idp.example.com/logout?state=old&client_id=old&post_logout_redirect_uri=old".into(),
        ),
    });
    let mut h = HeaderMap::new();
    h.insert(header::COOKIE, "oidc_id_token=hint-tok".parse().unwrap());
    let resp_on = logout(State(enabled.clone()), h, RawQuery(Some(q.clone()))).await;
    enabled.oidc_provider.lock().as_mut().unwrap().end_session_endpoint = Some("invalid".into());
    let desktop = format!("{q}&desktop=true&desktopCallbackUrl=http://localhost:8010/logout/callback");
    let fallback = logout(State(enabled.clone()), HeaderMap::new(), RawQuery(Some(desktop.clone()))).await;
    assert!(
        fallback.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("http://localhost:8010/logout/callback?url=")
    );
    let custom = format!("{desktop}&redirect=https://customer.test/bye");
    let fallback = logout(State(enabled.clone()), HeaderMap::new(), RawQuery(Some(custom))).await;
    assert!(
        fallback.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .starts_with("https://customer.test/bye?post_logout_redirect_uri=")
    );
    assert_eq!(resp_on.status(), StatusCode::FOUND);
    let loc = resp_on.headers().get(header::LOCATION).unwrap().to_str().unwrap();
    assert!(loc.starts_with("https://idp.example.com/logout?"), "{loc}");
    assert!(loc.contains("id_token_hint=hint-tok"), "{loc}");
    assert!(loc.contains("client_id=wa-client"), "{loc}");
    assert!(loc.contains("post_logout_redirect_uri="), "{loc}");
    assert!(loc.contains("state="), "{loc}");
    assert!(!loc.contains("=old"), "{loc}");

    let mut bad_cb = HeaderMap::new();
    bad_cb
        .insert(header::COOKIE, "playUri=https%3A%2F%2Fplay.example.com%2Froom; logoutState=expected".parse().unwrap());
    let bad = logout_callback(State(enabled.clone()), bad_cb, RawQuery(Some("state=wrong".into()))).await;
    assert_eq!(bad.headers().get(header::LOCATION).unwrap().to_str().unwrap(), "https://play.example.com");

    let mut good_cb = HeaderMap::new();
    good_cb
        .insert(header::COOKIE, "playUri=https%3A%2F%2Fplay.example.com%2Froom; logoutState=expected".parse().unwrap());
    let good = logout_callback(State(enabled), good_cb, RawQuery(Some("state=expected".into()))).await;
    assert_eq!(good.headers().get(header::LOCATION).unwrap().to_str().unwrap(), "https://play.example.com/room");
}

#[test]
fn desktop_sign_in_has_one_fresh_code_and_no_previous_matrix_session() {
    let callback = "http://localhost:8080/auth/callback?code=x&state=app&origin=old&matrixLoginToken=x&matrixLocalPart=y&error=old&code=y#done";
    let target = desktop_auth_redirect(callback, &[("origin", "https://play.test"), ("code", "fresh")]).unwrap();
    assert_eq!(target, "http://localhost:8080/auth/callback?state=app&origin=https%3A%2F%2Fplay.test&code=fresh#done");
}

#[tokio::test]
async fn desktop_logout_callback_replaces_stale_world_urls_and_keeps_app_state() {
    let mut headers = HeaderMap::new();
    let callback = "http://localhost:8010/logout/callback?state=abc&url=old&url=older#done";
    let encoded: String = form_urlencoded::byte_serialize(callback.as_bytes()).collect();
    headers.insert(
        header::COOKIE,
        format!("playUri=https://play.example.com/world; desktopLogoutCallbackUrl={encoded}").parse().unwrap(),
    );
    let response = logout_callback(State(oidc_state(&[])), headers, RawQuery(None)).await;
    assert_eq!(
        response.headers()[header::LOCATION],
        "http://localhost:8010/logout/callback?state=abc&url=https%3A%2F%2Fplay.example.com%2Fworld#done"
    );
    assert_eq!(
        desktop_logout_redirect(None, "https://play.example.com/world"),
        "workadventure://join?url=https%3A%2F%2Fplay.example.com%2Fworld"
    );
}

#[tokio::test]
async fn desktop_matrix_callback_keeps_the_loopback_state_and_code() {
    let state = oidc_state(&[]);
    let target = "http://127.0.0.1:1234/auth/callback?state=xyz&code=single";
    let sealed = seal(&state.config.secret_key, &format!("{target}&matrixLoginToken=old&matrixLocalPart=bob#done"));
    let mut h = HeaderMap::new();
    h.insert(header::COOKIE, format!("playUri=https://play.example.com; desktopMatrix={sealed}").parse().unwrap());
    let anonymous = matrix_callback(State(state.clone()), h.clone(), RawQuery(Some("loginToken=tok456".into()))).await;
    h.insert(header::COOKIE, format!("desktopMatrix={sealed}").parse().unwrap());
    assert_eq!(anonymous.headers()[header::LOCATION], format!("{target}&matrixLoginToken=tok456#done"));
    let response = matrix_callback(State(state), h, RawQuery(Some("loginToken=tok123&localpart=alice".into()))).await;
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response.headers()[header::LOCATION].to_str().unwrap(),
        format!("{target}&matrixLoginToken=tok123&matrixLocalPart=alice#done")
    );
}

#[tokio::test]
async fn browser_matrix_callback_requires_a_destination() {
    let response =
        matrix_callback(State(oidc_state(&[])), HeaderMap::new(), RawQuery(Some("loginToken=tok123".into()))).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!response.headers().contains_key(header::LOCATION));
    let body = axum::body::to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(body, "Missing playUri in cookies");
}

#[tokio::test]
async fn matrix_callback_forwards_localpart_as_matrix_local_part() {
    let mut h = HeaderMap::new();
    h.insert(header::COOKIE, "playUri=https%3A%2F%2Fplay.example.com%2Froom%3Flang%3Dfr%23door".parse().unwrap());
    let resp = matrix_callback(
        State(oidc_state(&[])),
        h,
        RawQuery(Some("loginToken=tok123&localpart=alice&chatRoomId=chat".into())),
    )
    .await;
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    assert!(text.contains("?lang=fr&matrixLoginToken=tok123&matrixLocalPart=alice&chatRoomId=chat#door"), "{text}");
    assert!(text.contains("matrixLocalPart=alice"), "{text}");
}
