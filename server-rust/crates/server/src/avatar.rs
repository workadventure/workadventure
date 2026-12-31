use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

use serde_json::Value;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};
use wa_core::user::{AVATAR_VARIABLE, AvatarTextures, Texture};
use wa_proto::messages as pb;

use crate::{AppState, local_admin};

pub const ACK_VARIABLE: &str = "workadventure.avatar.ack";
pub const REQUEST_MAX_UTF16: usize = 4_096;
pub const REQUEST_ID_MAX_UTF16: usize = 128;
pub const TEXTURE_ID_MAX_UTF16: usize = 256;
pub const DEADLINE: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvatarRequest {
    pub request_id: String,
    pub texture_ids: Option<Vec<String>>,
}

pub fn split(mut details: pb::SetPlayerDetailsMessage) -> (Option<AvatarRequest>, pb::SetPlayerDetailsMessage) {
    let Some(variable) = &details.set_variable else { return (None, details) };
    if variable.name == ACK_VARIABLE {
        details.set_variable = None;
        return (None, details);
    }
    // Scripts can use the same key. Only the command envelope belongs to the avatar extension.
    if variable.name != AVATAR_VARIABLE || !variable.value.trim_start().starts_with('{') {
        return (None, details);
    }
    let Ok(value) = serde_json::from_str::<Value>(&variable.value) else { return (None, details) };
    if value.get("requestId").is_none() || value.get("textureIds").is_none() {
        return (None, details);
    }
    let request = parse_request(&value, &variable.value);
    details.set_variable = None;
    (request, details)
}

fn parse_request(value: &Value, raw: &str) -> Option<AvatarRequest> {
    if raw.encode_utf16().count() > REQUEST_MAX_UTF16 {
        return None;
    }
    let request_id = value.get("requestId")?.as_str()?;
    if request_id.encode_utf16().count() > REQUEST_ID_MAX_UTF16 {
        return None;
    }
    let texture_ids = parse_texture_ids(value.get("textureIds"));
    Some(AvatarRequest { request_id: request_id.to_owned(), texture_ids })
}

fn parse_texture_ids(value: Option<&Value>) -> Option<Vec<String>> {
    let values = value?.as_array()?;
    if !(1..=AvatarTextures::MAX).contains(&values.len()) {
        return None;
    }
    let mut ids = Vec::with_capacity(values.len());
    for value in values {
        let id = value.as_str()?;
        let length = id.encode_utf16().count();
        if id.is_empty() || length > TEXTURE_ID_MAX_UTF16 || ids.iter().any(|existing| existing == id) {
            return None;
        }
        ids.push(id.to_owned());
    }
    Some(ids)
}

pub fn resolve(texture_ids: &[String], catalog: &Value) -> Option<AvatarTextures> {
    let mut urls = HashMap::<String, String>::new();
    for part in local_admin::WOKA_PARTS {
        let Some(collections) = catalog.get(part).and_then(|part| part.get("collections")).and_then(Value::as_array)
        else {
            continue;
        };
        for collection in collections {
            let Some(textures) = collection.get("textures").and_then(Value::as_array) else { continue };
            for texture in textures {
                let (Some(id), Some(url)) =
                    (texture.get("id").and_then(Value::as_str), texture.get("url").and_then(Value::as_str))
                else {
                    continue;
                };
                urls.entry(id.to_owned()).or_insert_with(|| url.to_owned());
            }
        }
    }
    let textures = texture_ids
        .iter()
        .map(|id| urls.get(id).map(|url| Texture { id: id.clone(), url: url.clone() }))
        .collect::<Option<Vec<_>>>()?;
    AvatarTextures::new(textures)
}

pub async fn resolve_for(
    app: &AppState,
    room_id: &str,
    identifier: &str,
    texture_ids: &[String],
) -> Result<AvatarTextures, String> {
    let catalog = match app.admin.as_ref().filter(|admin| admin.has("api/woka/list")) {
        Some(admin) => admin.list("/api/woka/list", room_id, identifier).await?,
        None => local_admin::woka_catalog().clone(),
    };
    resolve(texture_ids, &catalog).ok_or_else(|| "requested avatar textures are unavailable".to_owned())
}

#[derive(Debug)]
pub struct AvatarResult {
    pub request_id: String,
    pub textures: Result<AvatarTextures, String>,
}

struct Pending {
    request_id: String,
    deadline: Instant,
    task: JoinHandle<Result<AvatarTextures, String>>,
}

#[derive(Default)]
pub struct AvatarSlot {
    pending: Option<Pending>,
}

enum Completion {
    Deadline,
    Task(Result<Result<AvatarTextures, String>, tokio::task::JoinError>),
}

impl AvatarSlot {
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn cancel(&mut self) -> Option<String> {
        let pending = self.pending.take()?;
        pending.task.abort();
        Some(pending.request_id)
    }

    pub fn start(
        &mut self,
        request_id: String,
        lookup: impl Future<Output = Result<AvatarTextures, String>> + Send + 'static,
    ) {
        self.start_with_deadline(request_id, lookup, DEADLINE);
    }

    fn start_with_deadline(
        &mut self,
        request_id: String,
        lookup: impl Future<Output = Result<AvatarTextures, String>> + Send + 'static,
        deadline: Duration,
    ) {
        let deadline = Instant::now() + deadline;
        let task = tokio::spawn(lookup);
        self.pending = Some(Pending { request_id, deadline, task });
    }

    pub async fn settled(&mut self) -> Option<AvatarResult> {
        let completion = {
            let pending = self.pending.as_mut()?;
            if Instant::now() >= pending.deadline {
                Completion::Deadline
            } else {
                tokio::select! {
                    biased;
                    _ = sleep_until(pending.deadline) => Completion::Deadline,
                    result = &mut pending.task => Completion::Task(result),
                }
            }
        };
        let pending = self.pending.take()?;
        let textures = match completion {
            Completion::Deadline => {
                pending.task.abort();
                Err("avatar lookup deadline elapsed".to_owned())
            }
            Completion::Task(Ok(result)) => result,
            Completion::Task(Err(_)) => Err("avatar lookup task failed".to_owned()),
        };
        Some(AvatarResult { request_id: pending.request_id, textures })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn avatar_message(value: &str) -> pb::SetPlayerDetailsMessage {
        pb::SetPlayerDetailsMessage {
            outline_color: Some(0x123456),
            set_variable: Some(pb::SetPlayerVariableMessage {
                name: AVATAR_VARIABLE.into(),
                value: value.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn split_removes_the_reserved_request_and_preserves_other_details() {
        let (request, details) = split(avatar_message(r#"{"requestId":"req-1","textureIds":["body"]}"#));

        assert_eq!(request, Some(AvatarRequest { request_id: "req-1".into(), texture_ids: Some(vec!["body".into()]) }));
        assert_eq!(details.outline_color, Some(0x123456));
        assert!(details.set_variable.is_none());
    }

    #[test]
    fn split_ignores_acknowledgements_and_preserves_ordinary_variables() {
        let ack = pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage { name: ACK_VARIABLE.into(), ..Default::default() }),
            ..Default::default()
        };
        assert!(split(ack).0.is_none());

        let ordinary = pb::SetPlayerDetailsMessage {
            set_variable: Some(pb::SetPlayerVariableMessage { name: "custom".into(), ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(split(ordinary).1.set_variable.unwrap().name, "custom");
    }

    #[test]
    fn ordinary_avatar_state_remains_a_script_variable() {
        for value in ["", r#""blue""#, r#"{"requestId":"script","color":"blue"}"#, "false"] {
            let message = avatar_message(value);
            assert_eq!(split(message.clone()), (None, message));
        }
    }

    #[test]
    fn invalid_envelopes_without_a_bounded_request_id_cannot_be_acknowledged() {
        assert!(split(avatar_message("not json")).0.is_none());
        let oversized =
            format!(r#"{{"requestId":"req","textureIds":["body"],"padding":"{}"}}"#, "x".repeat(REQUEST_MAX_UTF16));
        assert!(split(avatar_message(&oversized)).0.is_none());
        let long_id = serde_json::json!({"requestId": "x".repeat(REQUEST_ID_MAX_UTF16 + 1), "textureIds": ["body"]});
        assert!(split(avatar_message(&long_id.to_string())).0.is_none());
        let long_non_bmp_id =
            serde_json::json!({"requestId": "🧡".repeat(REQUEST_ID_MAX_UTF16 / 2 + 1), "textureIds": ["body"]});
        assert!(split(avatar_message(&long_non_bmp_id.to_string())).0.is_none());
    }

    #[test]
    fn texture_id_validation_uses_utf16_bounds_and_rejects_duplicates() {
        let valid = serde_json::json!({
            "requestId": "ok",
            "textureIds": ["🧡".repeat(TEXTURE_ID_MAX_UTF16 / 2)],
        });
        assert_eq!(split(avatar_message(&valid.to_string())).0.unwrap().texture_ids.unwrap().len(), 1);

        for texture_ids in [
            serde_json::json!([]),
            serde_json::json!(["body", "body"]),
            serde_json::json!([""]),
            serde_json::json!(["🧡".repeat(TEXTURE_ID_MAX_UTF16 / 2 + 1)]),
            serde_json::json!([1]),
            serde_json::json!(["body", "eyes", "hair", "hat", "clothes", "accessory", "woka", "extra"]),
        ] {
            let value = serde_json::json!({"requestId": "ok", "textureIds": texture_ids});
            assert!(split(avatar_message(&value.to_string())).0.unwrap().texture_ids.is_none());
        }
    }

    #[test]
    fn resolver_keeps_first_catalog_urls_and_returns_requested_order() {
        let catalog = serde_json::json!({
            "woka": {"collections": [{"textures": [{"id": "shared", "url": "/first.png"}]}]},
            "body": {"collections": [
                {"textures": "malformed"},
                {"textures": [{"id": "body", "url": "/body.png"}, {"id": "shared", "url": "/later.png"}]}
            ]},
            "eyes": null
        });
        let ids = ["body".to_owned(), "shared".to_owned()];
        let textures = resolve(&ids, &catalog).unwrap();

        assert_eq!(
            textures.as_slice(),
            [
                Texture { id: "body".into(), url: "/body.png".into() },
                Texture { id: "shared".into(), url: "/first.png".into() },
            ]
        );
        assert!(resolve(&["missing".into()], &catalog).is_none());
        assert!(resolve(&["body".into()], &Value::Null).is_none());
    }

    #[test]
    fn embedded_woka_data_resolves_the_local_login_texture() {
        let textures = resolve(&["male1".into()], local_admin::woka_catalog()).unwrap();
        assert_eq!(textures.as_slice()[0].id, "male1");
    }

    #[tokio::test]
    async fn slot_rejects_a_lookup_that_exceeds_its_deadline() {
        assert_eq!(DEADLINE, Duration::from_secs(8));
        let mut slot = AvatarSlot::default();
        slot.start_with_deadline("slow".into(), std::future::pending(), Duration::from_millis(10));

        let result = slot.settled().await.unwrap();

        assert_eq!(result.request_id, "slow");
        assert_eq!(result.textures.unwrap_err(), "avatar lookup deadline elapsed");
        assert!(!slot.is_pending());
    }

    #[tokio::test]
    async fn deadline_wins_when_the_lookup_is_already_ready() {
        let textures = AvatarTextures::new(vec![Texture { id: "hat".into(), url: "/hat.png".into() }]).unwrap();
        let mut slot = AvatarSlot::default();
        slot.start_with_deadline("late".into(), async move { Ok(textures) }, Duration::ZERO);

        let result = slot.settled().await.unwrap();

        assert_eq!(result.textures.unwrap_err(), "avatar lookup deadline elapsed");
    }

    #[tokio::test]
    async fn a_new_request_cancels_the_previous_lookup_and_returns_its_id() {
        let mut slot = AvatarSlot::default();
        slot.start_with_deadline("old".into(), std::future::pending(), Duration::from_secs(1));

        assert_eq!(slot.cancel().as_deref(), Some("old"));
        assert!(!slot.is_pending());
    }
}
