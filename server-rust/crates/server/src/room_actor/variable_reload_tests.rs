use super::*;

fn variable(name: &str) -> wa_core::variables::VariableDef {
    wa_core::variables::VariableDef {
        name: name.into(),
        default: None,
        persist: false,
        readable_by: None,
        writable_by: None,
    }
}

#[tokio::test]
async fn same_map_refresh_keeps_restored_values_until_redis_recovers() {
    let mut defs: Vec<_> = ["door", "cleared", "secret", "pending", "local"].into_iter().map(variable).collect();
    for def in &mut defs {
        def.persist = true;
    }
    defs[0].default = Some("false".into());
    defs[2].readable_by = Some("vip".into());
    let mut vars = RoomVariables::new(Some(defs.clone()));
    vars.restore(defs.iter().map(|def| (def.name.clone(), "true".into())));
    defs[2].readable_by = None;
    let mut recovery = RedisRecovery::new();
    recovery.spawn(async { HashMap::from([("pending".into(), "2".into()), ("local".into(), "1".into())]) });
    let mut active = RedisRecovery::new();
    let source = || Some(room_map::MapSource::Storage("hall.tmj".into()));
    let reload = VariableReload {
        meeting_tags: None,
        source: source(),
        epoch: MapEpoch(1),
        defs: Ok(defs),
        saved: HashMap::from([("pending".into(), "1".into())]),
        redis_recovery: recovery,
    };
    assert!(apply_variable_reload(MapEpoch(1), &mut None, &mut source(), &mut vars, &mut None, &mut active, reload));
    assert_eq!(vars.get("door"), Some("true"));
    assert_eq!(vars.get("cleared"), Some("true"));
    assert_eq!(vars.get("secret"), None, "a changed ACL cannot carry the previous value forward");
    assert_eq!(vars.get("pending"), Some("1"));
    vars.set_during_recovery("local", "3", Writer::RoomApi).unwrap();

    let saved = active.join_next().await.unwrap().unwrap();
    let changes = vars.recover_snapshot(saved);
    assert_eq!(changes.len(), 3);
    assert_eq!(vars.get("door"), Some("false"));
    assert_eq!(vars.get("cleared"), None);
    assert_eq!(vars.get("pending"), Some("2"));
    assert_eq!(vars.get("local"), Some("3"));
}

#[test]
fn malformed_map_permissions_keep_existing_values_restricted() {
    let mut secret = variable("secret");
    secret.persist = true;
    secret.readable_by = Some("vip".into());
    let mut vars = RoomVariables::new(Some(vec![secret]));
    vars.restore([("secret".into(), "42".into())]);
    let map = serde_json::json!({"layers":[{"type":"objectgroup", "objects":[
        {"class":"variable", "name":"secret", "properties":[
            {"name":"persist", "value":true}, {"name":"readableBy", "value":42}
        ]}
    ]}]});
    let reload = VariableReload {
        meeting_tags: None,
        source: None,
        epoch: MapEpoch(1),
        defs: wa_core::variables::from_tmj(&map),
        saved: HashMap::from([("secret".into(), "42".into())]),
        redis_recovery: RedisRecovery::new(),
    };
    let mut warning = None;
    assert!(apply_variable_reload(
        MapEpoch(1),
        &mut None,
        &mut None,
        &mut vars,
        &mut warning,
        &mut RedisRecovery::new(),
        reload
    ));
    assert!(vars.readable(&[]).is_empty());
    assert_eq!(vars.readable(&["vip".into()]).len(), 1);
    assert!(warning.is_some());
}

#[test]
fn a_stale_map_reload_does_not_replace_current_variable_definitions() {
    let mut room_vars = RoomVariables::new(Some(vec![variable("currentMapOnly")]));
    let mut map_warning = None;

    let applied = apply_variable_reload(
        MapEpoch(2),
        &mut None,
        &mut None,
        &mut room_vars,
        &mut map_warning,
        &mut RedisRecovery::new(),
        VariableReload {
            meeting_tags: None,
            source: None,
            epoch: MapEpoch(1),
            defs: Ok(vec![variable("staleMapOnly")]),
            saved: HashMap::new(),
            redis_recovery: RedisRecovery::new(),
        },
    );

    assert!(!applied, "a reload from an older map must be discarded");
    assert!(room_vars.set("currentMapOnly", "1", Writer::RoomApi).is_ok());
    assert!(room_vars.set("staleMapOnly", "1", Writer::RoomApi).is_err());
}
