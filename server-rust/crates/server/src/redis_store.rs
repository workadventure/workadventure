//! Redis, as the back uses it (REDIS_HOST, REDIS_PORT, REDIS_PASSWORD): hashes only. The room variables that
//! persist, one hash per room URL (RedisVariablesRepository); the player variables, one hash per player and room
//! (`pr_<uuid>_|@|_<roomUrl>`, RedisPlayersVariablesRepository). Without REDIS_HOST nothing is saved, as with
//! the back's Void repositories.
//!
//! A write is never awaited by a room. It waits here, the newest per field, and goes out when Redis answers: a
//! value set while Redis is down lands when it is back (node-redis queues its commands the same way), and a read
//! meanwhile sees it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use redis::AsyncCommands;
use redis::aio::{ConnectionManager, ConnectionManagerConfig};

use crate::config::Config;

#[derive(Clone, PartialEq)]
enum Write {
    Room(Option<String>),
    Player(Option<String>),
}

type Pending = HashMap<(String, String), Write>;
type Changes = HashMap<String, Option<String>>;

#[derive(Default)]
struct WriteQueue {
    pending: Pending,
    readers: HashMap<String, HashMap<uuid::Uuid, Changes>>,
}

// HGETALL may finish before the session task resumes. Keep the latest local
// changes for each overlapping read, even if Redis has already acknowledged them.
struct HashRead {
    writes: Arc<parking_lot::Mutex<WriteQueue>>,
    key: Option<String>,
    id: uuid::Uuid,
}

impl HashRead {
    fn begin(store: &RedisStore, key: &str) -> Self {
        let id = uuid::Uuid::new_v4();
        let mut queue = store.writes.lock();
        let mut changes = Changes::new();
        for ((k, field), write) in &queue.pending {
            if k == key {
                let (Write::Room(value) | Write::Player(value)) = write;
                changes.insert(field.clone(), value.clone());
            }
        }
        queue.readers.entry(key.to_owned()).or_default().insert(id, changes);
        Self { writes: store.writes.clone(), key: Some(key.to_owned()), id }
    }

    fn take_changes(&mut self) -> Changes {
        let Some(key) = self.key.take() else { return Changes::new() };
        let mut queue = self.writes.lock();
        let Some(readers) = queue.readers.get_mut(&key) else { return Changes::new() };
        let changes = readers.remove(&self.id).unwrap_or_default();
        if readers.is_empty() {
            queue.readers.remove(&key);
        }
        changes
    }
}

impl Drop for HashRead {
    fn drop(&mut self) {
        self.take_changes();
    }
}

#[derive(Default)]
pub(crate) struct HashSnapshot {
    pub values: HashMap<String, String>,
    pub incomplete: bool,
}

/// The consumer chooses when its snapshot becomes final. Dropping an unfinished
/// read also unregisters it, including when a queued room join is cancelled.
#[derive(Default)]
pub(crate) struct PendingHash {
    snapshot: HashSnapshot,
    overlay: Option<HashRead>,
}

impl PendingHash {
    pub(crate) fn complete(self) -> Option<Self> {
        (!self.snapshot.incomplete).then_some(self)
    }

    pub(crate) fn finish(mut self) -> HashSnapshot {
        if let Some(mut read) = self.overlay.take() {
            for (name, value) in read.take_changes() {
                if let Some(value) = value {
                    self.snapshot.values.insert(name, value);
                } else {
                    self.snapshot.values.remove(&name);
                }
            }
        }
        self.snapshot
    }
}

pub struct RedisStore {
    conn: Option<ConnectionManager>,
    writes: Arc<parking_lot::Mutex<WriteQueue>>,
    wake: tokio::sync::Notify,
    drained: tokio::sync::Notify,
}

fn connection_info(config: &Config, db: Option<&str>) -> Option<redis::ConnectionInfo> {
    use redis::IntoConnectionInfo;
    let host = config.redis_host.as_deref()?;
    let host = host.strip_prefix('[').and_then(|v| v.strip_suffix(']')).unwrap_or(host);
    let mut settings = redis::RedisConnectionInfo::default();
    if let Some(password) = &config.redis_password {
        settings = settings.set_password(password);
    }
    if let Some(db) = db.filter(|d| !d.is_empty()) {
        settings = settings.set_db(db.parse().inspect_err(|_| tracing::error!("invalid Redis database")).ok()?);
    }
    let info = (host, config.redis_port).into_connection_info().ok()?;
    Some(info.set_redis_settings(settings))
}

/// A connection to REDIS_HOST, on database `db` (0 when None); None without REDIS_HOST.
pub fn connect(config: &Config, db: Option<&str>) -> Option<ConnectionManager> {
    let client = redis::Client::open(connection_info(config, db)?)
        .inspect_err(|e| tracing::error!(error = %e, "invalid Redis address"))
        .ok()?;
    let settings = ConnectionManagerConfig::new()
        .set_connection_timeout(Some(Duration::from_secs(2)))
        .set_response_timeout(Some(Duration::from_secs(2)))
        .set_max_delay(Duration::from_secs(5));
    ConnectionManager::new_lazy_with_config(client, settings)
        .inspect_err(|e| tracing::error!(error = %e, "could not set up Redis"))
        .ok()
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl RedisStore {
    /// Must run inside the runtime: the connection is made on first use, and remade after a failure.
    pub fn new(config: &Config) -> Arc<Self> {
        // DB 0: the back and the pusher never read REDIS_DB_NUMBER.
        let conn = connect(config, None);
        if conn.is_none() {
            tracing::warn!("REDIS_HOST is not set: no variables will be persisted");
        }
        let store = Arc::new(Self {
            conn,
            writes: Default::default(),
            wake: tokio::sync::Notify::new(),
            drained: tokio::sync::Notify::new(),
        });
        if store.conn.is_some() {
            tokio::spawn(writer(store.clone()));
        }
        store
    }

    /// A hash, with the writes still waiting. If Redis cannot be read, those writes only.
    pub async fn hash(&self, key: &str) -> HashMap<String, String> {
        self.read_hash(key, None).await.finish().values
    }

    pub(crate) async fn room_snapshot(&self, key: &str) -> HashSnapshot {
        self.pending_hash(key).await.finish()
    }

    pub(crate) async fn pending_hash(&self, key: &str) -> PendingHash {
        // Bound the initial wait even while the connection manager is reconnecting.
        self.read_hash(key, Some(Duration::from_secs(2))).await
    }

    async fn read_hash(&self, key: &str, timeout: Option<Duration>) -> PendingHash {
        let Some(mut conn) = self.conn.clone() else { return PendingHash::default() };
        let overlay = HashRead::begin(self, key);
        let read = conn.hgetall(key);
        let result = match timeout {
            Some(duration) => tokio::time::timeout(duration, read).await,
            None => Ok(read.await),
        };
        let snapshot = match result {
            Ok(Ok(values)) => HashSnapshot { values, incomplete: false },
            failure => {
                tracing::warn!(%key, ?failure, "could not read from Redis");
                HashSnapshot { incomplete: true, ..Default::default() }
            }
        };
        PendingHash { snapshot, overlay: Some(overlay) }
    }

    pub(crate) fn remove_expired(&self, key: &str, expired: Vec<(String, String)>) {
        if expired.is_empty() {
            return;
        }
        let Some(mut conn) = self.conn.clone() else { return };
        // A concurrent session may already have replaced a field since HGETALL.
        let mut command = redis::cmd("EVAL");
        command
            .arg(
                r#"
            for i = 1, #ARGV, 2 do
                if redis.call('HGET', KEYS[1], ARGV[i]) == ARGV[i + 1] then
                    redis.call('HDEL', KEYS[1], ARGV[i])
                end
            end
            return 1
        "#,
            )
            .arg(1)
            .arg(key);
        for (name, raw) in expired {
            command.arg(name).arg(raw);
        }
        tokio::spawn(async move {
            if !matches!(
                tokio::time::timeout(Duration::from_secs(2), command.query_async::<i64>(&mut conn)).await,
                Ok(Ok(_))
            ) {
                tracing::warn!("could not remove expired player variables");
            }
        });
    }

    /// The writer keeps fields pending until Redis acknowledges their latest value.
    /// Shutdown supplies the deadline, including when Redis remains unavailable.
    pub async fn drain(&self) {
        loop {
            let drained = self.drained.notified();
            if self.writes.lock().pending.is_empty() {
                return;
            }
            drained.await;
        }
    }

    fn queue(&self, key: &str, field: &str, write: Write) {
        if self.conn.is_none() {
            return;
        }
        let mut queue = self.writes.lock();
        if let Some(readers) = queue.readers.get_mut(key) {
            let (Write::Room(value) | Write::Player(value)) = &write;
            for changes in readers.values_mut() {
                changes.insert(field.to_owned(), value.clone());
            }
        }
        queue.pending.insert((key.to_owned(), field.to_owned()), write);
        drop(queue);
        self.wake.notify_one();
    }

    pub(crate) fn save_player_variable(&self, key: &str, name: &str, value: Option<String>) {
        self.queue(key, name, Write::Player(value));
    }

    pub async fn room_variables(&self, room: &str) -> Vec<(String, String)> {
        self.room_snapshot(room).await.values.into_iter().collect()
    }

    pub fn save_room_variable(&self, room: &str, name: &str, value: &str) {
        self.queue(room, name, Write::Room((!value.is_empty()).then(|| value.to_owned())));
    }
}

const DELETE_IF_VALUE_SCRIPT: &str =
    "if redis.call('get', KEYS[1]) == ARGV[1] then return redis.call('del', KEYS[1]) else return 0 end";

fn delete_if_value_cmd(key: &str, expected: &str) -> redis::Cmd {
    let mut cmd = redis::cmd("EVAL");
    cmd.arg(DELETE_IF_VALUE_SCRIPT).arg(1).arg(key).arg(expected);
    cmd
}

/// Attempts to acquire a distributed lease (`SET <lock_key> <owner> NX EX <ttl_secs>`).
/// Returns `Ok(true)` if acquired, `Ok(false)` if already held by another owner.
pub async fn try_acquire_lease(
    conn: &mut ConnectionManager,
    lock_key: &str,
    owner: &str,
    ttl_secs: u64,
) -> Result<bool, String> {
    if ttl_secs == 0 {
        return Err("lease TTL must be greater than 0 seconds".to_owned());
    }
    let taken: Option<String> = redis::cmd("SET")
        .arg(lock_key)
        .arg(owner)
        .arg("NX")
        .arg("EX")
        .arg(ttl_secs)
        .query_async(conn)
        .await
        .map_err(|e| e.to_string())?;
    Ok(taken.is_some())
}

/// Never remove a lease or cached token that another server has replaced.
pub async fn delete_if_value(conn: &mut ConnectionManager, key: &str, expected: &str) {
    let _: Result<i64, _> = delete_if_value_cmd(key, expected).query_async(conn).await;
}

// Each session sees only a snapshot. Update the field and compute the hash deadline from
// Redis in one operation so a stale session cannot expire another room's permanent data.
// The value format is "<absolute expiry in ms or empty>:<visibility>:<json>".
const SAVE_PLAYER_VARIABLE: &str = r#"
local key = KEYS[1]
if ARGV[2] == '' then
    redis.call('HDEL', key, ARGV[1])
else
    redis.call('HSET', key, ARGV[1], ARGV[2])
    if string.sub(ARGV[2], 1, 1) == ':' then
        return redis.call('PERSIST', key)
    end
end
local deadline = 0
for _, value in ipairs(redis.call('HVALS', key)) do
    local expires = tonumber(string.match(value, '^(%d+):'))
    if not expires then return redis.call('PERSIST', key) end
    deadline = math.max(deadline, expires)
end
return redis.call('PEXPIREAT', key, deadline)
"#;

async fn flush_fields(store: &RedisStore, conn: &mut ConnectionManager, fields: Pending) -> bool {
    let mut complete = true;
    for ((key, field), write) in fields {
        let sent: redis::RedisResult<()> = match &write {
            Write::Room(Some(v)) => conn.hset(&key, &field, v).await,
            Write::Room(None) => conn.hdel(&key, &field).await,
            Write::Player(value) => {
                redis::cmd("EVAL")
                    .arg(SAVE_PLAYER_VARIABLE)
                    .arg(1)
                    .arg(&key)
                    .arg(&field)
                    .arg(value.as_deref().unwrap_or_default())
                    .query_async(conn)
                    .await
            }
        };
        if let Err(e) = sent {
            tracing::error!(%key, %field, error = %e, "could not write to Redis, retrying");
            // A mismatched key type is local to that key. Keep its write queued and
            // let unrelated rooms make progress before the next retry.
            if e.code() == Some("WRONGTYPE") {
                complete = false;
                continue;
            }
            return false;
        }
        let p = &mut store.writes.lock().pending;
        // Unless it changed meanwhile: then the newer one goes next round.
        if p.get(&(key.clone(), field.clone())) == Some(&write) {
            p.remove(&(key, field));
            if p.is_empty() {
                store.drained.notify_waiters();
            }
        }
    }
    complete
}

async fn writer(store: Arc<RedisStore>) {
    let Some(mut conn) = store.conn.clone() else { return };
    let mut delay = Duration::from_millis(250);
    loop {
        let fields = store.writes.lock().pending.clone();
        if fields.is_empty() {
            store.wake.notified().await;
            continue;
        }
        if flush_fields(&store, &mut conn, fields).await {
            delay = Duration::from_millis(250);
        } else {
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redis_host_and_password_are_literal_connection_settings() {
        let config = Config::load(crate::config::Env::new(HashMap::from([
            ("SECRET_KEY".into(), "test".into()),
            ("REDIS_HOST".into(), "cache.test".into()),
            ("REDIS_PASSWORD".into(), "test/%23#?@".into()),
        ])))
        .unwrap();
        let info = connection_info(&config, Some("3")).unwrap();
        assert_eq!(info.redis_settings().password(), Some("test/%23#?@"));
        assert_eq!(info.redis_settings().db(), 3);
        let config = Config { redis_host: Some("::1".into()), redis_password: None, ..config };
        let info = connection_info(&config, None).unwrap();
        assert_eq!(info.addr(), &redis::ConnectionAddr::Tcp("::1".into(), config.redis_port));
        assert_eq!(info.redis_settings().db(), 0);
    }

    async fn drain(store: &RedisStore) {
        tokio::time::timeout(Duration::from_secs(5), store.drain())
            .await
            .expect("Redis did not acknowledge queued writes");
    }

    fn isolated_redis() -> Config {
        let port = std::env::var("WA_TEST_REDIS_PORT").unwrap().parse::<u16>().unwrap();
        Config::load(crate::config::Env::new(HashMap::from([
            ("SECRET_KEY".into(), "test".into()),
            ("REDIS_HOST".into(), "127.0.0.1".into()),
            ("REDIS_PORT".into(), port.to_string()),
        ])))
        .unwrap()
    }

    #[tokio::test]
    #[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
    async fn a_wrong_type_in_one_room_does_not_block_other_rooms() {
        let mut conn = connect(&isolated_redis(), None).unwrap();
        let fields: Pending = (0..2)
            .map(|_| ((uuid::Uuid::new_v4().to_string(), "door".into()), Write::Room(Some("true".into()))))
            .collect();
        let mut keys = fields.keys().map(|(key, _)| key.clone());
        let blocked = keys.next().unwrap();
        let healthy = keys.next().unwrap();
        let store = RedisStore {
            conn: Some(conn.clone()),
            writes: Arc::new(parking_lot::Mutex::new(WriteQueue { pending: fields.clone(), ..Default::default() })),
            wake: tokio::sync::Notify::new(),
            drained: tokio::sync::Notify::new(),
        };
        conn.set::<_, _, ()>(&blocked, "not a hash").await.unwrap();
        assert!(!flush_fields(&store, &mut conn, fields).await);
        assert_eq!(conn.hget::<_, _, Option<String>>(&healthy, "door").await.unwrap().as_deref(), Some("true"));
        let remaining = store.writes.lock().pending.clone();
        assert_eq!(remaining.len(), 1);
        conn.del::<_, ()>(&blocked).await.unwrap();
        assert!(flush_fields(&store, &mut conn, remaining).await);
        assert_eq!(conn.hget::<_, _, String>(&blocked, "door").await.unwrap(), "true");
        conn.del::<_, ()>(&[blocked, healthy]).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
    async fn a_suspended_hash_read_observes_writes_acknowledged_before_it_resumes() {
        let store = RedisStore::new(&isolated_redis());
        let key = uuid::Uuid::new_v4().to_string();
        store.save_room_variable(&key, "door", "false");
        store.save_room_variable(&key, "score", "1");
        let read = store.hash(&key);
        tokio::pin!(read);
        tokio::select! {
            biased;
            _ = &mut read => panic!("expected HGETALL to wait for Redis"),
            _ = std::future::ready(()) => {}
        }

        tokio::select! {
            biased;
            _ = store.hash(&key) => panic!("expected another pending read"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(store.writes.lock().readers[&key].len(), 1, "the cancelled reader must be released");
        // Let the writer finish without polling the reader again.
        store.save_room_variable(&key, "door", "");
        store.save_room_variable(&key, "score", "2");
        store.save_room_variable(&key, "new", "3");
        drain(&store).await;
        let expected = HashMap::from([("score".into(), "2".into()), ("new".into(), "3".into())]);
        assert_eq!(read.await, expected);
        assert!(store.writes.lock().readers.is_empty());
        assert_eq!(store.hash(&key).await, expected);
        store.conn.clone().unwrap().del::<_, ()>(&key).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
    async fn queued_player_join_uses_changes_acknowledged_after_both_hash_reads() {
        use crate::player_variables::PendingVariables;

        let store = RedisStore::new(&isolated_redis());
        let room = uuid::Uuid::new_v4().to_string();
        let world = uuid::Uuid::new_v4().to_string();
        store.save_player_variable(&world, "badge", Some(":1:1".into()));
        store.save_player_variable(&room, "color", Some(":0:2".into()));
        drain(&store).await;

        let queued = PendingVariables::load(&store, room.clone(), Some(world.clone())).await.unwrap();
        let cancelled = PendingVariables::load(&store, room.clone(), Some(world.clone())).await.unwrap();
        drop(cancelled);
        assert_eq!(store.writes.lock().readers[&room].len(), 1);
        assert_eq!(store.writes.lock().readers[&world].len(), 1);
        // Another tab writes while the join waits for a room reload. Redis has
        // already acknowledged every write by the time the actor admits the player.
        store.save_player_variable(&room, "badge", Some(":0:3".into()));
        store.save_player_variable(&world, "color", Some(":1:4".into()));
        store.save_player_variable(&room, "color", None);
        drain(&store).await;

        let (visible, personal) = queued.finish(&store).join();
        assert_eq!(visible.get("badge"), None);
        assert_eq!(visible.get("color").map(String::as_str), Some("4"));
        let personal: HashMap<_, _> = personal.into_iter().map(|v| (v.name, v.value)).collect();
        assert_eq!(personal, HashMap::from([("badge".into(), "3".into()), ("color".into(), "4".into())]));
        assert!(store.writes.lock().readers.is_empty());
        store.conn.clone().unwrap().del::<_, ()>(&[room, world]).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
    async fn real_redis_reloads_room_and_player_hashes_and_clears_stale_expiry() {
        use crate::player_variables::{Mine, key, world_key};

        let config = isolated_redis();
        let writer = RedisStore::new(&config);
        let reader = RedisStore::new(&config);
        let mut connection = connect(&config, None).unwrap();
        let id = format!("wa-test-{}-{}", std::process::id(), now_ms());
        let room = format!("https://maps.invalid/{id}");
        let (mut player, world) =
            Mine::load_scopes(&writer, key(&id, &room), Some(world_key(&id, "world"))).await.unwrap();
        let mut world = world.unwrap();
        let mut other_session = Mine::load_scopes(&reader, player.key.clone(), None).await.unwrap().0;
        writer.save_room_variable(&room, "value", "1");
        writer.save_room_variable(&room, "value", "2");
        player.save(&writer, "value", "3", true, Some(Duration::from_secs(60)));
        world.save(&writer, "value", "4", false, None);
        drain(&writer).await;
        assert_eq!(reader.room_variables(&room).await, vec![("value".to_owned(), "2".to_owned())]);
        let (local, shared) = Mine::load_scopes(&reader, player.key.clone(), Some(world.key.clone())).await.unwrap();
        assert_eq!(local.saved, player.saved);
        assert_eq!(shared.unwrap().saved, world.saved);
        assert!(connection.ttl::<_, i64>(&player.key).await.unwrap() > 0);

        player.save(&writer, "value", "5", false, None);
        world.save(&writer, "value", "", false, None);
        drain(&writer).await;
        assert_eq!(reader.hash(&player.key).await["value"], ":0:5");
        assert!(reader.hash(&world.key).await.is_empty());
        let ttl: i64 = connection.ttl(&player.key).await.unwrap();
        // Both operations can be queued before the writer takes its snapshot.
        player.save(&writer, "value", "6", false, Some(Duration::from_secs(60)));
        player.save(&writer, "value", "7", true, None);
        drain(&writer).await;
        assert_eq!(connection.ttl::<_, i64>(&player.key).await.unwrap(), -1);
        assert_eq!(reader.hash(&player.key).await["value"], ":1:7");
        // Other rooms may have loaded this world hash before the permanent value existed.
        other_session.save(&reader, "temporary", "8", false, Some(Duration::from_secs(60)));
        drain(&reader).await;
        assert_eq!(connection.ttl::<_, i64>(&player.key).await.unwrap(), -1);
        player.save(&writer, "value", "", false, None);
        drain(&writer).await;
        assert!(connection.ttl::<_, i64>(&player.key).await.unwrap() > 0);
        player.save(&writer, "long", "9", true, Some(Duration::from_secs(3600)));
        drain(&writer).await;
        other_session.save(&reader, "temporary", "10", false, Some(Duration::from_secs(10)));
        drain(&reader).await;
        assert!(connection.ttl::<_, i64>(&player.key).await.unwrap() > 3500);
        let _: usize = connection.del(&[room, player.key, world.key]).await.unwrap();
        assert_eq!(ttl, -1, "permanent player data must outlive a previous TTL");
    }

    #[tokio::test]
    async fn void_store_without_redis_host_is_noop() {
        let store = RedisStore {
            conn: None,
            writes: Default::default(),
            wake: tokio::sync::Notify::new(),
            drained: tokio::sync::Notify::new(),
        };
        store.save_room_variable("room", "k", "v");
        store.save_player_variable("player", "k", None);
        assert!(store.hash("room").await.is_empty());
        assert!(store.writes.lock().pending.is_empty());
    }

    #[tokio::test]
    async fn try_acquire_lease_rejects_zero_ttl_before_redis_io() {
        let client = redis::Client::open("redis://127.0.0.1:1").unwrap();
        let settings = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(Duration::from_millis(50)))
            .set_response_timeout(Some(Duration::from_millis(50)))
            .set_number_of_retries(0);
        let mut conn = ConnectionManager::new_lazy_with_config(client, settings).unwrap();
        let err = try_acquire_lease(&mut conn, "lock:test", "owner-1", 0).await.unwrap_err();
        assert!(err.to_ascii_lowercase().contains("ttl"), "expected explicit TTL validation error, got: {err}");
    }

    #[test]
    fn delete_if_value_cmd_builds_atomic_lua_eval() {
        let cmd = delete_if_value_cmd("lock:test", "owner-1");
        let args: Vec<&[u8]> = cmd
            .args_iter()
            .map(|arg| match arg {
                redis::Arg::Simple(bytes) => bytes,
                redis::Arg::Cursor => panic!("unexpected cursor arg"),
                _ => panic!("unexpected redis arg"),
            })
            .collect();
        assert_eq!(
            args,
            vec![
                b"EVAL".as_slice(),
                DELETE_IF_VALUE_SCRIPT.as_bytes(),
                b"1".as_slice(),
                b"lock:test".as_slice(),
                b"owner-1".as_slice(),
            ]
        );
    }

    fn take_resp_command(buf: &mut Vec<u8>) -> Option<Vec<String>> {
        let pos = buf.windows(2).position(|w| w == b"\r\n")?;
        if buf[0] != b'*' {
            return None;
        }
        let count: usize = std::str::from_utf8(&buf[1..pos]).ok()?.parse().ok()?;
        let mut idx = pos + 2;
        let mut args = Vec::with_capacity(count);
        for _ in 0..count {
            if idx >= buf.len() || buf[idx] != b'$' {
                return None;
            }
            let len_end = buf[idx..].windows(2).position(|w| w == b"\r\n")? + idx;
            let len: usize = std::str::from_utf8(&buf[idx + 1..len_end]).ok()?.parse().ok()?;
            let start = len_end + 2;
            let end = start + len;
            if end + 2 > buf.len() {
                return None;
            }
            args.push(String::from_utf8_lossy(&buf[start..end]).into_owned());
            idx = end + 2;
        }
        buf.drain(..idx);
        Some(args)
    }

    #[tokio::test]
    async fn delete_if_value_uses_atomic_lua_eval_instead_of_get_then_del() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut commands = Vec::new();
            loop {
                while let Some(args) = take_resp_command(&mut buf) {
                    let name = args.first().map(|s| s.to_ascii_uppercase()).unwrap_or_default();
                    if name == "CLIENT" {
                        let _ = socket.write_all(b"+OK\r\n").await;
                        continue;
                    }
                    commands.push(args);
                    if name == "EVAL" {
                        let _ = socket.write_all(b":1\r\n").await;
                        return commands;
                    } else if name == "GET" {
                        let _ = socket.write_all(b"$7\r\nowner-1\r\n").await;
                    } else {
                        let _ = socket.write_all(b":1\r\n").await;
                    }
                }
                let n = tokio::time::timeout(Duration::from_millis(500), socket.read(&mut chunk))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            commands
        });

        let client = redis::Client::open(format!("redis://{addr}")).unwrap();
        let settings = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(Duration::from_secs(1)))
            .set_response_timeout(Some(Duration::from_secs(1)))
            .set_number_of_retries(0);
        let mut conn = ConnectionManager::new_lazy_with_config(client, settings).unwrap();
        delete_if_value(&mut conn, "lock:test", "owner-1").await;

        let commands = server.await.unwrap();
        assert_eq!(
            commands,
            vec![vec![
                "EVAL".to_owned(),
                DELETE_IF_VALUE_SCRIPT.to_owned(),
                "1".to_owned(),
                "lock:test".to_owned(),
                "owner-1".to_owned(),
            ]]
        );
    }
}
