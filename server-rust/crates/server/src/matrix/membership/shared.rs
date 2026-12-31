//! Redis-backed area visits. A tab owns its visit ID across socket replacement.
//! Persist both the previous power and cleanup work before changing Synapse.
mod lease;

use super::{InviteError, Matrix, Session, TemporaryGrant};
use futures_util::{StreamExt, stream};
use lease::Lease;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

type Accounts = HashMap<String, Account>;
const LIFETIME: u64 = 90_000;

#[derive(Serialize, Deserialize)]
struct Tab {
    moderator: bool,
    until: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Account {
    tabs: HashMap<String, Tab>,
    grant: Option<TemporaryGrant>,
    joined: bool,
}

impl Account {
    fn restore_needed(&self) -> bool {
        self.grant.is_some() && !self.tabs.values().any(|tab| tab.moderator)
    }
}

pub(super) struct Visit {
    id: String,
    _stop: tokio::sync::oneshot::Sender<()>,
}

pub(super) fn start(matrix: &Arc<Matrix>) {
    let matrix = Arc::downgrade(matrix);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let Some(matrix) = matrix.upgrade() else { return };
            let rooms = match lease::due(&matrix).await {
                Ok(rooms) => rooms,
                Err(error) => {
                    tracing::warn!(%error, "Matrix cleanup queue unavailable");
                    continue;
                }
            };
            let matrix = &matrix;
            stream::iter(rooms)
                .for_each_concurrent(4, |room| async move {
                    if let Err(error) = sweep(matrix, &room).await {
                        tracing::warn!(%error, %room, "could not reconcile Matrix area");
                    }
                })
                .await;
        }
    });
}

async fn sweep(matrix: &Matrix, room: &str) -> Result<(), String> {
    let lease = Lease::acquire(matrix, room).await?;
    lease
        .run(async {
            let (mut accounts, now) = lease.load().await?;
            for (user, account) in &mut accounts {
                account.tabs.retain(|_, tab| tab.until > now);
                reconcile(matrix, room, user, account).await;
            }
            persist(&lease, &mut accounts, now).await
        })
        .await
}

async fn persist(lease: &Lease<'_>, accounts: &mut Accounts, now: u64) -> Result<(), String> {
    accounts.retain(|_, account| account.joined || !account.tabs.is_empty() || account.grant.is_some());
    let deadline = accounts
        .values()
        .map(|account| {
            if account.restore_needed() || account.tabs.is_empty() {
                now
            } else {
                account.tabs.values().map(|tab| tab.until).min().unwrap_or(now)
            }
        })
        .min()
        .unwrap_or(now);
    lease.save(accounts, deadline).await
}

async fn reconcile(matrix: &Matrix, room: &str, user: &str, account: &mut Account) {
    if account.restore_needed()
        && let Some(grant) = &account.grant
    {
        match matrix.restore_power(room, user, grant).await {
            Ok(()) => account.grant = None,
            Err(error) => tracing::warn!(%room, %error, "Matrix power restoration pending"),
        }
    }
    if account.tabs.is_empty() && account.joined {
        account.joined = !matrix.finish_departure(room, user).await;
    }
}

pub(super) async fn delete(matrix: &Matrix, room: &str) -> Result<(), String> {
    let lease = Lease::acquire(matrix, room).await?;
    lease
        .run(async {
            matrix.remove_all_members(room).await?;
            lease.save(&Accounts::new(), 0).await
        })
        .await
}

pub(super) async fn enter(matrix: &Arc<Matrix>, room: &str, user: &str, session: &Session) -> Result<Visit, String> {
    let lease = Lease::acquire(matrix, room).await?;
    let id = uuid::Uuid::new_v4().to_string();
    lease
        .run(async {
            let (mut accounts, now) = lease.load().await?;
            let account = accounts.entry(user.into()).or_default();
            account.tabs.retain(|_, tab| tab.until > now);
            if account.restore_needed()
                && let Some(grant) = &account.grant
            {
                matrix.restore_power(room, user, grant).await?;
                account.grant = None;
            }
            if session.is_disconnecting() {
                return Err("Chat session closed".into());
            }
            if account.tabs.is_empty() {
                // Without a tab this record is a departure, so whoever finds it after a crash withdraws the invitation.
                let was_joined = std::mem::replace(&mut account.joined, true);
                persist(&lease, &mut accounts, now).await?;
                match matrix.invite(user, room).await {
                    Ok(()) => {}
                    Err(InviteError::Unconfirmed(error)) => return Err(error),
                    Err(InviteError::Refused(error)) => {
                        accounts.get_mut(user).expect("recorded account").joined = was_joined;
                        persist(&lease, &mut accounts, now).await?;
                        return Err(error);
                    }
                }
            }
            let account = accounts.get_mut(user).expect("recorded account");
            let moderator = session.info.tags.iter().any(|tag| tag == "admin") && !session.is_disconnecting();
            account.tabs.insert(id.clone(), Tab { moderator, until: now + LIFETIME });
            let promote = moderator && account.grant.is_none();
            persist(&lease, &mut accounts, now).await?;
            if promote {
                match matrix.prepare_promotion(room, user).await {
                    Ok(Some((grant, levels))) => {
                        accounts.get_mut(user).unwrap().grant = Some(grant);
                        persist(&lease, &mut accounts, now).await?;
                        if let Err(error) = matrix.put_promotion(room, &levels).await {
                            tracing::warn!(%error, %room, "Matrix promotion refused");
                            accounts.get_mut(user).unwrap().grant = None;
                            persist(&lease, &mut accounts, now).await?;
                        }
                    }
                    Err(error) => tracing::warn!(%error, %room, "could not prepare Matrix promotion"),
                    Ok(None) => {}
                }
            }
            Ok(())
        })
        .await?;
    Ok(heartbeat(matrix, room, user, id))
}

fn heartbeat(matrix: &Arc<Matrix>, room: &str, user: &str, id: String) -> Visit {
    let (stop, mut stopped) = tokio::sync::oneshot::channel();
    let visit = Visit { id: id.clone(), _stop: stop };
    let matrix = Arc::downgrade(matrix);
    let room = room.to_owned();
    let user = user.to_owned();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stopped => return,
                () = tokio::time::sleep(Duration::from_secs(20)) => {}
            }
            let Some(matrix) = matrix.upgrade() else { return };
            match update(&matrix, &room, &user, &id, false).await {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => tracing::warn!(%room, %error, "could not renew Matrix visit"),
            }
        }
    });
    visit
}

pub(super) async fn leave(matrix: &Matrix, room: &str, user: &str, visit: Visit) {
    let Visit { id, _stop } = visit;
    drop(_stop);
    if let Err(error) = update(matrix, room, user, &id, true).await {
        tracing::warn!(%room, %error, "deferring Matrix departure to visit expiry");
    }
}

async fn update(matrix: &Matrix, room: &str, user: &str, id: &str, leave: bool) -> Result<bool, String> {
    let lease = Lease::acquire(matrix, room).await?;
    lease
        .run(async {
            let (mut accounts, now) = lease.load().await?;
            let Some(account) = accounts.get_mut(user) else { return Ok(false) };
            let Some(tab) = account.tabs.get_mut(id) else { return Ok(false) };
            if leave {
                account.tabs.remove(id);
                account.tabs.retain(|_, tab| tab.until > now);
                persist(&lease, &mut accounts, now).await?;
                if let Some(account) = accounts.get_mut(user) {
                    reconcile(matrix, room, user, account).await;
                }
            } else if tab.until > now {
                tab.until = now + LIFETIME;
            } else {
                return Ok(false);
            }
            persist(&lease, &mut accounts, now).await?;
            Ok(true)
        })
        .await
}
