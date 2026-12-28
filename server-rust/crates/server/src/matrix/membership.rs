//! Synapse has one membership per account. Serialize changes per room because a
//! power-level update replaces the whole room event, including other accounts.
use super::Matrix;
use crate::session::Session;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

type Room = Mutex<HashMap<String, Presence>>;

#[derive(Default)]
pub(super) struct Rooms(parking_lot::Mutex<HashMap<String, Arc<Room>>>);

impl Rooms {
    fn get(&self, room: &str) -> Arc<Room> {
        let mut rooms = self.0.lock();
        if let Some(current) = rooms.get(room) {
            return current.clone();
        }
        // A failed restore can outlive the last tab. Reclaim only idle, empty rooms.
        rooms.retain(|_, room| Arc::get_mut(room).is_none_or(|users| !users.get_mut().is_empty()));
        rooms.entry(room.to_owned()).or_default().clone()
    }
}

#[derive(Default)]
struct Presence {
    tabs: usize,
    moderators: usize,
    grant: Option<TemporaryGrant>,
}

struct TemporaryGrant {
    previous: Option<Value>,
}

pub(crate) struct Membership {
    pub(crate) user: String,
    room: Arc<Room>,
    moderator: bool,
}

impl Matrix {
    pub async fn delete_room(&self, room: &str) -> Result<(), String> {
        let members = self.rooms.get(room);
        let mut users = members.lock().await;
        self.remove_all_members(room).await?;
        users.clear();
        Ok(())
    }

    pub(crate) async fn enter_area(&self, room: &str, user: String, session: &Session) -> Result<Membership, String> {
        let members = self.rooms.get(room);
        let mut users = members.lock().await;
        if session.is_disconnecting() {
            return Err("Chat session closed".into());
        }
        if let Some(presence) = users.get_mut(&user)
            && presence.moderators == 0
            && let Some(grant) = &presence.grant
        {
            self.restore_power(room, &user, grant).await?;
            presence.grant = None;
            if presence.tabs == 0 {
                users.remove(&user);
            }
            if session.is_disconnecting() {
                return Err("Chat session closed".into());
            }
        }
        if !users.contains_key(&user) {
            self.invite(&user, room).await?;
        }
        let presence = users.entry(user.clone()).or_default();
        presence.tabs += 1;
        let moderator = session.info.tags.iter().any(|tag| tag == "admin") && !session.is_disconnecting();
        if moderator {
            presence.moderators += 1;
            if presence.grant.is_none() {
                match self.grant_moderator(room, &user).await {
                    Ok(grant) => presence.grant = grant,
                    Err(error) => tracing::warn!(%room, %error, "could not grant area moderation"),
                }
            }
        }
        drop(users);
        Ok(Membership { user, room: members, moderator })
    }

    pub(crate) async fn leave_area(&self, room: &str, member: Membership) {
        let mut users = member.room.lock().await;
        let user = &member.user;
        let Some(presence) = users.get_mut(user) else { return };
        presence.tabs -= 1;
        if member.moderator {
            presence.moderators -= 1;
        }
        if presence.moderators == 0
            && let Some(grant) = &presence.grant
        {
            match self.restore_power(room, user, grant).await {
                Ok(()) => presence.grant = None,
                Err(error) => tracing::warn!(%room, %error, "could not restore area permissions"),
            }
        }
        if presence.tabs == 0 {
            if presence.grant.is_none() {
                users.remove(user);
            }
            if let Err(error) = self.kick(user, room).await {
                tracing::warn!(%room, %error, "could not remove the last tab from the area");
            }
        }
    }

    async fn grant_moderator(&self, room: &str, user: &str) -> Result<Option<TemporaryGrant>, String> {
        let path = format!("_matrix/client/r0/rooms/{room}/state/m.room.power_levels");
        let mut levels = self.admin_call(reqwest::Method::GET, &path, None).await?;
        let previous = levels["users"].get(user).cloned();
        if previous.as_ref().unwrap_or(&levels["users_default"]).as_i64().unwrap_or(0) >= 50 {
            return Ok(None);
        }
        levels["users"][user] = json!(50);
        self.admin_call(reqwest::Method::PUT, &path, Some(&levels)).await?;
        Ok(Some(TemporaryGrant { previous }))
    }

    async fn restore_power(&self, room: &str, user: &str, grant: &TemporaryGrant) -> Result<(), String> {
        let path = format!("_matrix/client/r0/rooms/{room}/state/m.room.power_levels");
        let mut levels = self.admin_call(reqwest::Method::GET, &path, None).await?;
        // Preserve changes made by another administrator during the visit.
        if levels["users"][user] != 50 {
            return Ok(());
        }
        let users = levels["users"].as_object_mut().ok_or("missing Matrix power levels")?;
        if let Some(previous) = &grant.previous {
            users.insert(user.to_owned(), previous.clone());
        } else {
            users.remove(user);
        }
        self.admin_call(reqwest::Method::PUT, &path, Some(&levels)).await.map(drop)
    }
}
