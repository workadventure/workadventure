//! Room-specific conference credentials stay on the server.
use super::{AppState, bbb, pb};
use crate::{
    room_actor::{MeetingDetails, MeetingMap, MeetingProvider},
    room_map,
    session::SessionInfo,
};
use pb::{answer_message::Answer, query_message::Query};
use serde_json::{Value, json};
use wa_core::wam::{Wam, meeting_tag};

pub(super) struct Settings<'a> {
    pub(super) url: &'a str,
    pub(super) secret: &'a str,
    pub(super) issuer: Option<&'a str>,
}

fn settings<'a>(
    details: &'a Value,
    env: &'a std::collections::HashMap<String, String>,
    provider: MeetingProvider,
) -> Option<Settings<'a>> {
    let (key, url, secret) = match provider {
        MeetingProvider::Jitsi => ("jitsi", "JITSI_URL", "SECRET_JITSI_KEY"),
        MeetingProvider::BigBlueButton => ("bbb", "BBB_URL", "BBB_SECRET"),
    };
    let data = &details["thirdParty"][key];
    let get = |field: &str, key: &str| {
        (if data.is_null() { env.get(key).map(String::as_str) } else { data[field].as_str() }).filter(|v| !v.is_empty())
    };
    Some(Settings { url: get("url", url)?, secret: get("secret", secret)?, issuer: get("iss", "JITSI_ISS") })
}

async fn moderator(
    app: &AppState,
    actor: &super::RoomHandle,
    info: &SessionInfo,
    details: &MeetingDetails,
    meeting: &str,
    provider: MeetingProvider,
) -> bool {
    let jitsi = provider == MeetingProvider::Jitsi;
    if info.tags.iter().any(|t| t == "admin") {
        return true;
    }
    let room = &info.room_id;
    let fallback;
    let current = if let Some(current) = &details.current {
        current
    } else {
        let path = room_map::map_ref(app, room, &details.settings).map(|m| m.path);
        let wam = match &path {
            Some(path) => {
                // An alias can lag behind another room's acknowledged, still pending edit.
                let (generation, revision, bytes) = app.storage.read_versioned(path).await;
                if generation != app.storage.generation(path) || revision != app.storage.latest_revision(path) {
                    return false;
                }
                bytes.and_then(|data| Wam::parse(&data))
            }
            None => None,
        };
        fallback = MeetingMap {
            source: room_map::source(&app.config, &details.settings, path.as_deref().zip(wam.as_ref())),
            jitsi_tag: wam.as_ref().filter(|_| jitsi).and_then(|w| w.jitsi_room_admin_tag(room, meeting)),
        };
        &fallback
    };
    // WAM registrations override Tiled ones. A matching tag is authoritative even during a TMJ outage.
    if let Some(tag) = &current.jitsi_tag {
        return !tag.is_empty() && info.tags.contains(tag);
    }
    if let (Some(snapshot), Some(room_map::MapSource::Remote(url))) = (&details.tags, &current.source)
        && &snapshot.url == url
    {
        return snapshot.rules.tag(meeting, jitsi).map_or(!jitsi, |tag| !tag.is_empty() && info.tags.contains(tag));
    }
    let Ok(map) = room_map::load_tmj(app, current.source.as_ref()).await else {
        let _ = actor.send(super::RoomCmd::MeetingMapUnavailable { version: details.version, provider }).await;
        return false;
    };
    let tag = meeting_tag(&map, None, room, meeting, jitsi);
    match tag {
        Some(tag) => !tag.is_empty() && info.tags.contains(&tag),
        None => !jitsi,
    }
}

fn jitsi_token(
    settings: &Settings<'_>,
    room: &str,
    user: i32,
    name: &str,
    moderator: bool,
) -> Result<pb::JitsiJwtAnswer, &'static str> {
    // Prosody checks the XMPP domain, while the browser needs the original URL and port.
    let endpoint = if settings.url.contains("://") {
        reqwest::Url::parse(settings.url)
    } else {
        reqwest::Url::parse(&format!("https://{}", settings.url))
    }
    .map_err(|_| "Invalid Jitsi URL")?;
    let domain = endpoint.host_str().ok_or("Invalid Jitsi URL")?;
    let mut claims = json!({
        "context":{"user":{"id":user,"name":name,"moderator":moderator},
                   "features":{"livestreaming":moderator,"recording":moderator}},
        "sub":domain,"room":room,"moderator":moderator,"aud":"jitsi","exp":crate::jwt::now_secs()+86400
    });
    if let Some(issuer) = settings.issuer {
        claims["iss"] = issuer.into();
    }
    let jwt = jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(settings.secret.as_bytes()),
    )
    .map_err(|_| "Could not sign Jitsi token")?;
    Ok(pb::JitsiJwtAnswer { jwt, url: settings.url.to_owned() })
}

pub(super) async fn answer(
    app: &AppState,
    room: super::RoomHandle,
    session: &crate::session::Session,
    name: &str,
    query: Query,
) -> Result<Answer, &'static str> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let info = &session.info;
    let jitsi_room = match &query {
        Query::JitsiJwtQuery(q) if !info.tags.iter().any(|t| t == "admin") => Some(q.jitsi_room.clone()),
        _ => None,
    };
    room.send(super::RoomCmd::MeetingDetails { jitsi_room, reply: tx }).await.map_err(|_| "Room closed")?;
    let details = rx.await.map_err(|_| "Room closed")?;
    // The room processes MeetingDetails after the pending Join in the same mailbox.
    let user = session.user_id().ok_or("Not joined")?;
    if app.admin.is_some() && details.settings.get("group").is_none() {
        return Err("Could not load meeting settings");
    }
    match query {
        Query::JitsiJwtQuery(q) => {
            let settings = settings(&details.settings, &app.config.raw, MeetingProvider::Jitsi)
                .ok_or("You must set the SECRET_JITSI_KEY key to the secret to generate JWT tokens for Jitsi.")?;
            let admin = moderator(app, &room, info, &details, &q.jitsi_room, MeetingProvider::Jitsi).await;
            jitsi_token(&settings, &q.jitsi_room, user, name, admin).map(Answer::JitsiJwtAnswer)
        }
        Query::JoinBbbMeetingQuery(q) => {
            let settings = settings(&details.settings, &app.config.raw, MeetingProvider::BigBlueButton)
                .ok_or_else(|| {
                    if details.settings["thirdParty"]["bbb"].is_object() {
                        "Unable to join the conference because the room's BigBlueButton secret or URL is missing."
                    } else {
                        "Unable to join the conference because either the BBB_URL or BBB_SECRET environment variables are not set."
                    }
                })?;
            let admin =
                moderator(app, &room, info, &details, &q.local_meeting_id, MeetingProvider::BigBlueButton).await;
            bbb::join(app, &settings, &q, user, name, &info.room_id, admin).await.map(Answer::JoinBbbMeetingAnswer)
        }
        _ => Err("Unknown meeting query"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tenant_settings_never_inherit_a_global_secret() {
        let env = [("JITSI_URL".into(), "global".into()), ("SECRET_JITSI_KEY".into(), "key".into())].into();
        assert!(settings(&Value::Null, &env, MeetingProvider::Jitsi).is_some());
        assert!(settings(&json!({"thirdParty":{"jitsi":{"url":"tenant"}}}), &env, MeetingProvider::Jitsi).is_none());
    }

    #[test]
    fn jitsi_subject_is_the_xmpp_domain_and_the_browser_keeps_the_endpoint() {
        for url in ["meet.test", "meet.test:8443", "https://Meet.Test:8443/", "http://meet.test/jitsi/"] {
            let settings = Settings { url, secret: "test", issuer: Some("wa") };
            let answer = jitsi_token(&settings, "meeting", 7, "Alice", false).unwrap();
            assert_eq!(answer.url, url);
            assert_eq!(crate::jwt::open("test", &answer.jwt).unwrap()["sub"], "meet.test");
        }
    }

    #[test]
    fn both_jitsi_plugins_receive_the_same_role() {
        let settings = Settings { url: "meet.test", secret: "test", issuer: Some("wa") };
        for role in [false, true] {
            let reply = jitsi_token(&settings, "meeting", 7, "Alice", role).unwrap();
            let claims = crate::jwt::open("test", &reply.jwt).unwrap();
            assert_eq!(claims["moderator"], role);
            assert_eq!(claims["context"]["user"]["moderator"], role);
            assert_eq!(claims["context"]["features"]["recording"], role);
            assert_eq!(claims["iss"], "wa");
            assert_eq!(claims["room"], "meeting");
            assert_eq!(claims["aud"], "jitsi");
        }
    }
}
