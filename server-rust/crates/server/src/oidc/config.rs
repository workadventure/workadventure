use std::time::Duration;

use axum::http::header;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use jsonwebtoken::DecodingKey;
use jsonwebtoken::jwk::Jwk;
use serde_json::Value;

use crate::AppState;

pub struct OidcConfig {
    pub client_id: String,
    pub client_secret: String,
    pub issuer: String,
    pub scope: String,
    pub prompt: Option<String>,
    /// OPENID_LOGIN_BUTTON_PROMPT merged with OPENID_PROMPT (deduplicated space-separated tokens).
    /// Defaults to `"select_account"` for Google/Microsoft issuers, `"login"` for others.
    pub login_button_prompt: String,
    /// OPENID_RP_INITIATED_LOGOUT: opt-in RP-Initiated Logout via the provider's `end_session_endpoint`.
    pub rp_initiated_logout: bool,
    /// Path for the `oidc_id_token` cookie (`<pusher_url_path>/logout`).
    pub id_token_cookie_path: String,
    /// OPENID_ACCESS_TYPE: Google's `access_type` (`offline` for a refresh token); the spec's way is the
    /// `offline_access` scope.
    pub access_type: Option<String>,
    pub username_claim: String,
    pub locale_claim: String,
    pub tags_claim: String,
    pub redirect_url: String,
    pub redirect_logout_url: String,
}

fn default_login_button_prompt(issuer: &str) -> &'static str {
    let with_slash = format!("{issuer}/");
    if with_slash.starts_with("https://accounts.google.com/")
        || with_slash.starts_with("https://login.microsoftonline.com/")
    {
        "select_account"
    } else {
        "login"
    }
}

pub(super) fn merge_prompt_tokens(prompt: Option<&str>, login_button: &str) -> String {
    let mut seen = Vec::new();
    for part in prompt.unwrap_or("").split(' ').chain(login_button.split(' ')) {
        if !part.is_empty() && !seen.contains(&part) {
            seen.push(part);
        }
    }
    seen.join(" ")
}

fn id_token_cookie_path(pusher_url: &str) -> String {
    let base = pusher_url.trim_end_matches('/');
    let logout_url = format!("{base}/logout");
    if let Ok(parsed) = reqwest::Url::parse(&logout_url) {
        parsed.path().to_owned()
    } else {
        let base_path = base.split('?').next().unwrap_or("").trim_end_matches('/');
        format!("{}/logout", if base_path.starts_with('/') { base_path } else { "" })
    }
}

impl OidcConfig {
    /// `None` when no OpenID provider is configured.
    pub fn from(config: &crate::config::Config) -> Option<Self> {
        let get = |new: &str, old: &str| {
            config
                .raw
                .get(new)
                .filter(|v| !v.is_empty())
                .or_else(|| config.raw.get(old).filter(|v| !v.is_empty()))
                .cloned()
        };
        let client_id = get("OPENID_CLIENT_ID", "OPID_CLIENT_ID")?;
        let deprecated = [
            "OPID_CLIENT_ID",
            "OPID_CLIENT_SECRET",
            "OPID_CLIENT_ISSUER",
            "OPID_PROFILE_SCREEN_PROVIDER",
            "OPID_SCOPE",
            "OPID_PROMPT",
            "OPID_USERNAME_CLAIM",
            "OPID_LOCALE_CLAIM",
            "OPID_WOKA_NAME_POLICY",
            "OPID_TAGS_CLAIM",
        ]
        .iter()
        .any(|key| config.raw.get(*key).is_some_and(|value| !value.is_empty()));
        let issuer = get("OPENID_CLIENT_ISSUER", "OPID_CLIENT_ISSUER").unwrap_or_default();
        let prompt = get("OPENID_PROMPT", "OPID_PROMPT").or_else(|| deprecated.then(|| "login".into()));
        let button_override =
            config.raw.get("OPENID_LOGIN_BUTTON_PROMPT").filter(|v| !v.is_empty()).map(String::as_str);
        let login_button_prompt = merge_prompt_tokens(
            prompt.as_deref(),
            button_override.unwrap_or_else(|| default_login_button_prompt(&issuer)),
        );
        let rp_initiated_logout =
            config.raw.get("OPENID_RP_INITIATED_LOGOUT").is_some_and(|v| matches!(v.as_str(), "true" | "1"));
        let base = config.pusher_url.trim_end_matches('/');
        Some(Self {
            client_id,
            client_secret: get("OPENID_CLIENT_SECRET", "OPID_CLIENT_SECRET").unwrap_or_default(),
            issuer,
            scope: get("OPENID_SCOPE", "OPID_SCOPE").unwrap_or_else(|| "openid email profile ".into()),
            prompt,
            login_button_prompt,
            rp_initiated_logout,
            id_token_cookie_path: id_token_cookie_path(&config.pusher_url),
            access_type: config.raw.get("OPENID_ACCESS_TYPE").filter(|v| !v.is_empty()).cloned(),
            username_claim: get("OPENID_USERNAME_CLAIM", "OPID_USERNAME_CLAIM").unwrap_or_else(|| "username".into()),
            locale_claim: get("OPENID_LOCALE_CLAIM", "OPID_LOCALE_CLAIM").unwrap_or_else(|| "locale".into()),
            tags_claim: get("OPENID_TAGS_CLAIM", "OPID_TAGS_CLAIM").unwrap_or_else(|| "tags".into()),
            redirect_url: format!("{base}/openid-callback"),
            redirect_logout_url: format!("{base}/logout-callback"),
        })
    }
}

#[derive(Clone)]
pub struct Provider {
    pub(super) issuer: String,
    pub(super) jwks_uri: Option<String>,
    pub(super) authorization_endpoint: String,
    pub(super) token_endpoint: String,
    pub(super) userinfo_endpoint: String,
    pub(super) revocation_endpoint: Option<String>,
    pub(super) end_session_endpoint: Option<String>,
}

impl Provider {
    /// The `iss` expected with these signed claims. Microsoft's multi-tenant discovery documents publish a
    /// template that the token's own tenant completes. `None` when the token names no tenant.
    pub(super) fn issuer_for(&self, claims: &Value) -> Option<String> {
        const TENANT: &str = "{tenantid}";
        if !self.issuer.contains(TENANT) {
            return Some(self.issuer.clone());
        }
        Some(self.issuer.replacen(TENANT, claims["tid"].as_str()?, 1))
    }
}

/// A provider's JWKS. Its entries stay raw: a provider may publish key types this server cannot use.
#[derive(serde::Deserialize)]
pub(super) struct KeySet {
    keys: Vec<Value>,
}

impl KeySet {
    /// The usable keys that may have signed a token with this key id.
    pub(super) fn candidates(self, kid: Option<&str>) -> Vec<DecodingKey> {
        self.keys
            .into_iter()
            .filter(|key| kid.is_none() || key["kid"].as_str() == kid)
            .filter_map(|key| DecodingKey::from_jwk(&serde_json::from_value::<Jwk>(key).ok()?).ok())
            .collect()
    }
}

/// Discovery, key sets and token responses must be HTTP 200 before the body is trusted.
pub(super) async fn provider_json<T: serde::de::DeserializeOwned>(
    request: reqwest::RequestBuilder,
    operation: &'static str,
) -> Result<T, String> {
    let response = request
        .timeout(Duration::from_secs(50))
        .send()
        .await
        .map_err(|_| format!("OpenID {operation} request failed"))?;
    if response.status() != axum::http::StatusCode::OK {
        return Err(format!("OpenID {operation} returned HTTP {}", response.status().as_u16()));
    }
    response.json().await.map_err(|_| format!("Invalid OpenID {operation} response"))
}

pub(super) async fn provider(state: &AppState) -> Result<Provider, String> {
    if let Some(p) = state.oidc_provider.lock().clone() {
        return Ok(p);
    }
    let oidc = state.oidc.as_ref().ok_or("OpenID is not configured")?;
    let mut url = reqwest::Url::parse(&oidc.issuer).map_err(|_| "Invalid OpenID issuer URL")?;
    // openid-client accepts a discovery document directly, including tenant-specific query parameters.
    if !url.path().contains("/.well-known/") {
        url.set_path(&format!("{}/.well-known/openid-configuration", url.path().trim_end_matches('/')));
    }
    let meta: Value = provider_json(state.http.get(url), "discovery").await?;
    let field = |k: &str| meta[k].as_str().map(str::to_owned);
    let p = Provider {
        issuer: field("issuer").ok_or("no issuer")?,
        jwks_uri: field("jwks_uri"),
        authorization_endpoint: field("authorization_endpoint").ok_or("no authorization_endpoint")?,
        token_endpoint: field("token_endpoint").ok_or("no token_endpoint")?,
        userinfo_endpoint: field("userinfo_endpoint").ok_or("no userinfo_endpoint")?,
        revocation_endpoint: field("revocation_endpoint"),
        end_session_endpoint: field("end_session_endpoint"),
    };
    *state.oidc_provider.lock() = Some(p.clone());
    Ok(p)
}

/// Where the browser may be sent back after a login or a logout: the admin decides (A21, white label hosts),
/// else LocalVerifyDomainService: only this server's own host.
pub(super) async fn same_domain(state: &AppState, play_uri: &str) -> bool {
    if let Some(admin) = state.admin.as_ref().filter(|a| a.has("api/domain/verify")) {
        return admin.verify_domain(play_uri).await;
    }
    crate::url::http_host_of(play_uri)
        .zip(crate::url::http_host_of(&state.config.pusher_url))
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(&b))
}

/// The username, locale and tags of the provider's claims, under the configured claim names.
pub(super) fn identity(oidc: &OidcConfig, info: &Value) -> (Option<String>, Option<String>, Option<Vec<String>>) {
    let text = |k: &str| info[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let tags = crate::jwt::tags(&info[oidc.tags_claim.as_str()]).unwrap_or_default();
    (text(&oidc.username_claim), text(&oidc.locale_claim), tags)
}

pub(super) fn basic_auth(oidc: &OidcConfig) -> String {
    let enc = |s: &str| form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    format!("Basic {}", STANDARD.encode(format!("{}:{}", enc(&oidc.client_id), enc(&oidc.client_secret))))
}

/// A request to the token endpoint, authenticated as this client: the tokens it answers.
pub(super) async fn token_request(state: &AppState, p: &Provider, form: &[(&str, &str)]) -> Result<Value, String> {
    let oidc = state.oidc.as_ref().ok_or("OpenID is not configured")?;
    let body = form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
    let request = state
        .http
        .post(&p.token_endpoint)
        .header(header::AUTHORIZATION, basic_auth(oidc))
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body);
    provider_json(request, "token").await
}
