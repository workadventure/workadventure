//! A player's moderation and admin messages: ban (by account or IP), global message, report, chat id.

use super::*;
use pb::client_to_server_message::Message as M;

/// A ban targets an account, not one tab. Room iteration order must not select a network.
pub(super) fn unique_user_ip(users: &[pb::WorldUser], uuid: &str) -> Result<Option<String>, &'static str> {
    let mut addresses = users.iter().filter(|user| user.uuid == uuid).map(|user| &user.ip_address);
    let Some(first) = addresses.next() else { return Ok(None) };
    if first.is_empty() || addresses.any(|ip| ip != first) {
        return Err("Cannot confirm a single address for this account");
    }
    Ok(Some(first.clone()))
}

fn sender_error(session: &crate::session::Session, reason: &str) {
    session.push(wire::direct(pb::server_to_client_message::Message::ErrorMessage(pb::ErrorMessage {
        message: format!("An error occurred in pusher: {reason}"),
    })));
}

async fn evict(
    app: &AppState,
    room: &crate::room_actor::RoomHandle,
    session: &crate::session::SessionInfo,
    uuid: String,
    reason: String,
    banned: bool,
) {
    let local = room.send(RoomCmd::Kick { uuid: uuid.clone(), reason: reason.clone(), banned });
    let remote =
        crate::moderation_peers::relay_ban(app, std::slice::from_ref(&session.room_id), &uuid, &reason, banned);
    let _ = tokio::join!(local, remote);
}

impl Logic {
    pub(super) async fn moderation(&mut self, message: M) {
        let session = self.parts_session.clone();
        match message {
            // handleBanPlayerMessage: admins only, silently ignored otherwise. Without an admin API a ban
            // cannot be stored: it falls back to a kick, as LocalAdmin's refusal does on the pusher.
            M::BanPlayerMessage(m) => {
                if !session.info.tags.iter().any(|t| t == "admin") {
                    return;
                }
                let reason = m.reason.trim().to_owned();
                let (Some(admin), false) = (self.app.admin.clone(), m.kick) else {
                    evict(&self.app, &self.room, &session.info, m.ban_user_uuid, reason, false).await;
                    return;
                };
                // A7: stored by the admin, which refuses the user from then on (A3); kicked anyway if it fails.
                let room = self.room.clone();
                let app = self.app.clone();
                tokio::spawn(async move {
                    // byIp: the address the server sees for the user, unless the moderator shares it.
                    let ip = if m.by_ip {
                        let users = crate::room_actor::world_users(&app, &session.info.world).await.unwrap_or_default();
                        unique_user_ip(&users, &m.ban_user_uuid)
                            .unwrap_or_default()
                            .filter(|ip| *ip != session.info.ip_address)
                    } else {
                        None
                    };
                    let message = if reason.is_empty() {
                        format!("User banned by admin {}", session.info.user_uuid)
                    } else {
                        reason.clone()
                    };
                    let banned = admin
                        .ban(
                            &m.ban_user_uuid,
                            &session.info.room_id,
                            &m.ban_user_name,
                            &message,
                            &session.info.user_uuid,
                            ip.as_deref(),
                        )
                        .await
                        .unwrap_or_else(|error| {
                            tracing::warn!(%error, "could not record the ban, kicking the user");
                            false
                        });
                    evict(&app, &room, &session.info, m.ban_user_uuid, reason, banned).await;
                });
            }
            // emitPlayGlobalMessage: admins only, to the room or to every room of the world.
            M::PlayGlobalMessage(m) => {
                if !session.info.tags.iter().any(|t| t == "admin") {
                    sender_error(&session, "Client is not an admin!");
                    return;
                }
                let app = self.app.clone();
                // The announcement shows who sent it; its "Join" button never leaves the sender's site.
                let announcement = pb::SendUserMessage {
                    r#type: m.r#type,
                    message: m.content,
                    sender_name: self.name.clone(),
                    sender_textures: wire::textures_to(&self.textures),
                    broadcast_to_world: m.broadcast_to_world,
                    join_url: same_origin_join_url(&m.join_url, &session.info.room_id),
                };
                tokio::spawn(async move {
                    let sender = &session.info.room_id;
                    let rooms = if m.broadcast_to_world {
                        match world_targets(&app, sender).await {
                            Ok(rooms) => rooms,
                            Err(error) => {
                                tracing::warn!(%error, "could not list the rooms of the world");
                                sender_error(&session, "Could not list the rooms of the world.");
                                return;
                            }
                        }
                    } else {
                        vec![sender.clone()]
                    };
                    crate::room_actor::announce_to_rooms(&app, &rooms, || RoomCmd::AdminMessage(announcement.clone()))
                        .await;
                });
            }
            M::ReportPlayerMessage(m) => {
                if let Some(admin) = self.app.admin.clone() {
                    tokio::spawn(async move {
                        if let Err(e) = admin
                            .report(
                                &m.reported_user_uuid,
                                &m.report_comment,
                                &session.info.user_uuid,
                                &session.info.room_id,
                            )
                            .await
                        {
                            tracing::warn!(error = %e, "the admin did not take a report");
                        }
                    });
                }
            }
            M::UpdateChatIdMessage(m) => {
                self.matrix_chat_id = Some(m.chat_id.clone());
                self.display_chat_id = None;
                if let Some(admin) = self.app.admin.clone() {
                    tokio::spawn(async move {
                        if let Err(e) = admin.update_chat_id(&m.email, &m.chat_id, &session.info.room_id).await {
                            tracing::warn!(error = %e, "the admin did not take a chat id");
                            sender_error(&session, &e);
                        }
                    });
                }
            }
            _ => {}
        }
    }
}

/// The room registry uses absolute URLs. Resolve the entire list before sending, as SocketManager does.
async fn world_targets(app: &AppState, sender: &str) -> Result<Vec<String>, String> {
    let base = reqwest::Url::parse(sender).map_err(|e| e.to_string())?;
    let resolve = |room: String| base.join(&room).map(String::from).map_err(|e| e.to_string());
    if let Some(admin) = &app.admin {
        let rooms = admin.rooms_from_same_world(sender, &[], true).await?;
        rooms.into_iter().map(|r| resolve(r.room_url)).collect()
    } else {
        // The picker percent-encodes paths. Browsers can also join the same WAM
        // with literal punctuation. Match each active room once by its storage key.
        let maps: std::collections::HashSet<_> = queries::local_world_rooms(app, sender)
            .await?
            .into_iter()
            .filter_map(|room| local_admin::wam_path(&room.room_url))
            .collect();
        let origin = base.origin().ascii_serialization();
        Ok(app
            .rooms
            .live_keys()
            .into_iter()
            .filter(|url| {
                local_admin::world_of(url).as_deref() == Some(origin.as_str())
                    && local_admin::wam_path(url).is_some_and(|key| maps.contains(&key))
            })
            .collect())
    }
}

/// The place an announcement leads to, as an absolute URL, if it stays on the sender's origin; empty otherwise
/// (another site, a scheme without an origin such as `javascript:`, or a room URL that does not parse).
fn same_origin_join_url(join_url: &str, sender_room_url: &str) -> String {
    if join_url.is_empty() {
        return String::new();
    }
    let Ok(room) = reqwest::Url::parse(sender_room_url) else { return String::new() };
    match room.join(join_url) {
        Ok(url) if url.origin() == room.origin() => url.into(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::same_origin_join_url;

    #[test]
    fn an_announcement_only_leads_to_a_place_of_the_senders_site() {
        let room = "https://play.test/@/acme/world/lobby";
        assert_eq!(same_origin_join_url("", room), "");
        assert_eq!(same_origin_join_url("#moveTo=stage", room), "https://play.test/@/acme/world/lobby#moveTo=stage");
        assert_eq!(
            same_origin_join_url("https://play.test/@/acme/world/hall#moveTo=stage", room),
            "https://play.test/@/acme/world/hall#moveTo=stage"
        );
        for elsewhere in [
            "https://evil.test/@/acme/world/lobby#moveTo=stage",
            "//evil.test/x",
            "http://play.test/@/acme/world/lobby",
            "https://play.test:8443/x",
            "javascript:alert(1)",
            "data:text/html,x",
        ] {
            assert_eq!(same_origin_join_url(elsewhere, room), "", "{elsewhere}");
        }
        assert_eq!(same_origin_join_url("#moveTo=stage", "not a url"), "");
    }
}
