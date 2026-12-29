//! OpenID Connect login (AuthenticateController + OpenIDClient): authorization code flow with PKCE, then the
//! optional Matrix single sign-on hop, logout and token revocation.
//!
//! The ID token is verified as OIDC Core 3.1.3.7 asks: signature (the provider's JWKS, or the client secret for an
//! HMAC one), `iss` (the discovered issuer), `aud` (this client), `exp`, and the `nonce` this server sent. The PKCE
//! verifier and the nonce travel in one HttpOnly cookie sealed with AES-256-GCM under a key derived from
//! SECRET_KEY: unreadable and unforgeable by the browser. The provider's refresh token, if it sends one, is sealed
//! the same way into the auth token, whose payload the browser can read.

mod config;
mod crypto;
mod desktop;
mod profile;

use std::time::Duration;

use axum::Router;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::error::{ApiError, ErrorReport};
use crate::front::{ScalarQuery, query_pairs};
use crate::jwt::{self, Claims};

pub use config::{OidcConfig, Provider};
use config::{basic_auth, identity, provider, same_domain, token_request};
pub use crypto::seal;
use crypto::{clear_cookie, clear_cookie_at, cookie, random_token, set_cookie, set_cookie_at, unseal};
pub(crate) use desktop::Codes as DesktopCodes;
use profile::{profile, profile_callback};

const ID_TOKEN_COOKIE: &str = "oidc_id_token";
const ID_TOKEN_COOKIE_MAX_LENGTH: usize = 3000;
const ID_TOKEN_COOKIE_MAX_AGE_SECS: u64 = 30 * 24 * 3600;

/// Validates the desktop app's loopback callback URL (`http://127.0.0.1|localhost/...`), matching
/// `DesktopCallbackUrl.ts`. Returns `None` for any other URL so callers fall back safely.
pub(super) fn normalize_desktop_callback_url(value: &str) -> Option<String> {
    let url = reqwest::Url::parse(value).ok()?;
    if url.scheme() != "http" || !matches!(url.host_str(), Some("127.0.0.1" | "localhost")) {
        return None;
    }
    let segments: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    let valid_kind = matches!(segments.first().copied(), Some("auth" | "logout"));
    let valid_action = segments.get(1).copied() == Some("callback");
    let valid_tail = match segments.len() {
        2 => true,
        3 => {
            let secret = segments[2];
            (16..=128).contains(&secret.len())
                && secret.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }
        _ => false,
    };
    if valid_kind && valid_action && valid_tail { Some(url.into()) } else { None }
}

fn desktop_logout_redirect(desktop_callback_url: Option<&str>, play_uri: &str) -> String {
    desktop_callback_url
        .and_then(normalize_desktop_callback_url)
        .and_then(|url| http_url_with_params(&url, &[("url", play_uri)]))
        .unwrap_or_else(|| {
            let query = form_urlencoded::Serializer::new(String::new()).append_pair("url", play_uri).finish();
            format!("workadventure://join?{query}")
        })
}

fn js_string(value: &str) -> String {
    serde_json::to_string(value).expect("string serialization").replace('<', "\\u003c")
}

fn matrix_sso_url(matrix: &str, pusher: &str, provider: Option<&str>, localpart: Option<&str>) -> Option<reqwest::Url> {
    let mut callback = reqwest::Url::parse(pusher).ok()?.join("/matrix-callback").ok()?;
    let mut target = reqwest::Url::parse(matrix).ok()?.join("/_matrix/client/v3/login/sso/redirect").ok()?;
    if !matches!(target.scheme(), "http" | "https") || !matches!(callback.scheme(), "http" | "https") {
        return None;
    }
    if let Some(localpart) = localpart {
        callback.query_pairs_mut().append_pair("localpart", localpart);
    }
    if let Some(provider) = provider {
        target.path_segments_mut().ok()?.push(provider);
    }
    target.query_pairs_mut().append_pair("redirectUrl", callback.as_str());
    Some(target)
}

fn redirect(to: &str, cookies: &[String]) -> Response {
    let mut r = (StatusCode::FOUND, [(header::LOCATION, to.to_owned())]).into_response();
    for c in cookies {
        if let Ok(v) = c.parse() {
            r.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    r
}

/// The id_token: signed by the provider, for this client, not expired, carrying the nonce of this login.
async fn verify_id_token(state: &AppState, p: &Provider, id_token: &str, nonce: &str) -> Result<Value, String> {
    use jsonwebtoken::{Algorithm, DecodingKey, Validation};
    let oidc = state.oidc.as_ref().ok_or("OpenID is not configured")?;
    let header = jsonwebtoken::decode_header(id_token).map_err(|e| e.to_string())?;
    let keys = if matches!(header.alg, Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512) {
        if oidc.client_secret.is_empty() {
            return Err("HMAC id_token requires a non-empty client secret".into());
        }
        vec![DecodingKey::from_secret(oidc.client_secret.as_bytes())]
    } else {
        let uri = p.jwks_uri.as_deref().ok_or("no jwks_uri")?;
        config::provider_json::<config::KeySet>(state.http.get(uri), "key set").await?.candidates(header.kid.as_deref())
    };
    let mut v = Validation::new(header.alg);
    v.set_audience(&[&oidc.client_id]);
    v.set_required_spec_claims(&["exp", "iss", "aud"]);
    v.leeway = 60;
    // Like openid-client, try each candidate: key ids are optional and not always unique.
    let mut failure = "no key of the JWKS matches the id_token".to_owned();
    let claims = keys
        .iter()
        .find_map(|key| match jsonwebtoken::decode::<Value>(id_token, key, &v) {
            Ok(token) => Some(token.claims),
            Err(e) => {
                failure = format!("{e} (header alg {:?}, kid {:?})", header.alg, header.kid);
                None
            }
        })
        .ok_or(failure)?;
    let issuer = p.issuer_for(&claims).ok_or("the id_token names no tenant")?;
    if claims["iss"].as_str() != Some(issuer.as_str()) {
        return Err("the id_token's issuer is not this provider".into());
    }
    if claims["nonce"].as_str() != Some(nonce) {
        return Err("the id_token's nonce is not this login's".into());
    }
    Ok(claims)
}

async fn login_screen(State(state): State<AppState>, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let play_uri = query.required("playUri");
    let manual = query.optional_true("manuallyTriggered");
    let room = query.optional("chatRoomId");
    let provider_id = query.optional("providerId");
    let login_hint = query.optional_bounded("login_hint", 320);
    let desktop = query.optional_true("desktop");
    let desktop_url = query.optional("desktopCallbackUrl");
    if let Err(errors) = query.finish() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    if !same_domain(&state, play_uri).await {
        return (StatusCode::FORBIDDEN, "Unauthorized domain in playUri").into_response();
    }
    let desktop_callback = if desktop {
        let Some(callback) = desktop_url.and_then(normalize_desktop_callback_url) else {
            return (StatusCode::BAD_REQUEST, "Invalid desktopCallbackUrl").into_response();
        };
        Some(callback)
    } else {
        None
    };
    let (Some(oidc), Ok(p)) = (state.oidc.as_ref(), provider(&state).await) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "OpenID provider unavailable").into_response();
    };
    if !oidc.scope.contains("email") || !oidc.scope.contains("openid") {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Invalid scope, 'email' and 'openid' are required").into_response();
    }
    let verifier = random_token();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let oidc_state = uuid::Uuid::new_v4().to_string();
    let nonce = random_token();
    let (desktop_cookie, play_cookie) = match desktop_callback {
        Some(callback) => {
            // A long or percent-encoded room URL can exceed a browser's per-cookie limit.
            let login = desktop::Login { play_uri: play_uri.to_owned(), callback };
            if state.desktop_codes.logins.put(&oidc_state, login).await.is_err() {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let marker = seal(&state.config.secret_key, &oidc_state);
            (set_cookie_at("desktopAuth", &marker, "/", desktop::LOGIN_SECONDS, true), clear_cookie("playUri"))
        }
        None => (clear_cookie("desktopAuth"), set_cookie("playUri", play_uri)),
    };
    let mut params = form_urlencoded::Serializer::new(String::new());
    params
        .append_pair("client_id", &oidc.client_id)
        .append_pair("scope", &oidc.scope)
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", &oidc.redirect_url)
        .append_pair("state", &oidc_state)
        .append_pair("nonce", &nonce)
        .append_pair("playUri", play_uri);
    let prompt = if manual { Some(oidc.login_button_prompt.as_str()) } else { oidc.prompt.as_deref() };
    if let Some(prompt) = prompt {
        params.append_pair("prompt", prompt);
    }
    if let Some(access_type) = &oidc.access_type {
        params.append_pair("access_type", access_type);
    }
    for (key, value) in [
        ("login_hint", login_hint),
        ("manuallyTriggered", manual.then_some("true")),
        ("chatRoomId", room),
        ("providerId", provider_id),
    ] {
        if let Some(value) = value {
            params.append_pair(key, value);
        }
    }
    let scopes: Vec<&str> = pairs
        .iter()
        .filter(|(k, _)| k == "providerScopes" || k == "providerScopes[]")
        .map(|(_, v)| v.as_str())
        .collect();
    if !scopes.is_empty() {
        params.append_pair("providerScopes", &scopes.join(","));
    }
    params.append_pair("code_challenge", &challenge).append_pair("code_challenge_method", "S256");
    let sep = if p.authorization_endpoint.contains('?') { '&' } else { '?' };
    redirect(
        &format!("{}{sep}{}", p.authorization_endpoint, params.finish()),
        &[
            set_cookie(
                "code_verifier",
                &seal(&state.config.secret_key, &serde_json::json!([verifier, nonce]).to_string()),
            ),
            desktop_cookie,
            set_cookie("oidc_state", &oidc_state),
            play_cookie,
        ],
    )
}

/// Only an explicit token refusal warrants a refresh.
#[derive(Debug)]
enum UserinfoError {
    Refused,
    Failed(String),
}

impl std::fmt::Display for UserinfoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused => f.write_str("userinfo refused the access token"),
            Self::Failed(e) => f.write_str(e),
        }
    }
}

/// The provider's claims for an access token.
async fn userinfo(
    state: &AppState,
    p: &Provider,
    access_token: &str,
    play_uri: Option<&str>,
) -> Result<Value, UserinfoError> {
    let mut req = state.http.get(&p.userinfo_endpoint).bearer_auth(access_token).timeout(Duration::from_secs(50));
    if let Some(uri) = play_uri {
        req = req.query(&[("playUri", uri)]);
    }
    let r = req.send().await.map_err(|_| UserinfoError::Failed("userinfo request failed".into()))?;
    if r.status() == StatusCode::UNAUTHORIZED {
        return Err(UserinfoError::Refused);
    }
    let status = r.status();
    if status != StatusCode::OK {
        if let Ok(body) = r.json::<Value>().await
            && matches!(body["error"].as_str(), Some("invalid_token" | "invalid_grant"))
        {
            return Err(UserinfoError::Refused);
        }
        return Err(UserinfoError::Failed(format!("userinfo answered {status}")));
    }
    r.json().await.map_err(|_| UserinfoError::Failed("invalid userinfo response".into()))
}

/// The access token, the id_token, and the refresh token if the provider gives one.
async fn exchange_code(
    state: &AppState,
    p: &Provider,
    code: &str,
    verifier: &str,
) -> Result<(String, String, Option<String>), String> {
    let oidc = state.oidc.as_ref().ok_or("OpenID is not configured")?;
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", oidc.redirect_url.as_str()),
        ("code_verifier", verifier),
    ];
    let tokens = token_request(state, p, &form).await?;
    let text = |k: &str| tokens[k].as_str().map(str::to_owned);
    // The answer itself is never in the error: it holds the tokens that did come.
    match (text("access_token"), text("id_token")) {
        (Some(access), Some(id)) => Ok((access, id, text("refresh_token"))),
        (None, _) => Err("the token answer has no access_token".into()),
        (Some(_), None) => Err("the token answer has no id_token".into()),
    }
}

fn html(body: String, cookies: &[String]) -> Response {
    let mut r = ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response();
    for c in cookies {
        if let Ok(v) = c.parse() {
            r.headers_mut().append(header::SET_COOKIE, v);
        }
    }
    r
}

fn sign_in_recovery() -> Response {
    let page = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>WorkAdventure sign-in</title></head>
<body><h1>Sign-in failed</h1>
<p>The sign-in session has expired or could not be found. Start signing in again from WorkAdventure.</p>
</body></html>"#;
    (StatusCode::BAD_REQUEST, [(header::CACHE_CONTROL, "no-store")], axum::response::Html(page)).into_response()
}

async fn openid_callback(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    // Provider errors may include URLs or token metadata. Only report fixed stage descriptions.
    let fail = |message: &'static str| {
        tracing::error!(message);
        let response = (StatusCode::INTERNAL_SERVER_ERROR, "An error occurred while connecting to OpenID Provider");
        ApiError::new(response.into_response(), ErrorReport::new("OpenIdCallbackError", message, "pusher.error"))
            .into_response()
    };
    let pairs = query_pairs(q.as_deref());
    let get = |k: &str| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    if pairs.iter().filter(|(key, _)| key == "state").count() > 1 {
        return sign_in_recovery();
    }
    let (play_uri, desktop_cb) = if let Some(marker) = cookie(&headers, "desktopAuth") {
        let Some(expected) = cookie(&headers, "oidc_state").filter(|s| !s.is_empty()) else {
            return sign_in_recovery();
        };
        if get("state").as_ref() != Some(&expected) {
            return sign_in_recovery();
        }
        let Some(binding) = unseal(&state.config.secret_key, &marker) else {
            return sign_in_recovery();
        };
        if binding == expected {
            match state.desktop_codes.logins.take(&expected).await {
                Ok(Some(login)) => (login.play_uri, Some(login.callback)),
                Ok(None) => return sign_in_recovery(),
                Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        } else {
            // Accept in-flight sign-ins from the previous Rust server during a rolling update.
            let Ok([previous, world, callback]) = serde_json::from_str::<[String; 3]>(&binding) else {
                return sign_in_recovery();
            };
            if previous != expected || cookie(&headers, "playUri").as_ref() != Some(&world) {
                return sign_in_recovery();
            }
            (world, Some(callback))
        }
    } else {
        let Some(world) = cookie(&headers, "playUri").filter(|s| !s.is_empty()) else {
            return sign_in_recovery();
        };
        (world, None)
    };
    // When the user chooses "Anonymous" or refuses consent, return them to the world (or the desktop callback)
    // without a token instead of returning 500.
    if let Some(error) = get("error")
        && matches!(error.as_str(), "login_required" | "access_denied")
    {
        let cleared = [
            clear_cookie("code_verifier"),
            clear_cookie("oidc_state"),
            clear_cookie("playUri"),
            clear_cookie("desktopAuth"),
        ];
        let target = match desktop_cb {
            Some(cb) => {
                let Some(url) = desktop_auth_redirect(&cb, &[("error", &error)]) else {
                    return sign_in_recovery();
                };
                url
            }
            None => play_uri,
        };
        return redirect(&target, &cleared);
    }
    let sealed = cookie(&headers, "code_verifier").and_then(|c| unseal(&state.config.secret_key, &c));
    let flow: Option<(String, String)> = sealed.and_then(|s| serde_json::from_str(&s).ok());
    let Some(oidc) = state.oidc.as_ref() else { return fail("OpenID is not configured") };
    let Some((verifier, nonce)) = flow else { return sign_in_recovery() };
    // The state must come back, and be this browser's.
    let Some(expected) = cookie(&headers, "oidc_state").filter(|s| !s.is_empty()) else {
        return sign_in_recovery();
    };
    if get("state").as_ref() != Some(&expected) {
        return sign_in_recovery();
    }
    let Some(code) = get("code").filter(|s| !s.is_empty()) else {
        return sign_in_recovery();
    };
    let Ok(p) = provider(&state).await else {
        return fail("OpenID provider metadata unavailable");
    };
    let Ok((access_token, id_token, refresh_token)) = exchange_code(&state, &p, &code, &verifier).await else {
        return fail("OpenID code exchange failed");
    };
    let Ok(id_claims) = verify_id_token(&state, &p, &id_token, &nonce).await else {
        return fail("OpenID identity token rejected");
    };
    let matrix_local_part = id_claims["matrix_local_part"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let Ok(info) = userinfo(&state, &p, &access_token, Some(&play_uri)).await else {
        return fail("OpenID userinfo failed");
    };
    let text = |k: &str| info[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let Some(email) = text("email").or_else(|| text("sub")) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "No email in the response").into_response();
    };
    let (username, locale, tags) = identity(oidc, &info);
    let token = jwt::create(
        &state.config.secret_key,
        Claims {
            identifier: email.clone(),
            access_token: Some(access_token),
            username,
            locale,
            tags,
            matrix_user_id: Some(email.replacen('@', "_", 1)),
            encrypted_refresh_token: refresh_token.map(|r| seal(&state.config.secret_key, &r)),
        },
    );
    let mut consumed = vec![clear_cookie("code_verifier"), clear_cookie("oidc_state")];
    if oidc.rp_initiated_logout && id_token.len() <= ID_TOKEN_COOKIE_MAX_LENGTH {
        consumed.push(set_cookie_at(
            ID_TOKEN_COOKIE,
            &id_token,
            &oidc.id_token_cookie_path,
            ID_TOKEN_COOKIE_MAX_AGE_SECS,
            true,
        ));
    }
    let matrix = info["matrix_url"]
        .as_str()
        .or_else(|| state.config.raw.get("MATRIX_PUBLIC_URI").map(String::as_str))
        .filter(|url| !url.is_empty());
    consumed.push(clear_cookie("desktopAuth"));
    if let Some(callback) = desktop_cb {
        let payload = desktop::Payload { token: token.clone(), target_url: play_uri.clone() };
        let Ok(code) = state.desktop_codes.issue(payload).await else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let Ok(pusher) = reqwest::Url::parse(&state.config.pusher_url) else {
            return fail("Invalid pusher URL for desktop sign-in");
        };
        let origin = pusher.origin().ascii_serialization();
        let Some(target) = desktop_auth_redirect(&callback, &[("origin", &origin), ("code", &code)]) else {
            return sign_in_recovery();
        };
        if matrix.is_none() {
            consumed.push(clear_cookie("playUri"));
            return redirect(&target, &consumed);
        }
        consumed.push(set_cookie_at("desktopMatrix", &seal(&state.config.secret_key, &target), "/", 300, true));
    } else {
        consumed.push(clear_cookie("desktopMatrix"));
    }
    if let Some(matrix) = matrix {
        // The token can be larger than a cookie: it goes through localStorage.
        let Some(target) = matrix_sso_url(
            matrix,
            &state.config.pusher_url,
            text("matrix_identity_provider").as_deref(),
            matrix_local_part.as_deref(),
        ) else {
            return fail("Invalid Matrix sign-in URL");
        };
        return html(
            format!(
                "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n    <script>\n        // The authToken can be bigger than the cookie limit max size so we need to use localStorage to store it.\n        window.localStorage.setItem(\"authToken\", {token});\n\n        window.location.href = {target};\n    </script>\n</head>\n<body>\n</body>\n</html>",
                token = js_string(&token),
                target = js_string(target.as_str()),
            ),
            &consumed,
        );
    }
    consumed.push(clear_cookie("playUri"));
    let Some(target) = http_url_with_params(&play_uri, &[("token", &token)]) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    redirect(&target, &consumed)
}

async fn matrix_callback(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let login_token = query.required("loginToken");
    let room = query.optional("chatRoomId");
    let local = query.optional("localpart");
    if let Err(errors) = query.finish() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    let mut params = vec![("matrixLoginToken", login_token)];
    if let Some(name) = local.filter(|name| !name.is_empty()) {
        params.push(("matrixLocalPart", name));
    }
    if let Some(sealed) = cookie(&headers, "desktopMatrix") {
        let Some(callback) = unseal(&state.config.secret_key, &sealed)
            .and_then(|url| normalize_desktop_callback_url(&url))
            .and_then(|url| replace_http_query(&url, &params, &["matrixLocalPart"]))
        else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        return redirect(&callback, &[clear_cookie("playUri"), clear_cookie("desktopMatrix")]);
    }
    let Some(play_uri) = cookie(&headers, "playUri") else {
        return (StatusCode::BAD_REQUEST, "Missing playUri in cookies").into_response();
    };
    if let Some(room) = room.filter(|room| !room.is_empty()) {
        params.push(("chatRoomId", room));
    }
    let Some(play) = http_url_with_params(&play_uri, &params) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let play = js_string(&play);
    html(
        format!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n    <script>\n        // The authToken can be bigger than the cookie limit max size so we need to use localStorage to store it.\n        const token = window.localStorage.getItem(\"authToken\");\n\n        const playUrl = new URL({play});\n        playUrl.searchParams.set(\"token\", token);\n\n\n        window.location.href = playUrl.toString();\n    </script>\n</head>\n<body>\n</body>\n</html>"
        ),
        &[clear_cookie("playUri"), clear_cookie("authToken")],
    )
}

/// Replace provider-controlled parameters once while preserving unrelated query pairs and fragments.
fn http_url_with_params(raw: &str, params: &[(&str, &str)]) -> Option<String> {
    replace_http_query(raw, params, &[])
}

// Electron treats a callback with a code as a successful login, even when it also carries an error.
fn desktop_auth_redirect(raw: &str, params: &[(&str, &str)]) -> Option<String> {
    replace_http_query(raw, params, &["origin", "code", "error", "matrixLoginToken", "matrixLocalPart"])
}

fn replace_http_query(raw: &str, params: &[(&str, &str)], discard: &[&str]) -> Option<String> {
    let mut url = reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let kept: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| !discard.contains(&key.as_ref()) && !params.iter().any(|(name, _)| key == name))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut().clear().extend_pairs(kept).extend_pairs(params.iter().copied());
    Some(url.into())
}

/// Only the Admin can choose the browser destination after the provider signs out.
async fn after_logout_url(state: &AppState, play_uri: &str) -> Option<String> {
    let issuer = reqwest::Url::parse(&state.oidc.as_ref()?.issuer).ok()?;
    let details = state.admin.as_ref()?.map_details(play_uri, None, None).await;
    let details = serde_json::from_value::<crate::admin_types::MapDetailsData>(details).ok()?;
    let page = details.opid_logout_redirect_url.filter(|s| !s.trim().is_empty())?;
    let target = reqwest::Url::parse(play_uri).ok()?.join(&page).ok()?;
    (matches!(target.scheme(), "http" | "https") && target.origin() != issuer.origin()).then(|| target.into())
}

async fn logout_provider(state: &AppState, claims: Claims) -> Option<Provider> {
    let oidc = state.oidc.as_ref()?;
    let Claims { access_token, encrypted_refresh_token, .. } = claims;
    let access_token = access_token.filter(|token| !token.is_empty());
    if access_token.is_none() && !oidc.rp_initiated_logout {
        return None;
    }
    let provider = provider(state).await.ok()?;
    if let (Some(access), Some(endpoint)) = (access_token, &provider.revocation_endpoint) {
        // The refresh token can outlive the access token, even if the first revocation failed.
        let refresh = encrypted_refresh_token.and_then(|t| crypto::refresh_token(&state.config.secret_key, &t));
        let tokens = std::iter::once((access, None)).chain(refresh.map(|token| (token, Some("refresh_token"))));
        for (token, hint) in tokens {
            let mut form = vec![("token", token.as_str())];
            form.extend(hint.map(|h| ("token_type_hint", h)));
            let body = form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
            let result = state
                .http
                .post(endpoint)
                .header(header::AUTHORIZATION, basic_auth(oidc))
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(body)
                .timeout(Duration::from_secs(10))
                .send()
                .await;
            let kind = if hint.is_some() { "refresh" } else { "access" };
            let message = match result {
                Ok(response) if response.status() == StatusCode::OK => continue,
                Ok(response) => format!("OpenID {kind} token revocation returned HTTP {}", response.status().as_u16()),
                Err(_) => format!("OpenID {kind} token revocation request failed"),
            };
            tracing::warn!(%message);
            state.observability.capture(ErrorReport::new("OpenIdRevocationError", message, "pusher.error"));
        }
    }
    Some(provider)
}

async fn logout(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let play_uri = query.required("playUri");
    let token = query.required("token");
    let sign_out_url = query.optional("redirect");
    let is_desktop = query.optional_true("desktop");
    let desktop_callback_url = query.optional("desktopCallbackUrl");
    if let Err(errors) = query.finish() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    if !same_domain(&state, play_uri).await {
        return (StatusCode::FORBIDDEN, "Unauthorized domain in playUri").into_response();
    }
    // An expired token still signs the user out.
    let Ok(claims) = jwt::verify_ignoring_expiry(&state.config.secret_key, token) else {
        return (StatusCode::UNAUTHORIZED, "Invalid token").into_response();
    };
    let fetched_provider = logout_provider(&state, claims).await;
    if let (Some(oidc), Some(p)) = (state.oidc.as_ref(), fetched_provider.as_ref())
        && oidc.rp_initiated_logout
        && let Some(end_session) = &p.end_session_endpoint
    {
        let logout_state = random_token();
        let id_token = cookie(&headers, ID_TOKEN_COOKIE).filter(|s| !s.is_empty());
        let mut params = vec![
            ("client_id", oidc.client_id.as_str()),
            ("post_logout_redirect_uri", oidc.redirect_logout_url.as_str()),
            ("state", logout_state.as_str()),
        ];
        if let Some(hint) = id_token.as_deref() {
            params.push(("id_token_hint", hint));
        }
        if let Some(target) = http_url_with_params(end_session, &params) {
            let mut cookies = vec![
                set_cookie("playUri", play_uri),
                set_cookie("logoutState", &logout_state),
                clear_cookie_at(ID_TOKEN_COOKIE, &oidc.id_token_cookie_path),
            ];
            if is_desktop {
                cookies.push(set_cookie("desktopLogoutCallbackUrl", desktop_callback_url.unwrap_or("")));
            } else {
                cookies.push(clear_cookie("desktopLogoutCallbackUrl"));
            }
            return redirect(&target, &cookies);
        }
    }
    match sign_out_url.filter(|url| !url.is_empty()) {
        None => {
            let target =
                if is_desktop { desktop_logout_redirect(desktop_callback_url, play_uri) } else { play_uri.to_owned() };
            redirect(&target, &[])
        }
        Some(to) => {
            let mut cookies = vec![set_cookie("playUri", play_uri)];
            if is_desktop {
                cookies.push(set_cookie("desktopLogoutCallbackUrl", desktop_callback_url.unwrap_or("")));
            } else {
                cookies.push(clear_cookie("desktopLogoutCallbackUrl"));
            }
            let callback = state.oidc.as_ref().map_or_else(
                || format!("{}/logout-callback", state.config.pusher_url.trim_end_matches('/')),
                |oidc| oidc.redirect_logout_url.clone(),
            );
            let Some(target) = http_url_with_params(to, &[("post_logout_redirect_uri", &callback)]) else {
                return (StatusCode::BAD_REQUEST, "Invalid logout redirect").into_response();
            };
            redirect(&target, &cookies)
        }
    }
}

async fn logout_callback(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    let play_uri = cookie(&headers, "playUri");
    let desktop_cb = cookie(&headers, "desktopLogoutCallbackUrl");
    let logout_state = cookie(&headers, "logoutState");
    let cleared = [clear_cookie("playUri"), clear_cookie("desktopLogoutCallbackUrl"), clear_cookie("logoutState")];
    let pairs = query_pairs(q.as_deref());
    let query_states = pairs.iter().filter(|(k, _)| k == "state").map(|(_, v)| v.as_str());
    if let Some(expected) = logout_state.as_deref()
        && !query_states.eq([expected])
    {
        return redirect(&state.config.front_url, &cleared);
    }
    let Some(play_uri) = play_uri else {
        return redirect(&state.config.front_url, &cleared);
    };
    if !same_domain(&state, &play_uri).await {
        return redirect(&state.config.front_url, &cleared);
    }
    let target = match desktop_cb {
        Some(cb) => desktop_logout_redirect(Some(&cb), &play_uri),
        None if logout_state.is_some() => after_logout_url(&state, &play_uri).await.unwrap_or(play_uri),
        None => play_uri,
    };
    redirect(&target, &cleared)
}

/// The provider still accepts this access token: its claims.
pub async fn check_access_token(state: &AppState, access_token: &str) -> Option<Value> {
    profile_claims(state, access_token).await.ok()
}

async fn profile_claims(state: &AppState, access_token: &str) -> Result<Value, &'static str> {
    let p = provider(state).await.map_err(|_| "Profile provider discovery failed")?;
    userinfo(state, &p, access_token, None).await.map_err(|error| match error {
        UserinfoError::Refused => "Profile access token refused",
        UserinfoError::Failed(_) => "Profile userinfo request failed",
    })
}

/// What the provider says of an auth token's user: its claims, and the auth token's new claims when the access
/// token had to be renewed.
pub struct Checked {
    pub info: Value,
    pub renewed: Option<Claims>,
}

/// `/me` for an auth token from an OpenID login: the provider must still accept its access token. On refusal,
/// the access token is renewed with the refresh token, when the login got one; any other failure is not retried.
/// A renewal stands for a new login: the username, locale and tags are read again from the provider, so that a
/// tag removed there does not live on in a new 30-day auth token.
pub async fn check_with_refresh(state: &AppState, claims: &Claims) -> Result<Checked, String> {
    let access_token = claims.access_token.as_deref().ok_or("no access token")?;
    let p = provider(state).await?;
    match userinfo(state, &p, access_token, None).await {
        Ok(info) => return Ok(Checked { info, renewed: None }),
        Err(UserinfoError::Failed(e)) => return Err(e),
        Err(UserinfoError::Refused) => {}
    }
    let oidc = state.oidc.as_ref().ok_or("OpenID is not configured")?;
    let secret = &state.config.secret_key;
    let refresh_token = claims
        .encrypted_refresh_token
        .as_deref()
        .and_then(|t| crypto::refresh_token(secret, t))
        .ok_or("the provider refused the access token and there is no refresh token to renew it")?;
    let tokens =
        token_request(state, &p, &[("grant_type", "refresh_token"), ("refresh_token", &refresh_token)]).await?;
    let access_token = tokens["access_token"].as_str().ok_or("the renewal answer has no access_token")?;
    let info = userinfo(state, &p, access_token, None).await.map_err(|e| e.to_string())?;
    let (username, locale, tags) = identity(oidc, &info);
    // A provider that rotates refresh tokens sends a new one; the others keep the current one valid.
    let current = tokens["refresh_token"].as_str().filter(|t| !t.is_empty()).unwrap_or(&refresh_token);
    let encrypted_refresh_token = Some(seal(secret, current));
    let renewed = Claims {
        access_token: Some(access_token.to_owned()),
        username,
        locale,
        tags,
        encrypted_refresh_token,
        ..claims.clone()
    };
    Ok(Checked { info, renewed: Some(renewed) })
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/profile", get(profile))
        .route("/profile-callback", get(profile_callback))
        .route("/login-screen", get(login_screen))
        .route("/desktop-auth/exchange", axum::routing::post(desktop::exchange))
        .route("/openid-callback", get(openid_callback))
        .route("/matrix-callback", get(matrix_callback))
        .route("/logout", get(logout))
        .route("/logout-callback", get(logout_callback))
}

#[cfg(test)]
mod tests;
