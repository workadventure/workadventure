use super::*;
use crate::config::{Config, Env};
use crate::map_storage::MapRef;

async fn test_actor(dir: &std::path::Path) -> RoomActor {
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/a.wam"),
        r#"{"version":"2.1.0","mapUrl":"./a.tmj","areas":[],"entities":{},"entityCollections":[]}"#,
    )
    .unwrap();
    let config = Config::load(Env::new(
        [
            ("SECRET_KEY".to_owned(), "test".to_owned()),
            ("STORAGE_DIRECTORY".to_owned(), dir.to_str().unwrap().to_owned()),
        ]
        .into_iter()
        .collect(),
    ))
    .unwrap();
    let app = AppState::new(config);
    let url = "http://play.test/~/maps/a.wam".to_owned();
    let room = Room::new(&url, app.room_config, Box::new(SystemClock));
    let map =
        MapFile::open(&app, MapRef { path: "maps/a.wam".into(), room_url: url.clone() }, &serde_json::Value::Null)
            .await;
    RoomActor {
        room,
        app,
        url,
        map: Some(map),
        map_epoch: MapEpoch(1),
        meeting_tags: None,
        variable_source: None,
        room_vars: RoomVariables::new(None),
        map_warning: None,
        meeting_warnings: HashSet::new(),
        vars_loaded: std::time::Instant::now(),
        map_reload: JoinSet::new(),
        redis_recovery: RedisRecovery::new(),
        retries: Vec::new(),
        api_hold: None,
        var_listeners: Listeners::default(),
        event_listeners: Listeners::default(),
        variables: AreaVariables::default(),
        admins: Vec::new(),
        version: 1,
        invitations: Invitations::default(),
        items: Default::default(),
        sessions: Sessions::default(),
        loading: Vec::new(),
        owners: HashMap::new(),
        details: serde_json::json!({}),
        player_variable_scope: PlayerVariableScope::Room,
        refresh_task: None,
        pending_refresh_load: None,
        refresh_again: false,
    }
}

#[tokio::test]
async fn dropping_a_room_aborts_its_pending_refresh() {
    let dir = std::env::temp_dir().join(format!("wa-drop-refresh-{}", std::process::id()));
    let mut actor = test_actor(&dir).await;
    let (signal, closed) = tokio::sync::oneshot::channel::<()>();
    actor.refresh_task = Some(tokio::spawn(async move {
        let _guard = signal;
        std::future::pending().await
    }));
    drop(actor);
    assert!(tokio::time::timeout(std::time::Duration::from_secs(1), closed).await.unwrap().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn deleting_a_map_drains_and_closes_only_its_room_api_subscriptions() {
    let dir = std::env::temp_dir().join(format!("wa-deleted-streams-{}", std::process::id()));
    let mut actor = test_actor(&dir).await;
    let (variables, mut scores) = tokio::sync::mpsc::channel(4);
    let (events, mut turns) = tokio::sync::mpsc::channel(4);
    actor.var_listeners.add("score".into(), variables);
    actor.event_listeners.add("turn".into(), events);
    actor.handle_map_files(MapChange::Deleted("maps/other.wam".into()));
    actor.var_listeners.send("score", "7".into());
    actor.event_listeners.send("turn", (None, Some(2)));
    actor.handle_map_files(MapChange::DeletedFiles(Arc::new(["maps/a.wam".to_owned()].into())));
    assert!(matches!(scores.try_recv(), Ok(ListenerItem::Update(value)) if value == "7"));
    assert!(matches!(turns.try_recv(), Ok(ListenerItem::Update((None, Some(2))))));
    assert!(scores.is_closed() && turns.is_closed());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn deleting_a_map_during_refresh_releases_waiting_variable_requests() {
    let dir = std::env::temp_dir().join(format!("wa-deleted-refresh-{}", std::process::id()));
    let mut actor = test_actor(&dir).await;
    actor.pending_refresh_load = Some((MapEpoch(1), serde_json::json!({})));
    let (reply, mut answer) = tokio::sync::oneshot::channel();
    actor.retries.push(variables::PendingVariable::Read("score".into(), reply));
    actor.handle_map_files(MapChange::Deleted("maps/a.wam".into()));
    assert_eq!(answer.try_recv(), Ok(Ok(None)));
    assert!(actor.retries.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn map_file_join_error_on_refresh_load_clears_pending_and_triggers_refresh_again() {
    let dir = std::env::temp_dir().join(format!("wa-rust-join-err-refresh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut actor = test_actor(&dir).await;
    actor.pending_refresh_load = Some((MapEpoch(1), serde_json::json!({})));
    actor.refresh_again = true;
    {
        let map = actor.map.as_mut().unwrap();
        map.in_flight_refresh = Some(MapEpoch(1));
        map.io.spawn(async { panic!("simulated map load panic") });
    }

    let result = tokio::time::timeout(std::time::Duration::from_secs(1), MapFile::next_done(&mut actor.map))
        .await
        .expect("next_done must surface JoinError instead of hanging");
    assert!(result.is_err());
    actor.handle_map_done(result);

    assert!(actor.pending_refresh_load.is_none(), "failed refresh load must clear pending_refresh_load");
    assert!(!actor.refresh_again, "refresh_again must be consumed");
    assert!(actor.refresh_task.is_some(), "refresh_again must schedule a new refresh");

    if let Some(task) = actor.refresh_task.take() {
        task.abort();
        let _ = task.await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn map_file_join_error_before_queued_refresh_load_preserves_pending_and_pumps_queue() {
    let dir = std::env::temp_dir().join(format!("wa-rust-join-err-queued-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut actor = test_actor(&dir).await;
    actor.pending_refresh_load = Some((MapEpoch(1), serde_json::json!({})));
    {
        let map = actor.map.as_mut().unwrap();
        map.queue.push_back(Pending::Load { refresh: Some(MapEpoch(1)) });
        map.io.spawn(async { panic!("simulated earlier task panic") });
    }

    let result = MapFile::next_done(&mut actor.map).await;
    assert!(result.is_err());
    actor.handle_map_done(result);

    assert!(
        actor.pending_refresh_load.is_some(),
        "pending_refresh_load must stay active when its Load was still queued"
    );
    assert!(actor.map.as_ref().unwrap().has_refresh_load(MapEpoch(1)));

    let loaded = MapFile::next_done(&mut actor.map).await;
    assert!(matches!(loaded, Ok(map_file::Done::Loaded { refresh: Some(MapEpoch(1)), .. })));
    actor.handle_map_done(loaded);
    assert!(actor.pending_refresh_load.is_none());
    if let Some(task) = actor.refresh_task.take() {
        task.abort();
        let _ = task.await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}
