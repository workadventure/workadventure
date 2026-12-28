//! Serialize LiveKit changes across successive actors for the same space.
use crate::livekit::Livekit;
use dashmap::DashMap;
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared},
};
use std::sync::{
    Arc, Weak,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;
use tokio::sync::Mutex;

#[derive(Clone, Default)]
pub(crate) struct Rooms(Arc<DashMap<String, Weak<Room>>>);

struct Room {
    rooms: Rooms,
    name: String,
    revision: AtomicU64,
    // Revision of the most recent create request, held through the provider call.
    operation: Mutex<u64>,
}

impl Drop for Room {
    fn drop(&mut self) {
        self.rooms.0.remove_if(&self.name, |_, room| room.strong_count() == 0);
    }
}

pub(crate) type Completion = Shared<BoxFuture<'static, Result<(), String>>>;

pub(crate) struct Lease {
    room: Arc<Room>,
    revision: u64,
}

impl Rooms {
    // Claim synchronously when the space is registered, before its task can be overtaken.
    pub fn claim(&self, name: String) -> Lease {
        let mut entry = self.0.entry(name.clone()).or_default();
        let room = entry.upgrade().unwrap_or_else(|| {
            let room =
                Arc::new(Room { rooms: self.clone(), name, revision: AtomicU64::new(0), operation: Mutex::new(0) });
            *entry = Arc::downgrade(&room);
            room
        });
        let revision = room.revision.fetch_add(1, Ordering::Relaxed) + 1;
        Lease { room, revision }
    }
}

impl Lease {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn current(&self, revision: u64) -> bool {
        self.revision == revision && self.room.revision.load(Ordering::Relaxed) == revision
    }

    pub fn change(&mut self, lk: Livekit, open: bool) -> Completion {
        let room = self.room.clone();
        let revision = self.revision + 1;
        if room.revision.compare_exchange(self.revision, revision, Ordering::Relaxed, Ordering::Relaxed).is_err() {
            return futures_util::future::ready(Err("Space replaced".into())).boxed().shared();
        }
        self.revision = revision;
        async move {
            let mut last_open = room.operation.lock().await;
            // A replacement using only WebRTC still needs the old room deleted. A newer
            // LiveKit create owns the room and must never be followed by this stale delete.
            if open {
                if room.revision.load(Ordering::Relaxed) != revision {
                    return Err("Room operation superseded".into());
                }
                *last_open = revision;
            } else if *last_open > revision {
                return Err("Room operation superseded".into());
            }
            let result = tokio::time::timeout(Duration::from_secs(30), async {
                if !open {
                    return lk.delete_room(&room.name).await;
                }
                for delay in [250, 1000] {
                    if lk.create_room(&room.name).await.is_ok() {
                        return Ok(());
                    }
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    if room.revision.load(Ordering::Relaxed) != revision {
                        return Err("Room operation superseded".into());
                    }
                }
                lk.create_room(&room.name).await
            })
            .await
            .unwrap_or_else(|_| Err("LiveKit room request timed out".into()));
            if result.is_err() {
                tracing::warn!(room = %room.name, open, "LiveKit room call failed");
            }
            if room.revision.load(Ordering::Relaxed) != revision {
                return Err("Room operation superseded".into());
            }
            result
        }
        .boxed()
        .shared()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, routing::post};
    use tokio::sync::Notify;

    #[tokio::test]
    async fn queued_deletion_survives_a_webrtc_claim_but_never_deletes_a_new_livekit_room() {
        let (tx, mut deletes) = tokio::sync::mpsc::unbounded_channel();
        let api = Router::new()
            .route(
                "/twirp/livekit.RoomService/DeleteRoom",
                post(move || async move {
                    tx.send(()).unwrap();
                    Vec::<u8>::new()
                }),
            )
            .route("/twirp/livekit.RoomService/ListRooms", post(|| async { Vec::<u8>::new() }))
            .route("/twirp/livekit.RoomService/CreateRoom", post(|| async { Vec::<u8>::new() }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let lk = Livekit {
            host: format!("http://{}", listener.local_addr().unwrap()),
            key: "devkey".into(),
            secret: "secret".into(),
        };
        let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        let rooms = Rooms::default();
        let mut old = rooms.claim("hall".into());
        old.change(lk.clone(), true).await.unwrap();
        let delete = old.change(lk.clone(), false);
        let mut next = rooms.claim("hall".into());
        assert!(delete.await.is_err());
        deletes.try_recv().expect("the replacement has not requested LiveKit");

        next.change(lk.clone(), true).await.unwrap();
        let late_delete = next.change(lk.clone(), false);
        let mut replacement = rooms.claim("hall".into());
        replacement.change(lk, true).await.unwrap();
        assert!(late_delete.await.is_err());
        assert!(deletes.try_recv().is_err());
        server.abort();
    }

    #[tokio::test]
    async fn replacement_waits_for_deletion_and_ignores_stale_cleanup() {
        let deleting = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let started = deleting.clone();
        let resume = release.clone();
        let api = Router::new()
            .route(
                "/twirp/livekit.RoomService/DeleteRoom",
                post(move || {
                    let started = started.clone();
                    let resume = resume.clone();
                    async move {
                        started.notify_one();
                        resume.notified().await;
                        Vec::<u8>::new()
                    }
                }),
            )
            .route("/twirp/livekit.RoomService/ListRooms", post(|| async { Vec::<u8>::new() }))
            .route("/twirp/livekit.RoomService/CreateRoom", post(|| async { Vec::<u8>::new() }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let lk = Livekit {
            host: format!("http://{}", listener.local_addr().unwrap()),
            key: "devkey".into(),
            secret: "secret".into(),
        };
        let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        let rooms = Rooms::default();
        let mut old = rooms.claim("hall".into());
        let delete = tokio::spawn(old.change(lk.clone(), false));
        tokio::time::timeout(Duration::from_secs(3), deleting.notified()).await.unwrap();
        let mut next = rooms.claim("hall".into());
        let opening = next.change(lk.clone(), true);
        assert!(next.room.operation.try_lock().is_err());
        assert!(opening.clone().now_or_never().is_none());
        assert!(old.change(lk, false).await.is_err());
        release.notify_one();
        assert!(delete.await.unwrap().is_err());
        opening.await.unwrap();
        drop((old, next));
        assert!(rooms.0.is_empty());
        server.abort();
    }
}
