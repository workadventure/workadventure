use axum::extract::{RawQuery, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use crate::AppState;
use crate::error::{ApiError, ErrorReport};
use crate::front::{ScalarQuery, query_pairs};
use crate::jwt;

use super::{profile_claims, redirect};

const PROFILE_IMAGE_FALLBACK: &str = "/static/images/logo-WA-min.png";

fn profile_error(message: &'static str, body: &'static str) -> Response {
    let response = (StatusCode::INTERNAL_SERVER_ERROR, body).into_response();
    ApiError::new(response, ErrorReport::new("OpenIdProfileError", message, "pusher.error")).into_response()
}

fn token_error(message: &'static str) -> Response {
    profile_error(message, "Token cannot be checked on OpenID connect provider")
}

fn escape_profile_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            character => escaped.push(character),
        }
    }
    escaped
}

/// Open the configured profile screen once the provider has accepted the access token.
pub(super) async fn profile_callback(State(state): State<AppState>, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let token = query.required("token");
    let play_uri = query.required("playUri");
    if let Err(errors) = query.finish() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    let Some(access_token) = jwt::verify(&state.config.secret_key, token).ok().and_then(|c| c.access_token) else {
        return token_error("Profile session invalid");
    };
    if let Err(message) = profile_claims(&state, &access_token).await {
        return token_error(message);
    }
    let params = [("accessToken", access_token.as_str()), ("playUri", play_uri)];
    if state.admin.is_none() {
        let query = form_urlencoded::Serializer::new(String::new()).extend_pairs(params).finish();
        return redirect(&format!("/profile?{query}"), &[]);
    }
    let screen = ["OPENID_PROFILE_SCREEN_PROVIDER", "OPID_PROFILE_SCREEN_PROVIDER"]
        .into_iter()
        .find_map(|key| state.config.raw.get(key).filter(|s| !s.is_empty()).cloned())
        .or_else(|| state.config.admin_url.as_deref().map(|base| format!("{}/profile", base.trim_end_matches('/'))));
    let Some(target) = screen.and_then(|url| profile_target(&url, &params)) else {
        return profile_error("Profile redirect configuration invalid", "Invalid admin profile URL");
    };
    redirect(&target, &[])
}

fn profile_target(raw: &str, params: &[(&str, &str)]) -> Option<String> {
    if !raw.starts_with('/') {
        return super::http_url_with_params(raw, params);
    }
    // A root-relative Admin path must stay on the browser origin after URL normalization.
    let base = "https://profile.invalid";
    let url = super::http_url_with_params(&format!("{base}{raw}"), params)?;
    let path = url.strip_prefix(base)?;
    (!path.starts_with("//")).then(|| path.to_owned())
}

pub(super) fn profile_image_url(value: Option<&str>) -> String {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return PROFILE_IMAGE_FALLBACK.to_owned();
    };
    if value.starts_with('/') && !value.starts_with("//") {
        return value.to_owned();
    }
    let Ok(url) = reqwest::Url::parse(value) else {
        return PROFILE_IMAGE_FALLBACK.to_owned();
    };
    if matches!(url.scheme(), "http" | "https") && url.host_str().is_some() {
        url.to_string()
    } else {
        PROFILE_IMAGE_FALLBACK.to_owned()
    }
}

pub(super) fn profile_html(issuer: &str, info: &Value) -> String {
    let field = |label: &str, value: Option<String>| {
        value.map(|value| {
            format!(
                r#"<p style="margin: 0;font-size: 12px;">{label}</p><p style="margin: 0 0 5px 0;font-weight: bold;">{}</p>"#,
                escape_profile_html(&value)
            )
        })
    };
    let tags = info["tags"].as_array().map(|tags| tags.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
    let lines: Vec<String> = [
        field("Your email or application id:", info["email"].as_str().map(str::to_owned)),
        field("Your name:", info["name"].as_str().map(str::to_owned)),
        field("Your access right:", tags),
    ]
    .into_iter()
    .flatten()
    .collect();
    let body = if lines.is_empty() {
        r#"<p style="margin: 0;">No information about your profile provided 😱</p>"#.to_owned()
    } else {
        lines.concat()
    };
    let picture = escape_profile_html(&profile_image_url(info["profile"].as_str()));
    let domain = escape_profile_html(issuer);
    format!(
        r#"<!DOCTYPE html><html><head><style>*{{font-family: Roboto, monospace;}} body{{text-align: center;}} section{{margin: 20px;}}</style></head>
<body><div class="container"><section><img src="{picture}"></section>
<section>Profile validated by domain: <span style="font-weight: bold">{domain}</span></section><section>{body}</section></div></body></html>"#
    )
}

pub(super) async fn profile(State(state): State<AppState>, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let access_token = query.required("accessToken");
    if let Err(errors) = query.finish() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    let info = match profile_claims(&state, access_token).await {
        Ok(info) => info,
        Err(message) => return token_error(message),
    };
    let issuer = state.oidc.as_ref().map_or("", |oidc| oidc.issuer.as_str());
    ([(header::CONTENT_TYPE, "text/html")], profile_html(issuer, &info)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_profile_paths_cannot_turn_into_authorities() {
        for raw in ["//example.test", r"/\example.test", "/account/..//example.test", "javascript:alert(1)"] {
            assert!(profile_target(raw, &[]).is_none(), "{raw}");
        }
    }
}
