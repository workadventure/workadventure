//! AuthenticatedProviderController and the catalog schemas from libs/messages/src/JsonMessages.
use std::borrow::Cow;

use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::error::{ApiError, ErrorReport};
use crate::{AppState, jwt, local_admin};

#[derive(Clone, Copy)]
enum Catalog {
    Woka,
    Companion,
}

impl Catalog {
    fn capability(self) -> &'static str {
        match self {
            Self::Woka => "api/woka/list",
            Self::Companion => "api/companion/list",
        }
    }

    fn local(self) -> &'static str {
        match self {
            Self::Woka => local_admin::WOKA_JSON,
            Self::Companion => local_admin::COMPANIONS_JSON,
        }
    }

    /// As with Zod's object schemas, absent optional fields are valid, explicit nulls
    /// are rejected, and only the fields declared by the catalog reach the browser.
    fn parse(self, mut list: Value) -> Option<Value> {
        match self {
            Self::Woka => {
                for part in list.as_object_mut()?.values_mut() {
                    let part = part.as_object_mut()?;
                    if let Some(required) = part.get("required") {
                        required.as_bool()?;
                    }
                    part.retain(|key, _| matches!(key.as_str(), "collections" | "required"));
                    self.collections(part.get_mut("collections")?)?;
                }
            }
            Self::Companion => self.collections(&mut list)?,
        }
        Some(list)
    }

    fn collections(self, collections: &mut Value) -> Option<()> {
        for collection in collections.as_array_mut()? {
            let collection = collection.as_object_mut()?;
            collection.get("name")?.as_str()?;
            collection.retain(|key, _| matches!(key.as_str(), "name" | "textures"));
            for texture in collection.get_mut("textures")?.as_array_mut()? {
                self.texture(texture)?;
            }
        }
        Some(())
    }

    fn texture(self, texture: &mut Value) -> Option<()> {
        let fields = texture.as_object_mut()?;
        for name in ["id", "name", "url"] {
            fields.get(name)?.as_str()?;
        }
        match self {
            Self::Woka => {
                if let Some(tags) = fields.get("tags") {
                    for tag in tags.as_array()? {
                        tag.as_str()?;
                    }
                }
                if let Some(tintable) = fields.get("tintable") {
                    tintable.as_bool()?;
                }
                fields.retain(|key, _| matches!(key.as_str(), "id" | "name" | "url" | "tags" | "tintable"));
            }
            Self::Companion => {
                if let Some(behavior) = fields.get("behavior")
                    && !matches!(behavior.as_str(), Some("cat" | "dog" | "red_panda"))
                {
                    return None;
                }
                fields.retain(|key, _| matches!(key.as_str(), "id" | "name" | "url" | "behavior"));
            }
        }
        Some(())
    }
}

/// Some callers encode the entire URL or room slug before serializing the query.
/// Once either is recognizable, keep escapes inside its path and query intact.
fn room_url(room: &str) -> Cow<'_, str> {
    let recognized = |value: &str| value.starts_with('/') || reqwest::Url::parse(value).is_ok();
    if !recognized(room)
        && let Ok(decoded) = percent_encoding::percent_decode_str(room).decode_utf8()
        && recognized(&decoded)
    {
        return decoded;
    }
    Cow::Borrowed(room)
}

async fn data_list(state: &AppState, headers: &HeaderMap, query: Option<&str>, catalog: Catalog) -> Response {
    let Some(token) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty()) else {
        return (StatusCode::UNAUTHORIZED, "Undefined authorization header").into_response();
    };
    let Ok(claims) = jwt::verify(&state.config.secret_key, token) else {
        let response = (StatusCode::UNAUTHORIZED, "Invalid token sent").into_response();
        let message = format!("Invalid token for {}", catalog.capability());
        return ApiError::new(response, ErrorReport::new("CatalogAuthenticationError", message, "pusher.error"))
            .into_response();
    };
    let mut rooms = form_urlencoded::parse(query.unwrap_or_default().as_bytes()).filter(|(key, _)| key == "roomUrl");
    let Some((_, room)) = rooms.next() else {
        return (StatusCode::BAD_REQUEST, axum::Json(json!(["Parameter roomUrl: Required"]))).into_response();
    };
    if rooms.next().is_some() {
        return (StatusCode::BAD_REQUEST, axum::Json(json!(["Parameter roomUrl: Expected string, received array"])))
            .into_response();
    }
    let capability = catalog.capability();
    let Some(admin) = state.admin.as_ref().filter(|a| a.has(capability)) else {
        return ([(header::CONTENT_TYPE, "application/json; charset=utf-8")], catalog.local()).into_response();
    };
    let path = format!("/{capability}");
    let (kind, message) = match admin.list(&path, &room_url(&room), &claims.identifier).await {
        Ok(value) => {
            if let Some(list) = catalog.parse(value) {
                return axum::Json(list).into_response();
            }
            ("CatalogSchemaError", format!("Invalid catalog for {capability}"))
        }
        Err(_) => ("CatalogRequestError", format!("Failed to fetch {capability}")),
    };
    tracing::error!(%kind, %message);
    let response = (StatusCode::INTERNAL_SERVER_ERROR, "Error on getting data").into_response();
    ApiError::new(response, ErrorReport::new(kind, message, "pusher.error")).into_response()
}

pub(super) async fn woka_list(State(state): State<AppState>, headers: HeaderMap, RawQuery(q): RawQuery) -> Response {
    data_list(&state, &headers, q.as_deref(), Catalog::Woka).await
}

pub(super) async fn companion_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    RawQuery(q): RawQuery,
) -> Response {
    data_list(&state, &headers, q.as_deref(), Catalog::Companion).await
}
