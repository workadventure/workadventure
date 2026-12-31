//! Concurrent registries of actors (rooms, spaces). Sharded maps: no global lock, and a shard lock is never
//! held across an `.await`.
//!
//! The registry only keeps a weak handle: an actor lives as long as somebody (a session in the room or in
//! the space) holds a strong one, and stops on its own when the last one is dropped, after it has processed
//! every message already in its mailbox. A dead entry is replaced on the next lookup, so a message can never
//! be sent to an actor that is going away.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dashmap::DashMap;
use dashmap::mapref::entry::Entry;
use tokio::sync::mpsc;

pub struct ActorRegistry<C> {
    map: DashMap<String, Actor<C>>,
}

struct Actor<C> {
    sender: mpsc::WeakSender<C>,
    ready: Readiness,
}

/// Tied to one mailbox, so late initialization cannot mark its replacement ready.
#[derive(Clone, Default)]
pub(crate) struct Readiness(Arc<AtomicBool>);

/// The task owns this registration even before its first poll. It must never
/// hold a strong mailbox sender, which would keep the actor alive forever.
struct Registration<C> {
    registry: Arc<ActorRegistry<C>>,
    key: String,
    ready: Readiness,
}

impl<C> Drop for Registration<C> {
    fn drop(&mut self) {
        self.registry.map.remove_if(&self.key, |_, current| Arc::ptr_eq(&current.ready.0, &self.ready.0));
    }
}

impl Readiness {
    pub(crate) fn mark_ready(self) {
        self.0.store(true, Ordering::Release);
    }
}

impl<C> ActorRegistry<C> {
    pub fn new() -> Self {
        Self { map: DashMap::new() }
    }

    // A session can still hold a sender after the actor has dropped its receiver.
    fn live_sender(handle: &Actor<C>) -> Option<mpsc::Sender<C>> {
        handle.sender.upgrade().filter(|tx| !tx.is_closed())
    }

    /// The actor for `key`, spawned by `spawn` if there is none alive. `spawn` runs under the shard lock: it
    /// must only create the channel and spawn the task.
    pub fn get_or_spawn(&self, key: &str, spawn: impl FnOnce() -> mpsc::Sender<C>) -> mpsc::Sender<C> {
        self.get_or_spawn_loading(key, |ready| {
            ready.mark_ready();
            spawn()
        })
    }

    /// Construct the channel and claim any provider lease under the shard lock.
    /// Spawn only after unlocking: even an unpolled task dropped by Tokio must
    /// be able to unregister synchronously.
    pub(crate) fn get_or_spawn_task<F>(
        self: &Arc<Self>,
        key: &str,
        create: impl FnOnce(Readiness) -> (mpsc::Sender<C>, F),
    ) -> mpsc::Sender<C>
    where
        C: Send + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        self.spawn_if_missing(key, create).0
    }

    fn spawn_if_missing<F>(
        self: &Arc<Self>,
        key: &str,
        create: impl FnOnce(Readiness) -> (mpsc::Sender<C>, F),
    ) -> (mpsc::Sender<C>, Option<tokio::task::JoinHandle<()>>)
    where
        C: Send + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        let mut task = None;
        let sender = self.get_or_spawn_loading(key, |ready| {
            let (sender, future) = create(ready.clone());
            task = Some((ready, future));
            sender
        });
        let handle = task.map(|(ready, future)| {
            let registration = Registration { registry: self.clone(), key: key.to_owned(), ready };
            tokio::spawn(async move {
                let _registration = registration;
                future.await;
            })
        });
        (sender, handle)
    }

    pub(crate) fn get_or_spawn_loading(
        &self,
        key: &str,
        spawn: impl FnOnce(Readiness) -> mpsc::Sender<C>,
    ) -> mpsc::Sender<C> {
        if let Some(tx) = self.get(key) {
            return tx;
        }
        let entry = self.map.entry(key.to_owned());
        if let Entry::Occupied(e) = &entry
            && let Some(tx) = Self::live_sender(e.get())
        {
            return tx;
        }
        let ready = Readiness::default();
        let tx = spawn(ready.clone());
        entry.insert(Actor { sender: tx.downgrade(), ready });
        tx
    }

    pub fn get(&self, key: &str) -> Option<mpsc::Sender<C>> {
        self.map.get(key).and_then(|w| Self::live_sender(&w))
    }

    /// Every actor alive now. The handles are collected first: no shard lock outlives this call.
    pub fn live(&self) -> Vec<mpsc::Sender<C>> {
        self.live_with_prefix("")
    }

    pub fn live_with_prefix(&self, prefix: &str) -> Vec<mpsc::Sender<C>> {
        self.matching(|key, _| key.starts_with(prefix))
    }

    pub(crate) fn ready_matching(&self, matches: impl Fn(&str) -> bool) -> Vec<mpsc::Sender<C>> {
        self.matching(|key, actor| matches(key) && actor.ready.0.load(Ordering::Acquire))
    }

    fn matching(&self, matches: impl Fn(&str, &Actor<C>) -> bool) -> Vec<mpsc::Sender<C>> {
        self.map
            .iter()
            .filter(|entry| matches(entry.key(), entry.value()))
            .filter_map(|e| Self::live_sender(e.value()))
            .collect()
    }

    pub(crate) fn ready_keys(&self) -> Vec<String> {
        self.map
            .iter()
            .filter(|entry| entry.value().ready.0.load(Ordering::Acquire) && Self::live_sender(entry.value()).is_some())
            .map(|entry| entry.key().clone())
            .collect()
    }

    pub fn count(&self) -> usize {
        self.map.len()
    }
}

impl<C> Default for ActorRegistry<C> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_lookups_share_one_actor() {
        let reg = Arc::new(ActorRegistry::<u32>::new());
        let spawned = Arc::new(AtomicU32::new(0));
        let mut handles = Vec::new();
        for _ in 0..32 {
            let reg = reg.clone();
            let spawned = spawned.clone();
            handles.push(tokio::spawn(async move {
                reg.get_or_spawn("room", || {
                    spawned.fetch_add(1, Ordering::SeqCst);
                    let (tx, mut rx) = mpsc::channel(8);
                    tokio::spawn(async move { while rx.recv().await.is_some() {} });
                    tx
                })
            }));
        }
        let senders: Vec<_> = futures_util::future::join_all(handles).await.into_iter().map(Result::unwrap).collect();
        assert_eq!(spawned.load(Ordering::SeqCst), 1);
        drop(senders);
    }

    #[tokio::test]
    async fn normal_exit_unregisters_only_the_finished_mailbox() {
        let registry = Arc::new(ActorRegistry::<u32>::new());
        let (other, _rx) = mpsc::channel(1);
        let sibling = registry.get_or_spawn("other", || other);
        let (sender, actor) = registry.spawn_if_missing("room", |ready| {
            let (tx, mut rx) = mpsc::channel(1);
            (tx, async move {
                ready.mark_ready();
                assert_eq!(rx.recv().await, Some(42));
            })
        });
        sender.send(42).await.unwrap();
        actor.unwrap().await.unwrap();
        assert!(sender.is_closed());
        assert_eq!(registry.count(), 1);
        assert!(registry.get("other").unwrap().same_channel(&sibling));
    }

    #[tokio::test]
    async fn a_panicking_actor_unregisters_even_with_a_retained_sender() {
        let registry = Arc::new(ActorRegistry::<u32>::new());
        let (stale, actor) = registry.spawn_if_missing("room", |ready| {
            let (tx, mut rx) = mpsc::channel(1);
            (tx, async move {
                ready.mark_ready();
                rx.recv().await.unwrap();
                panic!("actor failed");
            })
        });
        stale.send(1).await.unwrap();
        assert!(actor.unwrap().await.unwrap_err().is_panic());
        assert!(stale.is_closed());
        assert_eq!(registry.count(), 0);
    }

    #[tokio::test]
    async fn cancelling_before_the_first_poll_unregisters_the_actor() {
        let registry = Arc::new(ActorRegistry::<u32>::new());
        let (stale, actor) = registry.spawn_if_missing("room", |_| {
            let (tx, mut rx) = mpsc::channel(1);
            (tx, async move {
                let _ = rx.recv().await;
            })
        });
        // The single-threaded runtime cannot poll the actor before we yield.
        let actor = actor.unwrap();
        actor.abort();
        assert!(actor.await.unwrap_err().is_cancelled());
        assert!(stale.is_closed());
        assert_eq!(registry.count(), 0);
    }

    #[tokio::test]
    async fn a_draining_task_does_not_unregister_its_replacement() {
        let registry = Arc::new(ActorRegistry::<u32>::new());
        let (finish, draining) = tokio::sync::oneshot::channel();
        let (old, actor) = registry.spawn_if_missing("room", |ready| {
            let (tx, mut rx) = mpsc::channel(1);
            (tx, async move {
                ready.mark_ready();
                rx.close();
                draining.await.unwrap();
            })
        });
        old.closed().await;
        let (tx, mut rx) = mpsc::channel(1);
        let next = registry.get_or_spawn("room", || tx);
        finish.send(()).unwrap();
        actor.unwrap().await.unwrap();
        assert!(registry.ready_matching(|_| true)[0].same_channel(&next));
        next.try_send(42).unwrap();
        assert_eq!(rx.try_recv(), Ok(42));
    }

    #[test]
    fn readiness_belongs_to_the_current_mailbox_only() {
        let reg = ActorRegistry::<u32>::new();
        let (tx, rx) = mpsc::channel(1);
        let mut old = None;
        let _stale = reg.get_or_spawn_loading("room", |ready| {
            old = Some(ready);
            tx
        });
        drop(rx);
        let (tx, _rx) = mpsc::channel(1);
        let mut next = None;
        let current = reg.get_or_spawn_loading("room", |ready| {
            next = Some(ready);
            tx
        });
        old.unwrap().mark_ready();
        assert!(reg.get("room").unwrap().same_channel(&current));
        assert!(reg.ready_matching(|_| true).is_empty());
        assert!(reg.ready_keys().is_empty());
        next.unwrap().mark_ready();
        assert_eq!(reg.ready_keys(), ["room"]);
        assert!(reg.ready_matching(|_| true)[0].same_channel(&current));
    }

    #[test]
    fn a_closed_mailbox_is_replaced_even_while_a_session_holds_the_sender() {
        let reg = ActorRegistry::<u32>::new();
        let (tx, rx) = mpsc::channel(1);
        let stale = reg.get_or_spawn("room", || tx);
        drop(rx);
        assert!(stale.is_closed());
        assert!(reg.get("room").is_none());
        assert!(reg.live().is_empty());
        assert!(reg.ready_keys().is_empty());

        let (tx, mut rx) = mpsc::channel(1);
        let next = reg.get_or_spawn("room", || tx);
        assert!(reg.get("room").unwrap().same_channel(&next));
        next.try_send(42).unwrap();
        assert_eq!(rx.try_recv(), Ok(42));
    }

    #[test]
    fn a_dead_actor_is_replaced() {
        let reg = ActorRegistry::<u32>::new();
        let (tx, rx) = mpsc::channel(1);
        reg.get_or_spawn("room", || tx);
        // Every strong handle is gone (the one returned was dropped): the next lookup spawns again.
        drop(rx);
        let mut spawned = false;
        let (tx2, _rx2) = mpsc::channel::<u32>(1);
        let _live = reg.get_or_spawn("room", || {
            spawned = true;
            tx2
        });
        assert!(spawned);
        assert_eq!(reg.count(), 1, "a live successor is kept");
    }
}
