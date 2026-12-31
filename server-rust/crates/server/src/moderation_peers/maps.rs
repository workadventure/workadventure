//! The writer and all recipients share storage. Only the writer mutates files and runs hooks.
use super::*;
use crate::map_storage::{self, MapChange};
use tokio::sync::{mpsc, oneshot};
use wa_proto::replica::map_invalidation::Change;
use wa_proto::replica::map_replica_client::MapReplicaClient;
use wa_proto::replica::map_replica_server::{MapReplica, MapReplicaServer};
use wa_proto::replica::{FileKeys, MapInvalidation};

pub(super) struct Receiver {
    app: AppState,
    token: MetadataValue<Ascii>,
    updates: mpsc::Sender<Update>,
}

struct Update {
    change: MapChange,
    applied: oneshot::Sender<()>,
    _write: map_storage::WriteGuard,
}

impl Receiver {
    fn new(app: AppState, token: MetadataValue<Ascii>) -> Self {
        // Once admitted, apply notices in order even if the peer stops waiting.
        let (updates, mut queue) = mpsc::channel::<Update>(16);
        let state = app.clone();
        tokio::spawn(async move {
            while let Some(update) = queue.recv().await {
                map_storage::receive_map_change(&state, update.change).await;
                let _ = update.applied.send(());
            }
        });
        Self { app, token, updates }
    }
}

pub(super) fn service(app: AppState, token: MetadataValue<Ascii>) -> MapReplicaServer<Receiver> {
    let limit = app.config.grpc_max_message_size;
    MapReplicaServer::new(Receiver::new(app, token)).max_decoding_message_size(limit)
}

fn valid(key: &str, domains: bool) -> bool {
    !key.is_empty()
        && !key.contains(['\0', '\\'])
        && (!domains || key.contains('/'))
        && key.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn decode(change: Change, domains: bool) -> Result<MapChange, Status> {
    let prefix = |path: &str| valid(path.trim_end_matches('/'), domains);
    let files = |batch: &FileKeys| !batch.keys.is_empty() && batch.keys.iter().all(|key| valid(key, domains));
    match change {
        Change::ReplacedPrefix(path) if prefix(&path) => Ok(MapChange::Replaced(path)),
        Change::DeletedPrefix(path) if prefix(&path) => Ok(MapChange::Deleted(path)),
        Change::PublishedFiles(batch) if files(&batch) => {
            Ok(MapChange::PublishedFiles(std::sync::Arc::new(batch.keys.into_iter().collect())))
        }
        Change::DeletedFiles(batch) if files(&batch) => {
            Ok(MapChange::DeletedFiles(std::sync::Arc::new(batch.keys.into_iter().collect())))
        }
        _ => Err(Status::invalid_argument("Invalid storage keys")),
    }
}

#[tonic::async_trait]
impl MapReplica for Receiver {
    async fn invalidate(&self, request: Request<MapInvalidation>) -> Result<Response<()>, Status> {
        authorized(&request, &self.token)?;
        let message = request.into_inner();
        if message.domain_paths != self.app.config.use_domain_name_in_path {
            return Err(Status::failed_precondition("Storage layouts differ"));
        }
        let change = decode(
            message.change.ok_or_else(|| Status::invalid_argument("Missing map change"))?,
            message.domain_paths,
        )?;
        let (applied, reply) = oneshot::channel();
        self.updates
            .try_send(Update { change, applied, _write: self.app.storage.track_write() })
            .map_err(|_| Status::unavailable("Map invalidation queue unavailable"))?;
        tokio::time::timeout(DEADLINE, reply)
            .await
            .map_err(|_| Status::deadline_exceeded("Map invalidation timed out"))?
            .map_err(|_| Status::unavailable("Map invalidation worker stopped"))?;
        Ok(Response::new(()))
    }
}

// Reserve the outer fields and both length delimiters. A ZIP may exceed one RPC.
fn batches(change: &MapChange, limit: usize, domains: bool) -> Vec<Change> {
    let (paths, wrap): (_, fn(FileKeys) -> Change) = match change {
        MapChange::Replaced(path) => return vec![Change::ReplacedPrefix(path.clone())],
        MapChange::Deleted(path) => return vec![Change::DeletedPrefix(path.clone())],
        MapChange::PublishedFiles(paths) => (paths, Change::PublishedFiles),
        MapChange::DeletedFiles(paths) => (paths, Change::DeletedFiles),
    };
    let mut batches = Vec::new();
    let mut keys = Vec::new();
    let mut bytes = 16;
    // POSIX directories can contain legacy assets that have no addressable storage key.
    // Keep those names out of the RPC so they cannot suppress unrelated invalidations.
    for key in paths.iter().filter(|key| valid(key, domains)) {
        let size = key.len() + 6;
        if !keys.is_empty() && bytes + size > limit {
            batches.push(wrap(FileKeys { keys: std::mem::take(&mut keys) }));
            bytes = 16;
        }
        keys.push(key.clone());
        bytes += size;
    }
    if !keys.is_empty() {
        batches.push(wrap(FileKeys { keys }));
    }
    batches
}

/// Keep one notification in flight and one queued per editor. A queued notice
/// covers all subsequent saves because readers reload the latest file.
pub(crate) fn editor_notifications(
    app: &AppState,
    path: &str,
) -> Option<tokio::sync::mpsc::Sender<map_storage::WriteGuard>> {
    let settings = app.config.moderation.as_ref()?;
    if !settings.coordinates_maps() || (settings.peers.is_empty() && settings.discovery.is_none()) {
        return None;
    }
    let app = app.clone();
    let key = path.trim_start_matches('/').to_owned();
    let change = MapChange::PublishedFiles(std::sync::Arc::new([key].into()));
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    tokio::spawn(async move {
        while let Some(_write) = rx.recv().await {
            relay_map_change(&app, &change).await;
        }
    });
    Some(tx)
}

pub(crate) async fn relay_map_change(app: &AppState, change: &MapChange) {
    let Some(settings) = &app.config.moderation else { return };
    let Some(token) = &settings.map_token else { return };
    let limit = app.config.grpc_max_message_size;
    let updates = batches(change, limit, app.config.use_domain_name_in_path);
    if updates.is_empty() {
        return;
    }
    let updates = &updates;
    let results = delivery::visit_channels(settings, Coverage::BestEffort, |channel| async move {
        let mut client = MapReplicaClient::new(channel).max_encoding_message_size(limit);
        let mut complete = true;
        for change in updates {
            let message =
                MapInvalidation { domain_paths: app.config.use_domain_name_in_path, change: Some(change.clone()) };
            complete &= client.invalidate(authenticated(message, token)).await.is_ok();
        }
        complete.then_some(())
    })
    .await;
    if results.iter().any(Option::is_none) {
        tracing::warn!("Map storage changed but some replicas could not be notified");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use wa_proto::Message;

    #[test]
    fn map_write_credential_cannot_reuse_other_permissions() {
        let mut vars = HashMap::from([
            ("SERVER_MODERATION_TOKEN".to_owned(), "reader".to_owned()),
            ("SERVER_MODERATION_BAN_TOKEN".into(), "ban".into()),
            ("SERVER_ANNOUNCEMENT_TOKEN".into(), "announce".into()),
            ("SERVER_ADMIN_EVENT_TOKEN".into(), "event".into()),
        ]);
        for token in ["reader", "ban", "announce", "event", "invalid key"] {
            vars.insert("SERVER_MAP_CHANGE_TOKEN".into(), token.into());
            assert!(Settings::load(&Env::new(vars.clone())).is_err());
        }
        vars.remove("SERVER_MODERATION_TOKEN");
        assert!(Settings::load(&Env::new(vars)).is_err());
    }

    #[test]
    fn batches_preserve_exact_tenant_keys_and_directory_boundaries() {
        let files: std::collections::HashSet<_> = (0..40).map(|n| format!("a.test/world/{n}%20.wam")).collect();
        let chunks = batches(&MapChange::PublishedFiles(std::sync::Arc::new(files.clone())), 128, true);
        assert!(chunks.len() > 1);
        let mut remaining = files;
        for change in chunks {
            assert!(MapInvalidation { domain_paths: true, change: Some(change.clone()) }.encoded_len() <= 128);
            let MapChange::PublishedFiles(keys) = decode(change, true).unwrap() else { panic!("wrong type") };
            for key in keys.iter() {
                assert!(remaining.remove(key));
            }
        }
        assert!(remaining.is_empty());
        let deleted = decode(Change::DeletedPrefix("a.test/world/".into()), true).unwrap();
        assert!(deleted.concerns("a.test/world/a.wam"));
        assert!(!deleted.concerns("a.test/world2/a.wam"));
        assert!(!deleted.concerns("b.test/world/a.wam"));
        for path in ["", "/", "a.test/", "a.test/../b.test", "/other/test", "a.test//map"] {
            assert!(decode(Change::DeletedPrefix(path.into()), true).is_err());
        }
    }

    #[tokio::test]
    async fn only_authenticated_matching_layouts_can_retire_pending_saves() {
        let root = tempfile::tempdir().unwrap();
        let env = Env::new(HashMap::from([
            ("SECRET_KEY".into(), "fixture".into()),
            ("STORAGE_DIRECTORY".into(), root.path().to_string_lossy().into_owned()),
        ]));
        let app = AppState::new(crate::config::Config::load(env).unwrap());
        let key = "scene.wam";
        let generation = app.storage.generation(key);
        let claim = app.storage.claim(key, generation, 0).unwrap();
        let revision = claim.revision();
        claim.commit();
        std::fs::write(root.path().join(key), b"replacement").unwrap();
        let receiver = Receiver::new(app.clone(), credential("maps".into()).unwrap());
        let request = |token: &str, domain_paths| {
            authenticated(
                MapInvalidation { domain_paths, change: Some(Change::ReplacedPrefix(key.into())) },
                &credential(token.into()).unwrap(),
            )
        };
        assert_eq!(receiver.invalidate(request("read", false)).await.unwrap_err().code(), tonic::Code::Unauthenticated);
        assert_eq!(
            receiver.invalidate(request("maps", true)).await.unwrap_err().code(),
            tonic::Code::FailedPrecondition
        );
        assert_eq!(app.storage.generation(key), generation);
        receiver.invalidate(request("maps", false)).await.unwrap();
        assert_ne!(app.storage.generation(key), generation);
        app.storage.save(key, generation, revision, b"stale".to_vec()).await;
        assert_eq!(std::fs::read(root.path().join(key)).unwrap(), b"replacement");
    }
}
