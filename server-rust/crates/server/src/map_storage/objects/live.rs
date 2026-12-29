//! Run only against the disposable loopback bucket from tools/check-services.sh.
use super::super::Storage;
use crate::config::{Config, Env};
use crate::custom_entities;
use serde_json::Value;
use std::sync::Arc;
use wa_proto::messages::UploadEntityMessage;

#[tokio::test]
#[ignore = "requires a disposable S3 server on WA_TEST_S3_PORT"]
async fn shared_bucket_rejects_stale_maps_and_preserves_concurrent_entity_uploads() {
    let port: u16 = std::env::var("WA_TEST_S3_PORT").unwrap().parse().unwrap();
    let endpoint = format!("http://127.0.0.1:{port}");
    let bucket = format!("maps-{}", uuid::Uuid::new_v4());
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY", "fixture"),
            ("SERVER_MODERATION_TOKEN", "reader"),
            ("SERVER_MAP_CHANGE_TOKEN", "maps"),
            ("AWS_BUCKET", &bucket),
            ("AWS_ACCESS_KEY_ID", "storage-fixture"),
            ("AWS_SECRET_ACCESS_KEY", "storage-test-only"),
            ("AWS_URL", &endpoint),
            ("S3_MAX_PARALLEL_REQUESTS", "1"),
            ("S3_REQUEST_TIMEOUT", "5000"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect(),
    ))
    .unwrap();
    let a = Arc::new(Storage::from_config(&config));
    let b = Arc::new(Storage::from_config(&config));
    let objects = a.objects.as_ref().unwrap();
    objects.client.create_bucket().bucket(&bucket).send().await.unwrap();

    let key = "maps/Hall + café.wam";
    objects.put(key, "initial").await.unwrap();
    let (generation, base, bytes) = a.read_versioned(key).await;
    assert_eq!(bytes.unwrap(), "initial");
    let losing = a.claim(key, generation, base).unwrap().publish(b"stale".to_vec(), 0, Default::default()).unwrap();
    let (other, mut revision, _) = b.read_versioned(key).await;
    for value in ["first", "winner"] {
        let edit =
            b.claim(key, other, revision).unwrap().publish(value.as_bytes().to_vec(), 0, Default::default()).unwrap();
        revision = edit.revision;
        b.save(key, other, revision, edit.bytes).await;
        assert_eq!(objects.get(key).await.unwrap(), value.as_bytes());
    }
    a.save(key, generation, losing.revision, losing.bytes).await;
    assert_ne!(a.generation(key), generation);
    assert_eq!(a.read_versioned(key).await.2.unwrap(), "winner");

    let peer = b.objects.as_ref().unwrap();
    super::publish::check_shared_rollback(objects, peer).await;
    let existing = objects.list_versions("maps/").await.unwrap().into_iter().collect();
    peer.put("maps/other.bin", "peer").await.unwrap();
    let paths = [(key.to_owned(), "maps/other.bin".into())];
    let conflict = std::io::ErrorKind::ResourceBusy;
    assert_eq!(objects.relocate_keys(&paths, false, &existing).await.unwrap_err().kind(), conflict);
    let mut changed = Default::default();
    let writes = vec![("Hall + café.wam".into(), b"zip".to_vec()), ("other.bin".into(), b"overwrite".to_vec())];
    let result = objects.publish("maps/", existing, writes, vec![], &mut changed).await;
    assert_eq!(result.unwrap_err().kind(), conflict);
    assert!(changed.is_empty());
    assert_eq!(objects.get(key).await.unwrap(), b"winner");
    assert_eq!(objects.get("maps/other.bin").await.unwrap(), b"peer");

    let versions = objects.list_versions("maps/").await.unwrap().into_iter().collect();
    let paths = [(key.to_owned(), "maps/moved.wam".into())];
    peer.put(key, "updated").await.unwrap();
    assert_eq!(objects.relocate_keys(&paths, false, &versions).await.unwrap_err().kind(), conflict);
    assert_eq!(objects.get(key).await.unwrap(), b"updated");
    assert!(!objects.exists("maps/moved.wam").await);
    let versions = objects.list_versions("maps/").await.unwrap().into_iter().collect();
    objects.relocate_keys(&paths, false, &versions).await.unwrap();
    assert!(!objects.exists(key).await);
    assert_eq!(objects.get("maps/moved.wam").await.unwrap(), b"updated");
    check_delayed_prefix_deletion(config, key, "maps/moved.wam").await;

    let attachment = "private/files/report-p.pdf";
    a.create_attachment(attachment, "initial").await.unwrap();
    let observed = objects.head(attachment).await.unwrap().e_tag.unwrap();
    b.put_asset(attachment.into(), b"replacement".to_vec()).await.unwrap();
    assert!(objects.delete_matching(attachment, observed).await.is_err());
    assert_eq!(a.create_attachment(attachment, "undo").await.unwrap_err().kind(), std::io::ErrorKind::ResourceBusy);
    assert_eq!(objects.get(attachment).await.unwrap(), b"replacement");
    let current = objects.head(attachment).await.unwrap().e_tag.unwrap();
    objects.delete_matching(attachment, current).await.unwrap();
    assert!(!objects.exists(attachment).await);

    let entity = |id: &str| UploadEntityMessage {
        id: id.into(),
        name: id.into(),
        owner_id: Some(id.into()),
        image_path: format!("{id}.png"),
        file: id.as_bytes().to_vec().into(),
        ..Default::default()
    };
    let (one, two) = (entity("lamp"), entity("desk"));
    let (left, right) = tokio::join!(custom_entities::upload(&a, "", &one), custom_entities::upload(&b, "", &two));
    left.unwrap();
    right.unwrap();
    custom_entities::upload(&b, "", &one).await.unwrap();
    let items: Value = serde_json::from_slice(&objects.get("assets/entities/entities.json").await.unwrap()).unwrap();
    let entries = items["collection"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    for id in ["lamp", "desk"] {
        assert!(entries.iter().any(|e| e["id"] == id && e["ownerId"] == id));
        let image = format!("assets/entities/{id}.png");
        assert_eq!(objects.create(&image, "other".into()).await.unwrap_err().kind(), std::io::ErrorKind::ResourceBusy);
        assert_eq!(objects.get(&image).await.unwrap(), id.as_bytes());
    }
    for path in objects.list("").await.unwrap() {
        objects.delete(&path).await.unwrap();
    }
    objects.client.delete_bucket().bucket(bucket).send().await.unwrap();
}

async fn check_delayed_prefix_deletion(config: Config, missing: &str, present: &str) {
    use crate::map_storage::{MapChange, MapRef, receive_map_change};
    use crate::room_actor::RoomCmd;

    let app = crate::AppState::new(config);
    let slots = [missing, present].map(|path| {
        app.storage.map_slot(&MapRef { path: path.into(), room_url: format!("http://play.test/~/{path}") })
    });
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let _room = app.rooms.get_or_spawn("listener", || tx);
    receive_map_change(&app, MapChange::Deleted("maps/".into())).await;
    let RoomCmd::MapFiles(MapChange::DeletedFiles(deleted)) = rx.try_recv().unwrap() else {
        panic!("expected a deletion for the missing key");
    };
    let RoomCmd::MapFiles(MapChange::PublishedFiles(reloaded)) = rx.try_recv().unwrap() else {
        panic!("expected a refresh for the replacement");
    };
    assert_eq!(deleted.as_ref(), &[missing.to_owned()].into_iter().collect());
    assert_eq!(reloaded.as_ref(), &[present.to_owned()].into_iter().collect());
    drop(slots);
}
