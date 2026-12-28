//! Synapse has one membership per account. Serialize changes per room because a
//! power-level update replaces the whole room event, including other accounts.
mod shared;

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
    grant: Option<Arc<TemporaryGrant>>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct TemporaryGrant {
    previous: Option<Value>,
}

pub(crate) struct Membership {
    pub(crate) user: String,
    source: Source,
}

enum Source {
    Local { room: Arc<Room>, moderator: bool },
    Shared(shared::Visit),
}

pub(super) fn start(matrix: &Arc<Matrix>) {
    shared::start(matrix)
}

impl Matrix {
    pub async fn delete_room(&self, room: &str) -> Result<(), String> {
        if self.shared_areas {
            return shared::delete(self, room).await;
        }
        let members = self.rooms.get(room);
        let mut users = members.lock().await;
        self.remove_all_members(room).await?;
        users.clear();
        Ok(())
    }

    pub(crate) async fn enter_area(
        self: &Arc<Self>,
        room: &str,
        user: String,
        session: &Session,
    ) -> Result<Membership, String> {
        if self.shared_areas {
            let visit = shared::enter(self, room, &user, session).await?;
            return Ok(Membership { user, source: Source::Shared(visit) });
        }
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
        Ok(Membership { user, source: Source::Local { room: members, moderator } })
    }

    pub(crate) async fn leave_area(self: &Arc<Self>, room: &str, member: Membership) {
        let user = &member.user;
        let (members, moderator) = match member.source {
            Source::Shared(visit) => return shared::leave(self, room, user, visit).await,
            Source::Local { room, moderator } => (room, moderator),
        };
        let mut users = members.lock().await;
        let Some(presence) = users.get_mut(user) else { return };
        presence.tabs -= 1;
        if moderator {
            presence.moderators -= 1;
        }
        if presence.moderators == 0
            && let Some(grant) = &presence.grant
        {
            match self.restore_power(room, user, grant).await {
                Ok(()) => presence.grant = None,
                Err(error) => {
                    tracing::warn!(%room, %error, "could not restore area permissions");
                    if moderator && presence.tabs > 0 {
                        self.retry_restore(room, &members, user, grant);
                    }
                }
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

    fn retry_restore(self: &Arc<Self>, room: &str, members: &Arc<Room>, user: &str, grant: &Arc<TemporaryGrant>) {
        let matrix = Arc::downgrade(self);
        let users = Arc::downgrade(members);
        let grant = Arc::downgrade(grant);
        let room = room.to_owned();
        let user = user.to_owned();
        tokio::spawn(async move {
            let mut delay = 1;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                let (Some(matrix), Some(users), Some(grant)) = (matrix.upgrade(), users.upgrade(), grant.upgrade())
                else {
                    return;
                };
                let mut users = users.lock().await;
                let Some(presence) = users.get_mut(&user) else { return };
                if presence.tabs == 0
                    || presence.moderators > 0
                    || !presence.grant.as_ref().is_some_and(|current| Arc::ptr_eq(current, &grant))
                {
                    return;
                }
                match matrix.restore_power(&room, &user, &grant).await {
                    Ok(()) => {
                        presence.grant = None;
                        return;
                    }
                    Err(error) => tracing::warn!(%room, %error, "retrying area permission restore"),
                }
                delay = (delay * 2).min(30);
            }
        });
    }

    async fn power_levels(&self, path: &str) -> Result<Value, String> {
        let levels = self.admin_call(reqwest::Method::GET, path, None).await?;
        if !levels.is_object() || !(levels["users"].is_null() || levels["users"].is_object()) {
            return Err("Invalid Matrix power levels".into());
        }
        Ok(levels)
    }

    async fn grant_moderator(&self, room: &str, user: &str) -> Result<Option<Arc<TemporaryGrant>>, String> {
        let Some((grant, levels)) = self.prepare_promotion(room, user).await? else { return Ok(None) };
        self.put_promotion(room, &levels).await?;
        Ok(Some(Arc::new(grant)))
    }

    async fn prepare_promotion(&self, room: &str, user: &str) -> Result<Option<(TemporaryGrant, Value)>, String> {
        let path = format!("_matrix/client/r0/rooms/{room}/state/m.room.power_levels");
        let mut levels = self.power_levels(&path).await?;
        let previous = levels["users"].get(user).cloned();
        if previous.as_ref().unwrap_or(&levels["users_default"]).as_i64().unwrap_or(0) >= 50 {
            return Ok(None);
        }
        levels["users"][user] = json!(50);
        Ok(Some((TemporaryGrant { previous }, levels)))
    }

    async fn put_promotion(&self, room: &str, levels: &Value) -> Result<(), String> {
        let path = format!("_matrix/client/r0/rooms/{room}/state/m.room.power_levels");
        if let Err(error) = self.call(reqwest::Method::PUT, &path, Some(levels)).await {
            if error.status.is_some_and(|status| status < 500 && status != 408) {
                return Err(error.message);
            }
            // A lost response does not establish whether Synapse applied the promotion.
            tracing::warn!(%room, "Matrix promotion outcome unknown, retaining previous power level");
        }
        Ok(())
    }

    async fn restore_power(&self, room: &str, user: &str, grant: &TemporaryGrant) -> Result<(), String> {
        let path = format!("_matrix/client/r0/rooms/{room}/state/m.room.power_levels");
        let mut levels = self.power_levels(&path).await?;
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

#[cfg(test)]
mod tests {
    use super::super::tests::configured_matrix;
    use super::*;
    use axum::{Json, Router, http::StatusCode, routing::get};
    use std::time::Duration;

    async fn fixture(
        first_status: StatusCode,
        level: i64,
    ) -> (Arc<Matrix>, tokio::sync::mpsc::UnboundedReceiver<Value>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let route = get(move || async move { Json(json!({"users":{"alice":level,"bob":75}})) }).put(
            move |Json(body): Json<Value>| {
                tx.send(body).unwrap();
                let initial = first.swap(false, std::sync::atomic::Ordering::Relaxed);
                async move { if initial { first_status } else { StatusCode::OK } }
            },
        );
        let matrix = configured_matrix(
            Router::new()
                .route("/_matrix/client/r0/rooms/!area:d/state/m.room.power_levels", route)
                .fallback(|| async { Json(json!({})) }),
        )
        .await;
        (matrix, rx)
    }

    #[tokio::test]
    async fn a_lost_promotion_reply_retains_the_previous_power() {
        let (matrix, mut writes) = fixture(StatusCode::BAD_GATEWAY, 15).await;
        let grant = matrix.grant_moderator("!area:d", "alice").await.unwrap().unwrap();
        assert_eq!(writes.try_recv().unwrap()["users"]["alice"], 50);
        assert_eq!(grant.previous, Some(json!(15)));
    }

    #[tokio::test]
    async fn explicit_refusals_do_not_create_a_restore_and_external_changes_win() {
        let (matrix, mut writes) = fixture(StatusCode::FORBIDDEN, 15).await;
        assert!(matrix.grant_moderator("!area:d", "alice").await.is_err());
        assert_eq!(writes.try_recv().unwrap()["users"]["alice"], 50);
        let (matrix, mut writes) = fixture(StatusCode::OK, 75).await;
        matrix.restore_power("!area:d", "alice", &TemporaryGrant { previous: None }).await.unwrap();
        assert!(writes.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_last_moderator_exit_retries_while_a_regular_tab_is_present() {
        let (matrix, mut writes) = fixture(StatusCode::SERVICE_UNAVAILABLE, 50).await;
        let room = matrix.rooms.get("!area:d");
        room.lock().await.insert(
            "alice".into(),
            Presence { tabs: 2, moderators: 1, grant: Some(TemporaryGrant { previous: Some(json!(15)) }.into()) },
        );
        matrix
            .leave_area(
                "!area:d",
                Membership { user: "alice".into(), source: Source::Local { room: room.clone(), moderator: true } },
            )
            .await;
        for _ in 0..2 {
            let update = tokio::time::timeout(Duration::from_secs(4), writes.recv()).await.unwrap().unwrap();
            assert_eq!(update, json!({"users":{"alice":15,"bob":75}}));
        }
        let users = room.lock().await;
        assert!(users["alice"].grant.is_none());
        assert_eq!(users["alice"].tabs, 1);
    }
}
