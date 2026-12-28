use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::AppState;
use crate::jwt::{self, Claims};
use crate::local_admin;

use super::{query_get, query_pairs};

pub(super) async fn map(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    for field in ["playUri", "authToken"] {
        if pairs.iter().filter(|(key, _)| key == field).nth(1).is_some() {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(json!([format!("Parameter {field}: Expected string, received array")])),
            )
                .into_response();
        }
    }
    let Some(play_uri) = query_get(&pairs, "playUri") else {
        return (StatusCode::BAD_REQUEST, axum::Json(json!(["Parameter playUri: Required"]))).into_response();
    };
    let Some(admin) = &state.admin else {
        return axum::Json(local_admin::map_details(&state.config, play_uri)).into_response();
    };
    // MapController: the user, read from the token even when it expired; an invalid token stops here.
    let claims = match query_get(&pairs, "authToken").filter(|t| !t.is_empty()) {
        Some(token) => match jwt::verify_ignoring_expiry(&state.config.secret_key, token) {
            Ok(c) => Some(c),
            Err(_) => return (StatusCode::UNAUTHORIZED, "The Token is invalid").into_response(),
        },
        None => None,
    };
    let lang = headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
    let user = claims.as_ref().map(|c| (c.identifier.as_str(), c.access_token.as_deref()));
    let mut details = admin.map_details(play_uri, user, lang).await;
    if let Some(d) = details.as_object_mut() {
        // The Jitsi and BBB secrets never reach the browser.
        d.remove("thirdParty");
        if state.config.disable_anonymous && d.contains_key("group") {
            d.insert("authenticationMandatory".into(), true.into());
        }
    }
    axum::Json(details).into_response()
}

pub(super) async fn anonym_login(State(state): State<AppState>) -> Response {
    if state.config.disable_anonymous {
        return StatusCode::FORBIDDEN.into_response();
    }
    let uuid = uuid::Uuid::new_v4().to_string();
    let token = jwt::create(&state.config.secret_key, Claims { identifier: uuid.clone(), ..Claims::default() });
    axum::Json(json!({ "authToken": token, "userUuid": uuid })).into_response()
}

/// `GET /me` without OpenID: who the token is, and whether the stored wokas are still valid.
pub(super) async fn me(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let (Some(token), Some(play_uri)) = (query_get(&pairs, "token"), query_get(&pairs, "playUri")) else {
        return (StatusCode::BAD_REQUEST, axum::Json(json!(["Parameter token or playUri: Required"]))).into_response();
    };
    let Ok(claims) = jwt::verify(&state.config.secret_key, token) else {
        return (StatusCode::UNAUTHORIZED, "Invalid token").into_response();
    };
    // A token from an OpenID login is only good while the provider still accepts its access token, renewed if
    // need be. Checked before the admin, which identifies the member by that access token.
    let (claims, token, info) = match &claims.access_token {
        None => (claims, token.to_owned(), None),
        Some(_) => match crate::oidc::check_with_refresh(&state, &claims).await {
            Ok(crate::oidc::Checked { info, renewed: Some(renewed) }) => {
                let token = jwt::create(&state.config.secret_key, renewed.clone());
                (renewed, token, Some(info))
            }
            Ok(crate::oidc::Checked { info, renewed: None }) => (claims, token.to_owned(), Some(info)),
            Err(e) => {
                tracing::warn!(error = %e, "the OpenID provider does not accept the token");
                return (StatusCode::UNAUTHORIZED, "Invalid token").into_response();
            }
        },
    };
    let (token, info) = (token.as_str(), info.as_ref());
    if let Some(admin) = &state.admin {
        let mut body = me_from_admin(&state, admin, &headers, &pairs, token, play_uri, &claims).await;
        if body["status"] == "ok" {
            merge_userinfo(&mut body, info);
        }
        return axum::Json(body).into_response();
    }
    let ids: Vec<String> = pairs
        .iter()
        .filter(|(k, _)| k == "localStorageCharacterTextureIds[]" || k == "localStorageCharacterTextureIds")
        .map(|(_, v)| v.clone())
        .collect();
    let textures = local_admin::resolve_textures(&ids);
    let companion_id = query_get(&pairs, "localStorageCompanionTextureId").filter(|c| !c.is_empty());
    let companion = companion_id.map(local_admin::resolve_companion);
    let tags = claims.tags.clone().unwrap_or_default();
    let mut body = json!({
        "authToken": token,
        "username": claims.username,
        "locale": claims.locale,
        "status": "ok",
        "email": claims.identifier,
        "userUuid": claims.identifier,
        "tags": tags,
        "visitCardUrl": null,
        "isCharacterTexturesValid": textures.is_some(),
        "characterTextures": textures.unwrap_or_default().iter().map(|t| json!({"id": t.id, "url": t.url})).collect::<Vec<_>>(),
        "isCompanionTextureValid": !matches!(companion, Some(None)),
        "companionTexture": companion.flatten().map(|t| json!({"id": t.id, "url": t.url})),
        "activatedInviteUser": true,
        "canEdit": local_admin::can_edit(&state.config, play_uri, &claims.identifier, &tags),
        "world": local_admin::world_of(play_uri),
        "applications": [],
        "canRecord": false,
        "analyticsEventsEnabled": false,
        "matrixUserId": claims.matrix_user_id,
        "matrixServerUrl": state.config.raw.get("MATRIX_PUBLIC_URI"),
    });
    merge_userinfo(&mut body, info);
    if let Some(b) = body.as_object_mut() {
        b.retain(|k, v| !v.is_null() || k == "visitCardUrl");
    }
    axum::Json(body).into_response()
}

/// The provider's claims go over the answer of `/me`, its Matrix server first.
fn merge_userinfo(body: &mut Value, info: Option<&Value>) {
    let Some(info) = info else { return };
    if let Some(url) = info.get("matrix_url").filter(|u| u.is_string()) {
        body["matrixServerUrl"] = url.clone();
    }
    if let (Some(b), Some(i)) = (body.as_object_mut(), info.as_object()) {
        for (k, v) in i {
            b.insert(k.clone(), v.clone());
        }
    }
}

/// `GET /me` with the admin (A3), before the OpenID userinfo goes over it.
async fn me_from_admin(
    state: &AppState,
    admin: &crate::admin_api::AdminApi,
    headers: &HeaderMap,
    pairs: &[(String, String)],
    token: &str,
    play_uri: &str,
    claims: &Claims,
) -> Value {
    let ids: Vec<String> = pairs
        .iter()
        .filter(|(k, _)| k == "localStorageCharacterTextureIds[]" || k == "localStorageCharacterTextureIds")
        .map(|(_, v)| v.clone())
        .collect();
    let ip = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(|v| v.trim().to_owned())
        .unwrap_or_default();
    let mut body = admin
        .room_access(crate::admin_api::RoomAccess {
            user_identifier: &claims.identifier,
            play_uri,
            ip_address: &ip,
            character_texture_ids: &ids,
            companion_texture_id: query_get(pairs, "localStorageCompanionTextureId").filter(|c| !c.is_empty()),
            access_token: claims.access_token.as_deref(),
            chat_id: query_get(pairs, "chatID"),
            locale: headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
        })
        .await;
    if body["status"] != "ok" {
        return body;
    }
    // An explicit null from Admin clears an older name stored in the login token.
    if body.get("username").is_none() {
        body["username"] = json!(claims.username);
    }
    for (k, v) in [
        ("authToken", json!(token)),
        ("locale", json!(claims.locale)),
        ("matrixUserId", json!(claims.matrix_user_id)),
        ("matrixServerUrl", json!(state.config.raw.get("MATRIX_PUBLIC_URI"))),
    ] {
        body[k] = v;
    }
    body
}
