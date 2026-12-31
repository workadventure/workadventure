//! Synapse has one membership per account. Serialize changes per room because a
//! power-level update replaces the whole room event, including other accounts.
mod shared;

use super::{InviteError, Matrix, room_path};
use crate::session::Session;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

const POWER_LEVELS: &str = "state/m.room.power_levels";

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
    visit: Arc<()>,
    pending_kick: bool,
    retrying: bool,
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
    Local { room: Arc<Room>, moderator: bool, visit: Arc<()> },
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
        // The client declares its account. This one keeps every area room usable.
        if user == self.admin_id() {
            return Err("The Matrix server account cannot visit an area".into());
        }
        self.require_area_room(room).await?;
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
            if session.is_disconnecting() {
                return Err("Chat session closed".into());
            }
        }
        if users.get(&user).is_none_or(|presence| presence.tabs == 0) {
            match self.invite(&user, room).await {
                Ok(()) => {}
                Err(InviteError::Refused(error)) => return Err(error),
                Err(InviteError::Unconfirmed(error)) => {
                    let presence = Presence { pending_kick: true, retrying: true, ..Default::default() };
                    self.retry_cleanup(room, &members, &user, presence.visit.clone());
                    users.insert(user, presence);
                    return Err(error);
                }
            }
            users.insert(user.clone(), Presence::default());
        }
        let presence = users.get_mut(&user).expect("invited account");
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
        let visit = presence.visit.clone();
        drop(users);
        Ok(Membership { user, source: Source::Local { room: members, moderator, visit } })
    }

    pub(crate) async fn leave_area(self: &Arc<Self>, room: &str, member: Membership) {
        let user = &member.user;
        let (members, moderator, visit) = match member.source {
            Source::Shared(visit) => return shared::leave(self, room, user, visit).await,
            Source::Local { room, moderator, visit } => (room, moderator, visit),
        };
        let mut users = members.lock().await;
        let Some(presence) = users.get_mut(user) else { return };
        if !Arc::ptr_eq(&presence.visit, &visit) {
            return;
        }
        presence.tabs -= 1;
        if moderator {
            presence.moderators -= 1;
        }
        presence.pending_kick = presence.tabs == 0;
        if self.cleanup_visit(room, user, presence).await {
            if presence.tabs == 0 {
                users.remove(user);
            }
        } else if !presence.retrying {
            presence.retrying = true;
            self.retry_cleanup(room, &members, user, visit);
        }
    }

    /// A successful kick and a successful power restore are independent.
    async fn cleanup_visit(&self, room: &str, user: &str, presence: &mut Presence) -> bool {
        if presence.moderators == 0
            && let Some(grant) = &presence.grant
        {
            match self.restore_power(room, user, grant).await {
                Ok(()) => presence.grant = None,
                Err(error) => tracing::warn!(%room, %error, "Matrix power restoration pending"),
            }
        }
        if presence.pending_kick {
            presence.pending_kick = !self.finish_departure(room, user).await;
        }
        !presence.pending_kick && (presence.moderators > 0 || presence.grant.is_none())
    }

    async fn finish_departure(&self, room: &str, user: &str) -> bool {
        // A visit recorded in Redis by another server must not remove the account that manages the room.
        if user == self.admin_id() {
            return true;
        }
        let Err(error) = self.kick(user, room).await else { return true };
        // A previous kick may have succeeded before its reply or Redis commit was lost.
        if matches!(self.membership_state(room, user).await.as_deref(), Some("leave" | "ban")) {
            return true;
        }
        tracing::warn!(%room, %error, "Matrix departure pending");
        false
    }

    fn retry_cleanup(self: &Arc<Self>, room: &str, members: &Arc<Room>, user: &str, visit: Arc<()>) {
        let matrix = Arc::downgrade(self);
        let users = Arc::downgrade(members);
        let room = room.to_owned();
        let user = user.to_owned();
        tokio::spawn(async move {
            let mut delay = 1;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                let (Some(matrix), Some(users)) = (matrix.upgrade(), users.upgrade()) else { return };
                let mut users = users.lock().await;
                let Some(presence) = users.get_mut(&user) else { return };
                if !Arc::ptr_eq(&presence.visit, &visit) {
                    return;
                }
                if matrix.cleanup_visit(&room, &user, presence).await {
                    presence.retrying = false;
                    if presence.tabs == 0 {
                        users.remove(&user);
                    }
                    return;
                }
                delay = (delay * 2).min(30);
            }
        });
    }

    async fn power_levels(&self, room: &str) -> Result<Value, String> {
        let levels = self.admin_call(reqwest::Method::GET, &room_path(room, POWER_LEVELS)?, None).await?;
        if !levels.is_object() || !(levels["users"].is_null() || levels["users"].is_object()) {
            return Err("Invalid Matrix power levels".into());
        }
        Ok(levels)
    }

    async fn grant_moderator(&self, room: &str, user: &str) -> Result<Option<TemporaryGrant>, String> {
        let Some((grant, levels)) = self.prepare_promotion(room, user).await? else { return Ok(None) };
        self.put_promotion(room, &levels).await?;
        Ok(Some(grant))
    }

    async fn prepare_promotion(&self, room: &str, user: &str) -> Result<Option<(TemporaryGrant, Value)>, String> {
        let mut levels = self.power_levels(room).await?;
        let previous = levels["users"].get(user).cloned();
        if previous.as_ref().unwrap_or(&levels["users_default"]).as_i64().unwrap_or(0) >= 50 {
            return Ok(None);
        }
        levels["users"][user] = json!(50);
        Ok(Some((TemporaryGrant { previous }, levels)))
    }

    async fn put_promotion(&self, room: &str, levels: &Value) -> Result<(), String> {
        let path = room_path(room, POWER_LEVELS)?;
        if let Err(error) = self.call(reqwest::Method::PUT, &path, Some(levels)).await {
            if error.is_refusal() {
                return Err(error.message);
            }
            // A lost response does not establish whether Synapse applied the promotion.
            tracing::warn!(%room, "Matrix promotion outcome unknown, retaining previous power level");
        }
        Ok(())
    }

    async fn restore_power(&self, room: &str, user: &str, grant: &TemporaryGrant) -> Result<(), String> {
        let mut levels = self.power_levels(room).await?;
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
        self.admin_call(reqwest::Method::PUT, &room_path(room, POWER_LEVELS)?, Some(&levels)).await.map(drop)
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
    async fn a_failed_final_departure_is_retried_without_another_visit() {
        let (tx, mut kicks) = tokio::sync::mpsc::unbounded_channel();
        let first = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let matrix = configured_matrix(
            Router::new()
                .route(
                    "/_matrix/client/r0/rooms/!area:d/kick",
                    axum::routing::post(move || {
                        tx.send(()).unwrap();
                        let failed = first.swap(false, std::sync::atomic::Ordering::Relaxed);
                        async move {
                            let status = if failed { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::OK };
                            (status, Json(json!({})))
                        }
                    }),
                )
                .fallback(|| async { Json(json!({"membership":"join"})) }),
        )
        .await;
        let room = matrix.rooms.get("!area:d");
        let visit = Arc::new(());
        room.lock().await.insert("alice".into(), Presence { tabs: 1, visit: visit.clone(), ..Default::default() });
        matrix
            .leave_area(
                "!area:d",
                Membership {
                    user: "alice".into(),
                    source: Source::Local { room: room.clone(), moderator: false, visit },
                },
            )
            .await;
        for _ in 0..2 {
            tokio::time::timeout(Duration::from_secs(4), kicks.recv()).await.unwrap().unwrap();
        }
        assert!(room.lock().await.is_empty());
    }

    #[tokio::test]
    async fn a_recorded_visit_of_the_server_account_ends_without_removing_it() {
        let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
        let matrix = configured_matrix(Router::new().fallback(move |uri: axum::http::Uri| {
            tx.send(uri.path().to_owned()).unwrap();
            async { Json(json!({})) }
        }))
        .await;
        assert!(matrix.finish_departure("!area:d", &matrix.admin_id()).await);
        assert_eq!(requests.try_recv().ok(), None);
    }

    #[tokio::test]
    async fn a_late_leave_cannot_remove_a_new_visit_after_room_cleanup() {
        let (matrix, _) = fixture(StatusCode::OK, 50).await;
        let room = matrix.rooms.get("!area:d");
        let old = Membership {
            user: "alice".into(),
            source: Source::Local { room: room.clone(), moderator: true, visit: Arc::new(()) },
        };
        room.lock().await.insert("alice".into(), Presence { tabs: 1, ..Default::default() });
        matrix.leave_area("!area:d", old).await;
        assert_eq!(room.lock().await["alice"].tabs, 1);
    }

    #[tokio::test]
    async fn a_failed_restore_is_retried_even_after_the_last_tab_was_kicked() {
        let (matrix, mut writes) = fixture(StatusCode::SERVICE_UNAVAILABLE, 50).await;
        let room = matrix.rooms.get("!area:d");
        let visit = Arc::new(());
        room.lock().await.insert(
            "alice".into(),
            Presence {
                tabs: 1,
                moderators: 1,
                grant: Some(TemporaryGrant { previous: Some(json!(15)) }),
                visit: visit.clone(),
                ..Default::default()
            },
        );
        matrix
            .leave_area(
                "!area:d",
                Membership {
                    user: "alice".into(),
                    source: Source::Local { room: room.clone(), moderator: true, visit },
                },
            )
            .await;
        for _ in 0..2 {
            let update = tokio::time::timeout(Duration::from_secs(4), writes.recv()).await.unwrap().unwrap();
            assert_eq!(update["users"]["alice"], 15);
        }
        assert!(room.lock().await.is_empty());
    }

    #[tokio::test]
    async fn the_last_moderator_exit_retries_while_a_regular_tab_is_present() {
        let (matrix, mut writes) = fixture(StatusCode::SERVICE_UNAVAILABLE, 50).await;
        let room = matrix.rooms.get("!area:d");
        let visit = Arc::new(());
        room.lock().await.insert(
            "alice".into(),
            Presence {
                tabs: 2,
                moderators: 1,
                grant: Some(TemporaryGrant { previous: Some(json!(15)) }),
                visit: visit.clone(),
                ..Default::default()
            },
        );
        matrix
            .leave_area(
                "!area:d",
                Membership {
                    user: "alice".into(),
                    source: Source::Local { room: room.clone(), moderator: true, visit },
                },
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
