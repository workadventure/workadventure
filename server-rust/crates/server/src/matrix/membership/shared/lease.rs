//! One owner per Matrix room. Keep the state and its cleanup deadline in the same Redis slot.
use super::{Accounts, Matrix};
use crate::redis_store::{delete_if_value, try_acquire_lease};
use redis::AsyncCommands;
use redis::aio::ConnectionManager;
use std::time::Duration;

const COMMIT: &str = r#"
if redis.call('GET',KEYS[1]) ~= ARGV[1] then return 0 end
if ARGV[2] == '' then
    redis.call('DEL',KEYS[2])
    redis.call('ZREM',KEYS[3],ARGV[3])
else
    redis.call('SET',KEYS[2],ARGV[2])
    redis.call('ZADD',KEYS[3],ARGV[4],ARGV[3])
end
return 1"#;

const RENEW: &str = r#"
if redis.call('GET',KEYS[1]) ~= ARGV[1] then return 0 end
return redis.call('EXPIRE',KEYS[1],30)"#;

pub(super) struct Lease<'a> {
    room: &'a str,
    conn: ConnectionManager,
    owner: String,
    lock: String,
    state: String,
    due: String,
}

fn prefix(matrix: &Matrix) -> String {
    format!("wa:matrix:v1:{{{}}}", matrix.domain)
}

fn connection(matrix: &Matrix) -> Result<ConnectionManager, String> {
    matrix.redis.clone().ok_or_else(|| "Matrix coordination requires Redis".into())
}

async fn now(conn: &mut ConnectionManager) -> Result<u64, String> {
    let (seconds, micros): (u64, u64) = redis::cmd("TIME").query_async(conn).await.map_err(|e| e.to_string())?;
    Ok(seconds * 1000 + micros / 1000)
}

pub(super) async fn due(matrix: &Matrix) -> Result<Vec<String>, String> {
    let mut conn = connection(matrix)?;
    let time = now(&mut conn).await?;
    redis::cmd("ZRANGEBYSCORE")
        .arg(format!("{}:due", prefix(matrix)))
        .arg("-inf")
        .arg(time)
        .arg("LIMIT")
        .arg(0)
        .arg(32)
        .query_async(&mut conn)
        .await
        .map_err(|e| e.to_string())
}

impl<'a> Lease<'a> {
    pub async fn acquire(matrix: &'a Matrix, room: &'a str) -> Result<Self, String> {
        let prefix = prefix(matrix);
        let mut conn = connection(matrix)?;
        let owner = uuid::Uuid::new_v4().to_string();
        let lock = format!("{prefix}:lock:{room}");
        tokio::time::timeout(Duration::from_secs(10), async {
            while !try_acquire_lease(&mut conn, &lock, &owner, 30).await? {
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|_| "Matrix room lease timed out")??;
        Ok(Self { room, conn, owner, lock, state: format!("{prefix}:room:{room}"), due: format!("{prefix}:due") })
    }

    pub async fn run<T>(&self, operation: impl Future<Output = Result<T, String>>) -> Result<T, String> {
        let mut conn = self.conn.clone();
        tokio::pin!(operation);
        let result = loop {
            tokio::select! {
                result = &mut operation => break result,
                () = tokio::time::sleep(Duration::from_secs(10)) => {
                    let renewed: redis::RedisResult<i64> = redis::cmd("EVAL").arg(RENEW).arg(1).arg(&self.lock)
                        .arg(&self.owner).query_async(&mut conn).await;
                    if !matches!(renewed, Ok(1)) {
                        break Err("Matrix room lease lost".into());
                    }
                }
            }
        };
        delete_if_value(&mut conn, &self.lock, &self.owner).await;
        result
    }

    pub async fn load(&self) -> Result<(Accounts, u64), String> {
        let mut conn = self.conn.clone();
        let state: Option<String> = conn.get(&self.state).await.map_err(|e| e.to_string())?;
        let accounts = match state {
            Some(text) => serde_json::from_str(&text).map_err(|e| e.to_string())?,
            None => Accounts::new(),
        };
        Ok((accounts, now(&mut conn).await?))
    }

    pub async fn save(&self, accounts: &Accounts, deadline: u64) -> Result<(), String> {
        let data = if accounts.is_empty() {
            String::new()
        } else {
            serde_json::to_string(accounts).map_err(|e| e.to_string())?
        };
        let ok: i64 = redis::cmd("EVAL")
            .arg(COMMIT)
            .arg(3)
            .arg(&self.lock)
            .arg(&self.state)
            .arg(&self.due)
            .arg(&self.owner)
            .arg(data)
            .arg(self.room)
            .arg(deadline)
            .query_async(&mut self.conn.clone())
            .await
            .map_err(|e| e.to_string())?;
        if ok == 1 { Ok(()) } else { Err("Matrix room lease lost".into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Env};

    #[tokio::test]
    #[ignore = "requires an isolated Redis on localhost at WA_TEST_REDIS_PORT"]
    async fn replaced_owner_cannot_erase_a_successors_visits_or_release_its_lock() {
        let port = std::env::var("WA_TEST_REDIS_PORT").unwrap();
        let domain = uuid::Uuid::new_v4().to_string();
        let vars = [
            ("SECRET_KEY", "test"),
            ("MATRIX_API_URI", "http://127.0.0.1"),
            ("MATRIX_ADMIN_USER", "admin"),
            ("MATRIX_DOMAIN", &domain),
            ("MATRIX_ADMIN_PASSWORD", "fixture"),
            ("REDIS_HOST", "127.0.0.1"),
            ("REDIS_PORT", &port),
        ];
        let config =
            Config::load(Env::new(vars.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect())).unwrap();
        let matrix = Matrix::from_config(&config, reqwest::Client::new()).unwrap();
        let first = Lease::acquire(&matrix, "!room:test").await.unwrap();
        let mut conn = first.conn.clone();
        conn.del::<_, ()>(&first.lock).await.unwrap();
        let next = Lease::acquire(&matrix, first.room).await.unwrap();
        let mut accounts = Accounts::new();
        accounts.entry("@alice:test".into()).or_default().joined = true;
        let deadline = now(&mut conn).await.unwrap() + 90000;
        next.save(&accounts, deadline).await.unwrap();
        assert!(first.run(first.save(&Accounts::new(), 0)).await.is_err());
        assert_eq!(conn.get::<_, String>(&next.lock).await.unwrap(), next.owner);
        assert!(next.load().await.unwrap().0["@alice:test"].joined);
        assert_eq!(conn.zscore::<_, _, u64>(&next.due, next.room).await.unwrap(), deadline);
        next.run(next.save(&Accounts::new(), 0)).await.unwrap();
    }
}
