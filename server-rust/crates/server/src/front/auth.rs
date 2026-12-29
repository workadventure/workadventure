use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::AppState;
use crate::jwt::{self, Claims};
use crate::local_admin;

use super::{ScalarQuery, query_pairs};

pub(super) async fn map(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let play_uri = query.required("playUri");
    let auth_token = query.optional("authToken");
    if let Err(errors) = query.finish() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    let Some(admin) = &state.admin else {
        return axum::Json(local_admin::map_details(&state.config, play_uri)).into_response();
    };
    // MapController: the user, read from the token even when it expired; an invalid token stops here.
    let claims = match auth_token {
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

fn character_texture_ids(pairs: &[(String, String)]) -> Vec<String> {
    const ARRAY: &str = "localStorageCharacterTextureIds[]";
    let field = if pairs.iter().any(|(key, _)| key == ARRAY) { ARRAY } else { "localStorageCharacterTextureIds" };
    pairs.iter().filter(|(key, _)| key == field).map(|(_, id)| id.clone()).collect()
}

/// Resolve the current member and validate the locally stored avatar and companion.
pub(super) async fn me(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    let pairs = query_pairs(q.as_deref());
    let mut query = ScalarQuery::new(&pairs);
    let token = query.required("token");
    let play_uri = query.required("playUri");
    let companion_id = query.optional("localStorageCompanionTextureId");
    let chat_id = query.optional("chatID");
    if let Err(errors) = query.finish() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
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
    let ids = character_texture_ids(&pairs);
    if let Some(admin) = &state.admin {
        let mut body = admin
            .room_access(crate::admin_api::RoomAccess {
                user_identifier: &claims.identifier,
                play_uri,
                ip_address: crate::http::first_hop(&headers, "x-forwarded-for").unwrap_or_default(),
                character_texture_ids: &ids,
                companion_texture_id: companion_id,
                access_token: claims.access_token.as_deref(),
                chat_id,
                locale: headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()),
            })
            .await;
        if body["status"] == "ok" {
            merge_login_claims(&mut body, &state, token, &claims);
            merge_userinfo(&mut body, info);
        }
        return axum::Json(body).into_response();
    }
    // The world of a local room is its origin, a required field of the answer.
    let Some(world) = local_admin::world_of(play_uri) else {
        return (StatusCode::BAD_REQUEST, axum::Json(["Parameter playUri: Invalid url"])).into_response();
    };
    let textures = local_admin::resolve_textures(&ids);
    // LocalAdmin skips an empty selection. The remote Admin receives the original value.
    let companion = companion_id.filter(|id| !id.is_empty()).map(local_admin::resolve_companion);
    let tags = claims.tags.clone().unwrap_or_default();
    let mut body = json!({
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
        "world": world,
        "applications": local_admin::application_definitions(&state.config).collect::<Vec<_>>(),
        "canRecord": local_admin::can_record(&state.config, jwt::is_logged(claims.access_token.as_deref())),
        "analyticsEventsEnabled": false,
    });
    merge_login_claims(&mut body, &state, token, &claims);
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
            // Room access already resolved the configured claim or the Admin's tag list.
            if k != "tags" {
                b.insert(k.clone(), v.clone());
            }
        }
    }
}

fn merge_login_claims(body: &mut Value, state: &AppState, token: &str, claims: &Claims) {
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
}
