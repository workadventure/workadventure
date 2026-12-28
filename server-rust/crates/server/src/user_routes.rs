//! What the front saves of a logged user's choices (UserController: A9, A10, A11), and the Cloudflare challenge
//! of a white label host name (A4).

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header, uri::Authority};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};

use crate::AppState;
use crate::admin_api::SaveError;
use crate::error::{ApiError, ErrorReport};
use crate::jwt;

pub fn routes() -> Router<AppState> {
    let ok = || async { "" };
    Router::new()
        .route("/save-name", post(save_name).options(ok))
        .route("/save-textures", post(save_textures).options(ok))
        .route("/save-companion-texture", post(save_companion).options(ok))
        .route("/.well-known/cf-custom-hostname-challenge/", get(cf_challenge))
        .route("/.well-known/cf-custom-hostname-challenge/{*rest}", get(cf_challenge))
}

/// The `authenticated` middleware: the pusher's JWT in `Authorization`. Returns (identifier, logged).
fn authenticated(state: &AppState, headers: &HeaderMap) -> Result<(String, bool), &'static str> {
    let token =
        headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).ok_or("Missing authorization header")?;
    let claims = jwt::verify(&state.config.secret_key, token).map_err(|_| "Invalid token sent")?;
    if claims.identifier.is_empty() {
        return Err("Undefined userIdentifier");
    }
    Ok((claims.identifier, jwt::is_logged(claims.access_token.as_deref())))
}

#[derive(Clone, Copy)]
enum Choice {
    Name,
    Textures,
    Companion,
}

impl Choice {
    fn field(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Textures => "textures",
            Self::Companion => "texture",
        }
    }

    fn endpoint(self) -> &'static str {
        match self {
            Self::Name => "/api/save-name",
            Self::Textures => "/api/save-textures",
            Self::Companion => "/api/save-companion-texture",
        }
    }

    fn capability(self) -> &'static str {
        match self {
            Self::Name => "api/save-name",
            Self::Textures | Self::Companion => "api/save-textures",
        }
    }

    fn validate(self, body: &Value) -> Vec<String> {
        if !body.is_object() {
            return vec![type_error("", "object", body)];
        }
        let mut errors = Vec::new();
        let field = self.field();
        match (self, body.get(field)) {
            (_, None) => errors.push(format!("Parameter {field}: Required")),
            (Self::Companion, Some(Value::Null)) => {}
            (Self::Textures, Some(Value::Array(items))) => {
                for (i, item) in items.iter().enumerate() {
                    if !item.is_string() {
                        errors.push(type_error(&format!("{field},{i}"), "string", item));
                    }
                }
            }
            (Self::Textures, Some(item)) => errors.push(type_error(field, "array", item)),
            (_, Some(item)) if !item.is_string() => errors.push(type_error(field, "string", item)),
            _ => {}
        }
        match body.get("roomUrl") {
            None => errors.push("Parameter roomUrl: Required".to_owned()),
            Some(room) if !room.is_string() => errors.push(type_error("roomUrl", "string", room)),
            _ => {}
        }
        errors
    }
}

fn type_error(field: &str, expected: &str, value: &Value) -> String {
    let received = match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    format!("Parameter {field}: Expected {expected}, received {received}")
}

fn choice_body(headers: &HeaderMap, bytes: &[u8]) -> Option<Value> {
    let media_type = headers.get(header::CONTENT_TYPE)?.to_str().ok()?.split(';').next()?.trim();
    if media_type.eq_ignore_ascii_case("application/json") {
        return serde_json::from_slice(bytes).ok();
    }
    if !media_type.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        return None;
    }
    let mut body = json!({});
    for (key, value) in form_urlencoded::parse(bytes) {
        let field = &mut body[key.as_ref()];
        let next = Value::String(value.into_owned());
        match field {
            Value::Null => *field = next,
            Value::Array(items) => items.push(next),
            _ => *field = Value::Array(vec![field.take(), next]),
        }
    }
    Some(body)
}

fn save_failure(path: &str, error: SaveError) -> Response {
    let response = match error {
        SaveError::Refused { status, public_error: Some(body) } => (status, axum::Json(body)).into_response(),
        SaveError::Empty(status) => (status, format!("An error occurred: {status}")).into_response(),
        SaveError::Refused { status, public_error: None } => {
            let code = status.as_u16();
            (status, format!("An error occurred: {code} Request failed with status code {code}")).into_response()
        }
        SaveError::Request | SaveError::UnexpectedStatus => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let report = ErrorReport::new(
        "ProfileSaveError",
        format!("{path} failed with status {}", response.status().as_u16()),
        "pusher.error",
    );
    ApiError::new(response, report).into_response()
}

async fn save(state: &AppState, headers: &HeaderMap, bytes: &[u8], choice: Choice) -> Response {
    let (identifier, logged) = match authenticated(state, headers) {
        Ok(who) => who,
        Err(refused) => return (StatusCode::UNAUTHORIZED, refused).into_response(),
    };
    let Some(body) = choice_body(headers, bytes) else {
        return (StatusCode::BAD_REQUEST, "Invalid body").into_response();
    };
    let errors = choice.validate(&body);
    if !errors.is_empty() {
        return (StatusCode::BAD_REQUEST, axum::Json(errors)).into_response();
    }
    if logged && let Some(admin) = state.admin.as_ref().filter(|a| a.capabilities.get(choice.capability()).is_some()) {
        let field = choice.field();
        let sent = json!({"playUri": body["roomUrl"], "userIdentifier": identifier, (field): body[field]});
        if let Err(error) = admin.save(choice.endpoint(), sent).await {
            return save_failure(choice.endpoint(), error);
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn save_name(State(state): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    save(&state, &headers, &body, Choice::Name).await
}

async fn save_textures(State(state): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    save(&state, &headers, &body, Choice::Textures).await
}

async fn save_companion(State(state): State<AppState>, headers: HeaderMap, body: axum::body::Bytes) -> Response {
    save(&state, &headers, &body, Choice::Companion).await
}

/// A4 uses the pusher host, not the proxy headers used for map-storage uploads.
async fn cf_challenge(State(state): State<AppState>, headers: HeaderMap, uri: Uri) -> Response {
    let failure = || (StatusCode::from_u16(526).expect("valid"), "Fail on challenging hostname").into_response();
    let authority = match headers.get(header::HOST) {
        Some(value) => value.to_str().ok().and_then(|host| host.parse::<Authority>().ok()),
        None => uri.authority().cloned(),
    };
    let Some(authority) = authority.filter(|a| !a.host().is_empty() && !a.as_str().contains('@')) else {
        return failure();
    };
    let host = authority.host();
    let domain = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if domain == "workadventu.re" || domain.ends_with(".workadventu.re") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(admin) = &state.admin else { return failure() };
    match admin.cf_challenge(host).await {
        Ok(text) => text.into_response(),
        Err(_) => failure(),
    }
}
