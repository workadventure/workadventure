use super::*;

#[cfg(unix)]
fn shared_disk(dir: &tempfile::TempDir) -> Arc<Storage> {
    use crate::config::{Config, Env};
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".into(), "fixture".into()),
            ("SERVER_MODERATION_TOKEN".into(), "read".into()),
            ("SERVER_MAP_CHANGE_TOKEN".into(), "maps".into()),
            ("STORAGE_DIRECTORY".into(), dir.path().to_string_lossy().into_owned()),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    Arc::new(Storage::from_config(&config))
}

#[cfg(unix)]
#[tokio::test]
async fn shared_disk_keeps_a_covering_edit_after_a_delayed_notice_and_transient_error() {
    let dir = tempfile::tempdir().unwrap();
    let editor = shared_disk(&dir);
    let key = "room.wam";
    std::fs::write(dir.path().join(key), b"replacement").unwrap();
    let (generation, base, _) = editor.read_versioned(key).await;
    let publish = |revision, bytes: &[u8]| {
        editor.claim(key, generation, revision).unwrap().publish(bytes.to_vec(), 0, Default::default()).unwrap()
    };
    let first = publish(base, b"first");
    let second = publish(first.revision, b"both");
    assert_eq!(editor.invalidate_files(|path| path == key, true), [key]);
    let blocker = dir.path().join("room.wam.tmp");
    std::fs::create_dir(&blocker).unwrap();
    editor.save(key, generation, first.revision, first.bytes).await;
    std::fs::remove_dir(blocker).unwrap();
    assert_eq!(editor.read_versioned(key).await.2.unwrap(), "both");
    editor.save(key, generation, second.revision, second.bytes).await;
    assert_eq!(std::fs::read(dir.path().join(key)).unwrap(), b"both");
}

#[cfg(unix)]
#[tokio::test]
async fn shared_disk_refuses_stale_saves_before_a_peer_notification() {
    let dir = tempfile::tempdir().unwrap();
    let editor = shared_disk(&dir);
    let key = "room.wam";
    let path = dir.path().join(key);
    for replacement in [Some(b"replaced".as_slice()), None] {
        std::fs::write(&path, b"initial").unwrap();
        let (generation, base, _) = editor.read_versioned(key).await;
        let claim = editor.claim(key, generation, base).unwrap();
        let snapshot = claim.publish(b"stale".to_vec(), 0, Default::default()).unwrap();
        match replacement {
            Some(bytes) => std::fs::write(&path, bytes).unwrap(),
            None => std::fs::remove_file(&path).unwrap(),
        }
        editor.save(key, generation, snapshot.revision, snapshot.bytes).await;
        assert_eq!(std::fs::read(&path).ok().as_deref(), replacement);
        assert_ne!(editor.generation(key), generation);
        assert_eq!(editor.read_versioned(key).await.2.as_deref(), replacement);
    }
}

#[tokio::test]
async fn concurrent_map_lists_share_the_configured_read_limit() {
    use crate::config::{Config, Env};
    let config = Config::load(Env::new(
        [("SECRET_KEY".into(), "test".into()), ("MAX_SIMULTANEOUS_FS_READS".into(), "1".into())].into(),
    ))
    .unwrap();
    let storage = Storage::from_config(&config);
    let slot = storage.listing_reads.acquire().await.unwrap();
    let list = storage.wam_list("missing");
    tokio::pin!(list);
    std::future::poll_fn(|cx| {
        assert!(list.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    assert_eq!(storage.listing_reads.available_permits(), 0);
    drop(slot);
    assert!(list.await.unwrap().is_empty());
    assert_eq!(storage.listing_reads.available_permits(), 1);
}

#[tokio::test]
async fn a_corrupt_json_file_is_never_written_over() {
    let dir = std::env::temp_dir().join(format!("wa-rust-corrupt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("c.json"), b"{not json").unwrap();
    let storage = Storage::new(dir.to_str().unwrap());
    let r = storage
        .update_json("c.json", serde_json::json!({}), |d| {
            d["x"] = 1.into();
            Ok(Some(()))
        })
        .await;
    assert!(r.is_err());
    assert_eq!(std::fs::read(dir.join("c.json")).unwrap(), b"{not json");
    // Absent: the default, then written.
    storage
        .update_json("n.json", serde_json::json!({}), |d| {
            d["x"] = 1.into();
            Ok(Some(()))
        })
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("n.json")).unwrap(), r#"{"x":1}"#);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn map_slots_evict_idle_url_caches_after_many_unique_rooms() {
    let storage = Storage::new(".");
    let active_lock = MapRef { path: "active.wam".into(), room_url: "http://play.test/~/active.wam".into() };
    let _active = storage.map_slot(&active_lock).lock_owned().await;
    for index in 0..1_025 {
        let _ = storage.map_slot(&MapRef {
            path: format!("maps/{index}.wam"),
            room_url: format!("http://play.test/~/maps/{index}.wam?x={index}"),
        });
    }
    assert!(storage.maps.contains_key(&active_lock));
    assert!(storage.maps.len() <= 1_025, "idle URL slots were not reclaimed: {}", storage.maps.len());
}

#[tokio::test]
async fn version_sweeps_keep_active_maps_and_never_revive_old_writes() {
    let dir = std::env::temp_dir().join(format!("wa-versions-{}", uuid::Uuid::new_v4()));
    let storage = Arc::new(Storage::new(&dir));
    let active = storage.map_history("open.wam");
    let pending = storage.claim("pending.wam", 0, 0).unwrap();
    let patch = storage.reserve_patch("patch.wam").unwrap();
    let key = "reopened.wam";
    storage.generation(key);
    storage.invalidate(&[key]);
    let stale = storage.generation(key);
    for i in 0..4096 {
        let path = format!("maps/{i}.wam");
        let generation = storage.generation(&path);
        drop(storage.map_history(&path));
        drop(storage.claim(&path, generation, 0).unwrap());
    }
    {
        let versions = storage.versions.lock();
        assert!(versions.generations.len() <= 1024 + 3);
        assert!(versions.revisions.len() <= 1024 + 3);
    }
    assert!(Arc::ptr_eq(&active, &storage.map_history("/open.wam")));
    assert_eq!(storage.generation("open.wam"), 0);
    assert_eq!(storage.latest_revision("pending.wam"), 1);
    assert!(storage.reserve_patch("patch.wam").is_none());
    drop(patch);
    drop(pending);
    let fresh = storage.generation(key);
    assert!(fresh > stale);
    assert!(storage.claim(key, stale, 0).is_none());
    storage.claim(key, fresh, 0).unwrap().commit();
    storage.save(key, stale, 1, b"old".to_vec()).await;
    assert!(!dir.join(key).exists());
    storage.save(key, fresh, 1, b"new".to_vec()).await;
    assert_eq!(std::fs::read(dir.join(key)).unwrap(), b"new");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn replay_is_scoped_to_the_physical_tenant_file_and_its_generation() {
    let storage = Storage::new(".");
    let key = "team.test/maps/a.wam";
    let history = storage.map_history(key);
    let alias = storage.map_history("/team.test/maps/a.wam");
    let other = storage.map_history("other.test/maps/a.wam");
    let command = |id: &str| wa_proto::messages::EditMapCommandMessage { id: id.into(), ..Default::default() };
    history.lock().record(0, 10, command("base"));
    assert_eq!(alias.lock().after(20, None), [command("base")]);
    assert!(other.lock().after(20, None).is_empty());
    other.lock().record(0, 21, command("other"));

    storage.invalidate(&[key]);
    history.lock().record(0, 30, command("stale"));
    assert!(alias.lock().after(31, None).is_empty());
    alias.lock().record(1, 40, command("replacement"));
    assert_eq!(history.lock().after(41, None), [command("replacement")]);
    assert_eq!(other.lock().after(41, None), [command("other")]);

    let weak = Arc::downgrade(&alias);
    drop(history);
    drop(alias);
    storage.versions.lock().sweep_idle(40 + wa_core::wam::HISTORY_MS - 1);
    assert!(weak.upgrade().is_some(), "the final edit is still replayable");
    storage.versions.lock().sweep_idle(40 + wa_core::wam::HISTORY_MS);
    assert!(weak.upgrade().is_none(), "expired idle history must be reclaimed");
}

#[test]
fn map_slots_follow_both_room_url_and_physical_path() {
    let storage = Storage::new(".");
    let map = MapRef { path: "maps/t.wam".into(), room_url: "https://play.test/@/world/room".into() };
    let alias = MapRef { room_url: "https://office.test/lobby".into(), ..map.clone() };
    let replacement = MapRef { path: "maps/new.wam".into(), ..map.clone() };
    let slot = storage.map_slot(&map);
    assert!(Arc::ptr_eq(&slot, &storage.map_slot(&map)));
    assert!(!Arc::ptr_eq(&slot, &storage.map_slot(&alias)));
    assert!(!Arc::ptr_eq(&slot, &storage.map_slot(&replacement)));
}

#[test]
fn stale_revision_claims_are_rejected_and_dropped_claims_are_released() {
    let storage = Arc::new(Storage::new("."));
    let rel = "maps/t.wam";
    let generation = storage.generation(rel);
    let first = storage.claim(rel, generation, 0).unwrap();
    assert!(storage.claim(rel, generation, 0).is_none());
    drop(first);
    assert_eq!(storage.latest_revision(rel), 0);
    let accepted = storage.claim(rel, generation, 0).unwrap();
    assert_eq!(accepted.revision(), 1);
    accepted.commit();
    assert_eq!(storage.latest_revision(rel), 1);
    assert_eq!(storage.revision(rel), 0);
}

#[tokio::test]
async fn a_patch_excludes_the_stale_revision_of_a_failed_save() {
    let file = std::env::current_exe().unwrap();
    let storage = Arc::new(Storage::new(file));
    let key = "office.wam";
    let generation = storage.generation(key);
    let edit = storage.claim(key, generation, 0).unwrap();
    edit.mark_listing_change();
    edit.commit();
    let history = storage.map_history(key);
    history.lock().record(generation, 1, Default::default());
    assert!(!storage.save(key, generation, 1, vec![]).await);
    assert!(history.lock().after(2, None).is_empty());
    assert_eq!(storage.latest_revision(key), 0);
    let current = storage.generation(key);
    assert_ne!(current, generation);
    let guard = storage.reserve_patch(key).unwrap();
    assert!(storage.claim(key, current, 1).is_none());
    assert!(storage.claim(key, current, 0).is_none());
    drop(guard);
    assert!(storage.claim(key, current, 0).is_some());
}

#[tokio::test]
async fn shutdown_tracks_a_claim_through_publication_without_waiting_for_idle_rooms() {
    use futures_util::FutureExt;
    let dir = std::env::temp_dir().join(format!("wa-drain-{}", uuid::Uuid::new_v4()));
    let storage = Arc::new(Storage::new(&dir));
    let key = "room.wam";
    let room = MapRef { path: key.into(), room_url: "https://play.test/~/room.wam".into() };
    let _active = storage.map_slot(&room).lock_owned().await;
    let generation = storage.generation(key);
    let claim = storage.claim(key, generation, 0).unwrap();
    let mut drain = std::pin::pin!(storage.drain());
    assert!(drain.as_mut().now_or_never().is_none());
    assert!(storage.claim("new.wam", 0, 0).is_none());
    let edit = claim.publish(b"accepted".to_vec(), 0, Default::default()).unwrap();
    assert!(drain.as_mut().now_or_never().is_none());
    storage.save(key, generation, edit.revision, edit.bytes).await;
    assert!(drain.as_mut().now_or_never().is_some());
    assert_eq!(storage.read(key).await.unwrap(), b"accepted");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn saving_an_older_revision_keeps_the_newer_accepted_map_visible_to_rooms() {
    let dir = std::env::temp_dir().join(format!("wa-pending-{}", uuid::Uuid::new_v4()));
    let storage = Arc::new(Storage::new(&dir));
    let key = "room.wam";
    let generation = storage.generation(key);
    let history = storage.map_history(key);
    let edit = |base, id: &str| {
        storage
            .claim(key, generation, base)
            .unwrap()
            .publish(
                id.as_bytes().to_vec(),
                base,
                wa_proto::messages::EditMapCommandMessage { id: id.to_owned(), ..Default::default() },
            )
            .unwrap()
    };
    let first = edit(0, "first");
    let second = edit(1, "second");
    storage.save(key, generation, first.revision, first.bytes).await;
    assert_eq!(storage.read(key).await.unwrap(), b"first");
    let (current, revision, bytes) = storage.read_versioned(key).await;
    assert_eq!((current, revision), (generation, second.revision));
    assert_eq!(bytes.unwrap(), second.bytes);
    let replay = history.lock().after(2, None);
    assert_eq!(replay.iter().map(|cmd| cmd.id.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    storage.save(key, generation, second.revision, second.bytes).await;
    assert!(storage.versions.lock().revisions[key].pending.is_none());
    assert_eq!(storage.read(key).await.unwrap(), b"second");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn failed_room_snapshot_cannot_overwrite_an_alias_reusing_the_same_revision() {
    let dir = std::env::temp_dir().join(format!("wa-rollback-{}", uuid::Uuid::new_v4()));
    let key = "office.wam";
    let blocker = dir.join("office.wam.tmp");
    std::fs::create_dir_all(&blocker).unwrap();
    std::fs::write(dir.join(key), b"base").unwrap();
    let storage = Arc::new(Storage::new(&dir));
    let stale = storage.generation(key);
    let edit = storage.claim(key, stale, 0).unwrap();
    let revision = edit.revision();
    let snapshot = edit.publish(b"failed".to_vec(), 0, Default::default()).unwrap();
    assert_eq!(storage.read_versioned(key).await.2.as_deref(), Some(b"failed".as_slice()));
    storage.save(key, stale, revision, snapshot.bytes).await;
    std::fs::remove_dir(blocker).unwrap();

    let (fresh, base, bytes) = storage.read_versioned(key).await;
    assert_eq!(bytes.as_deref(), Some(b"base".as_slice()));
    let alias = storage.claim(key, fresh, base).unwrap();
    assert_eq!(alias.revision(), revision);
    alias.commit();
    storage.save(key, stale, revision, b"late".to_vec()).await;
    storage.save(key, fresh, revision, b"alias".to_vec()).await;
    assert!(storage.claim(key, stale, revision).is_none());
    assert_eq!(std::fs::read(dir.join(key)).unwrap(), b"alias");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn rejected_queued_edit_rolls_back_a_failed_base_and_releases_patch() {
    let storage = Arc::new(Storage::new(std::env::current_exe().unwrap()));
    let key = "office.wam";
    let generation = storage.generation(key);
    let history = storage.map_history(key);
    storage.claim(key, generation, 0).unwrap().commit();
    history.lock().record(generation, 1, Default::default());
    let queued = storage.claim(key, generation, 1).unwrap();
    storage.save(key, generation, 1, vec![]).await;
    assert!(storage.reserve_patch(key).is_none());
    drop(queued);
    assert_eq!(storage.latest_revision(key), storage.revision(key));
    assert_ne!(storage.generation(key), generation);
    assert!(history.lock().after(2, None).is_empty());
    assert!(storage.reserve_patch(key).is_some());
}

#[tokio::test]
async fn committed_queued_edit_can_still_persist_a_failed_base_and_its_listing_change() {
    let dir = std::env::temp_dir().join(format!("wa-queued-save-{}", uuid::Uuid::new_v4()));
    let blocker = dir.join("office.wam.tmp");
    std::fs::create_dir_all(&blocker).unwrap();
    let storage = Arc::new(Storage::new(&dir));
    let key = "office.wam";
    let generation = storage.generation(key);
    let edit = storage.claim(key, generation, 0).unwrap();
    edit.mark_listing_change();
    edit.commit();
    let queued = storage.claim(key, generation, 1).unwrap();
    storage.save(key, generation, 1, vec![]).await;
    std::fs::remove_dir(blocker).unwrap();
    queued.commit();
    assert!(storage.save(key, generation, 2, b"both".to_vec()).await);
    assert_eq!(std::fs::read(dir.join(key)).unwrap(), b"both");
    assert_eq!(storage.generation(key), generation);
    assert_eq!(storage.revision(key), 2);
    assert!(storage.reserve_patch(key).is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_save_that_finishes_late_never_overwrites_a_newer_one_or_an_http_change() {
    let dir = std::env::temp_dir().join(format!("wa-rust-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let storage = Arc::new(Storage::new(&dir));
    let (rel, read) = ("maps/t.wam", || std::fs::read_to_string(dir.join("maps/t.wam")).unwrap());
    let generation = storage.generation(rel);
    let first = storage.claim(rel, generation, 0).unwrap();
    let revision_1 = first.revision();
    first.mark_listing_change();
    first.commit();
    let second = storage.claim(rel, generation, revision_1).unwrap();
    let revision_2 = second.revision();
    second.commit();
    // The later edit includes the rename. Its save emits one listing notification.
    assert!(storage.save(rel, generation, revision_2, b"v12".to_vec()).await);
    assert!(!storage.save(rel, generation, revision_1, b"v11".to_vec()).await);
    assert_eq!(read(), "v12");
    assert_eq!(storage.revision(rel), revision_2);
    // Files replaced over HTTP: a save from before is dropped, whatever its revision.
    let pending = storage.claim(rel, generation, revision_2).unwrap();
    pending.mark_listing_change();
    pending.publish(b"stale".to_vec(), 0, Default::default()).unwrap();
    storage.change_disk(&["maps"], |_| Ok(())).await.unwrap();
    assert_eq!(storage.read_versioned(rel).await.2.as_deref(), Some(b"v12".as_slice()));
    assert!(!storage.save(rel, generation, revision_2 + 1, b"stale".to_vec()).await);
    assert_eq!(read(), "v12");
    let new_generation = storage.generation(rel);
    let third = storage.claim(rel, new_generation, revision_2).unwrap();
    let revision_3 = third.revision();
    third.commit();
    assert!(!storage.save(rel, new_generation, revision_3, b"v13".to_vec()).await);
    assert_eq!(read(), "v13");
    let _ = std::fs::remove_dir_all(&dir);
}
