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
    Set(String),
    SetPermanent(String),
    Delete,
}

#[derive(Default)]
struct Pending {
    /// (key, field) -> what to do.
    fields: HashMap<(String, String), Write>,
    /// key -> when it expires (Unix ms).
    expires: HashMap<String, u64>,
}

pub struct RedisStore {
    conn: Option<ConnectionManager>,
    pending: parking_lot::Mutex<Pending>,
    wake: tokio::sync::Notify,
}

/// A connection to REDIS_HOST, on database `db` (0 when None); None without REDIS_HOST.
pub fn connect(config: &Config, db: Option<&str>) -> Option<ConnectionManager> {
    let host = config.redis_host.as_ref()?;
    let password = config.redis_password.as_deref().map_or(String::new(), |p| format!(":{p}@"));
    let db = db.filter(|d| !d.is_empty()).map_or(String::new(), |d| format!("/{d}"));
    let client = redis::Client::open(format!("redis://{password}{host}:{}{db}", config.redis_port))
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
            pending: parking_lot::Mutex::new(Pending::default()),
            wake: tokio::sync::Notify::new(),
        });
        if store.conn.is_some() {
            tokio::spawn(writer(store.clone()));
        }
        store
    }

    /// A hash, with the writes still waiting. If Redis cannot be read, those writes only.
    pub async fn hash(&self, key: &str) -> HashMap<String, String> {
        let Some(mut conn) = self.conn.clone() else { return HashMap::new() };
        let mut saved: HashMap<String, String> = conn.hgetall(key).await.unwrap_or_else(|e| {
            tracing::error!(%key, error = %e, "could not read from Redis");
            HashMap::new()
        });
        for ((k, field), write) in self.pending.lock().fields.iter() {
            if k == key {
                match write {
                    Write::Set(v) | Write::SetPermanent(v) => saved.insert(field.clone(), v.clone()),
                    Write::Delete => saved.remove(field),
                };
            }
        }
        saved
    }

    fn queue(&self, key: &str, field: &str, write: Write) {
        if self.conn.is_none() {
            return;
        }
        let mut pending = self.pending.lock();
        if matches!(write, Write::SetPermanent(_)) {
            pending.expires.remove(key);
        }
        pending.fields.insert((key.to_owned(), field.to_owned()), write);
        drop(pending);
        self.wake.notify_one();
    }

    pub fn set(&self, key: &str, field: &str, value: &str) {
        self.queue(key, field, Write::Set(value.to_owned()));
    }

    /// HSET alone keeps the old hash TTL, even when the player variable becomes permanent.
    pub(crate) fn set_permanent(&self, key: &str, field: &str, value: &str) {
        self.queue(key, field, Write::SetPermanent(value.to_owned()));
    }

    pub fn delete(&self, key: &str, field: &str) {
        self.queue(key, field, Write::Delete);
    }

    /// The whole hash goes at `at_ms` (EXPIRE, sent after the writes before it).
    pub fn expire_at(&self, key: &str, at_ms: u64) {
        if self.conn.is_none() {
            return;
        }
        self.pending.lock().expires.insert(key.to_owned(), at_ms);
        self.wake.notify_one();
    }

    pub async fn room_variables(&self, room: &str) -> Vec<(String, String)> {
        self.hash(room).await.into_iter().collect()
    }

    pub fn save_room_variable(&self, room: &str, name: &str, value: &str) {
        self.set(room, name, value);
    }
}

const RELEASE_LEASE_SCRIPT: &str =
    "if redis.call('get', KEYS[1]) == ARGV[1] then return redis.call('del', KEYS[1]) else return 0 end";

fn release_lease_cmd(lock_key: &str, owner: &str) -> redis::Cmd {
    let mut cmd = redis::cmd("EVAL");
    cmd.arg(RELEASE_LEASE_SCRIPT).arg(1).arg(lock_key).arg(owner);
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

/// Releases a distributed lease only if it is still owned by `owner`.
pub async fn release_lease(conn: &mut ConnectionManager, lock_key: &str, owner: &str) {
    let _: Result<i64, _> = release_lease_cmd(lock_key, owner).query_async(conn).await;
}

async fn flush_fields(
    store: &RedisStore,
    conn: &mut ConnectionManager,
    fields: Vec<((String, String), Write)>,
) -> bool {
    for ((key, field), write) in fields {
        let sent: redis::RedisResult<()> = match &write {
            Write::Set(v) => conn.hset(&key, &field, v).await,
            Write::SetPermanent(v) => {
                redis::pipe()
                    .atomic()
                    .cmd("HSET")
                    .arg(&key)
                    .arg(&field)
                    .arg(v)
                    .ignore()
                    .cmd("PERSIST")
                    .arg(&key)
                    .ignore()
                    .query_async(conn)
                    .await
            }
            Write::Delete => conn.hdel(&key, &field).await,
        };
        if let Err(e) = sent {
            tracing::error!(%key, %field, error = %e, "could not write to Redis, retrying");
            return false;
        }
        let mut p = store.pending.lock();
        // Unless it changed meanwhile: then the newer one goes next round.
        if p.fields.get(&(key.clone(), field.clone())) == Some(&write) {
            p.fields.remove(&(key, field));
        }
    }
    true
}

async fn flush_expires(store: &RedisStore, conn: &mut ConnectionManager, expires: Vec<(String, u64)>) -> bool {
    for (key, at) in expires {
        let secs = at.saturating_sub(now_ms()).div_ceil(1000).max(1) as i64;
        if let Err(e) = conn.expire::<_, ()>(&key, secs).await {
            tracing::error!(%key, error = %e, "could not set an expiry in Redis, retrying");
            return false;
        }
        let mut p = store.pending.lock();
        if p.expires.get(&key) == Some(&at) {
            p.expires.remove(&key);
        }
    }
    true
}

async fn writer(store: Arc<RedisStore>) {
    let Some(mut conn) = store.conn.clone() else { return };
    let mut delay = Duration::from_millis(250);
    loop {
        let (fields, expires): (Vec<_>, Vec<_>) = {
            let p = store.pending.lock();
            (
                p.fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                p.expires.iter().map(|(k, v)| (k.clone(), *v)).collect(),
            )
        };
        if fields.is_empty() && expires.is_empty() {
            store.wake.notified().await;
            continue;
        }
        let ok = flush_fields(&store, &mut conn, fields).await && flush_expires(&store, &mut conn, expires).await;
        if ok {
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

    async fn drain(store: &RedisStore) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                {
                    let pending = store.pending.lock();
                    if pending.fields.is_empty() && pending.expires.is_empty() {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Redis did not acknowledge queued writes");
    }

    #[tokio::test]
    #[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
    async fn real_redis_reloads_room_and_player_hashes_and_clears_stale_expiry() {
        use crate::config::Env;
        use crate::player_variables::{Mine, key, world_key};

        let port = std::env::var("WA_TEST_REDIS_PORT").unwrap().parse::<u16>().unwrap();
        let config = Config::load(Env::new(HashMap::from([
            ("SECRET_KEY".into(), "test".into()),
            ("REDIS_HOST".into(), "127.0.0.1".into()),
            ("REDIS_PORT".into(), port.to_string()),
        ])))
        .unwrap();
        let writer = RedisStore::new(&config);
        let reader = RedisStore::new(&config);
        let mut connection = connect(&config, None).unwrap();
        let id = format!("wa-test-{}-{}", std::process::id(), now_ms());
        let room = format!("https://maps.invalid/{id}");
        let mut player = Mine::load(&writer, key(&id, &room)).await;
        let mut world = Mine::load(&writer, world_key(&id, "world")).await;
        writer.save_room_variable(&room, "value", "1");
        writer.save_room_variable(&room, "value", "2");
        player.save(&writer, "value", "3", true, Some(60));
        world.save(&writer, "value", "4", false, None);
        drain(&writer).await;
        assert_eq!(reader.room_variables(&room).await, vec![("value".to_owned(), "2".to_owned())]);
        assert_eq!(Mine::load(&reader, player.key.clone()).await.saved, player.saved);
        assert_eq!(Mine::load(&reader, world.key.clone()).await.saved, world.saved);
        assert!(connection.ttl::<_, i64>(&player.key).await.unwrap() > 0);

        player.save(&writer, "value", "5", false, None);
        world.save(&writer, "value", "", false, None);
        drain(&writer).await;
        assert_eq!(reader.hash(&player.key).await["value"], ":0:5");
        assert!(reader.hash(&world.key).await.is_empty());
        let ttl: i64 = connection.ttl(&player.key).await.unwrap();
        // Both operations can be queued before the writer takes its snapshot.
        player.save(&writer, "value", "6", false, Some(60));
        player.save(&writer, "value", "7", true, None);
        drain(&writer).await;
        assert_eq!(connection.ttl::<_, i64>(&player.key).await.unwrap(), -1);
        assert_eq!(reader.hash(&player.key).await["value"], ":1:7");
        let _: usize = connection.del(&[room, player.key, world.key]).await.unwrap();
        assert_eq!(ttl, -1, "permanent player data must outlive a previous TTL");
    }

    #[tokio::test]
    async fn void_store_without_redis_host_is_noop() {
        let store = RedisStore {
            conn: None,
            pending: parking_lot::Mutex::new(Pending::default()),
            wake: tokio::sync::Notify::new(),
        };
        store.set("room", "k", "v");
        store.delete("room", "k");
        store.expire_at("room", now_ms() + 1000);
        assert!(store.hash("room").await.is_empty());
        assert!(store.pending.lock().fields.is_empty());
        assert!(store.pending.lock().expires.is_empty());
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
    fn release_lease_cmd_builds_atomic_lua_eval() {
        let cmd = release_lease_cmd("lock:test", "owner-1");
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
                RELEASE_LEASE_SCRIPT.as_bytes(),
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
    async fn release_lease_uses_atomic_lua_eval_instead_of_get_then_del() {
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
        release_lease(&mut conn, "lock:test", "owner-1").await;

        let commands = server.await.unwrap();
        assert_eq!(
            commands,
            vec![vec![
                "EVAL".to_owned(),
                RELEASE_LEASE_SCRIPT.to_owned(),
                "1".to_owned(),
                "lock:test".to_owned(),
                "owner-1".to_owned(),
            ]]
        );
    }
}
