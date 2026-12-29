//! A logged player's variables that persist (WA.player.state with persist): one Redis hash per player and room,
//! `pr_<uuid>_|@|_<roomUrl>`, each value `"<expiry ms or empty>:<1|0 public>:<json>"`
//! (RedisPlayersVariablesRepository). Anonymous players keep theirs in the browser.
//!
//! The world key is `pw_<uuid>_|@|_<world>`. Local storage maps share their play origin.
//! External Admin maps use the supplied group. Ungrouped rooms use only the room key.

use std::collections::BTreeMap;
use std::time::Duration;
use wa_core::user::{PlayerVariable, VisibleVariables};
use wa_proto::messages::{VariableMessage, set_player_variable_message::Scope};

use crate::redis_store::{PendingHash, RedisStore, now_ms};

pub fn key(uuid: &str, room_url: &str) -> String {
    format!("pr_{uuid}_|@|_{room_url}")
}

pub fn world_key(uuid: &str, world: &str) -> String {
    format!("pw_{uuid}_|@|_{world}")
}

/// A saved variable: value (JSON text), public, expiry (Unix ms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub value: String,
    pub public: bool,
    pub expires: Option<u64>,
}

pub fn encode(s: &Saved) -> String {
    let expires = s.expires.map_or(String::new(), |e| e.to_string());
    format!("{expires}:{}:{}", u8::from(s.public), s.value)
}

/// None for a malformed or expired entry (the back skips both).
pub fn decode(raw: &str, now: u64) -> Option<Saved> {
    parse_saved(raw).filter(|s| s.expires.is_none_or(|t| t > now))
}

fn parse_saved(raw: &str) -> Option<Saved> {
    let (expires, rest) = raw.split_once(':')?;
    let (public, value) = rest.split_once(':')?;
    let expires = if expires.is_empty() { None } else { Some(expires.parse::<u64>().ok()?) };
    let public = match public {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    Some(Saved { value: value.to_owned(), public, expires })
}

pub fn ttl(asked: Option<i32>, max: Option<Duration>) -> Option<Duration> {
    let requested = asked.map(|seconds| Duration::from_secs(seconds.max(0) as u64));
    match (requested, max) {
        (Some(a), Some(b)) => Some(a.min(b)),
        _ => requested.or(max),
    }
}

// Keep Unix milliseconds exactly representable by Redis Lua numbers.
pub(crate) fn deadline(now: u64, ttl: Duration) -> u64 {
    (u128::from(now) + ttl.as_millis()).min((1 << 53) - 1) as u64
}

/// What a player has saved in a room, and when the whole hash may go.
#[derive(Debug, Default)]
pub struct Mine {
    pub key: String,
    pub saved: BTreeMap<String, Saved>,
}

/// Both reads stay subscribed to local writes until the room admits this tab.
pub struct PendingVariables {
    room: (String, PendingHash),
    world: Option<(String, PendingHash)>,
}

impl PendingVariables {
    pub(crate) async fn load(redis: &RedisStore, room: String, world: Option<String>) -> Option<Self> {
        let (local, shared) = tokio::join!(redis.pending_hash(&room), async {
            match &world {
                Some(key) => redis.pending_hash(key).await,
                None => Default::default(),
            }
        });
        // Missing private room overrides would expose public world values.
        let local = local.complete()?;
        let shared = shared.complete()?;
        Some(Self { room: (room, local), world: world.map(|key| (key, shared)) })
    }

    pub(crate) fn finish(self, redis: &RedisStore) -> OwnerVariables {
        let now = now_ms();
        let parse = |(key, pending): (String, PendingHash)| {
            let mut expired = Vec::new();
            let mut saved = BTreeMap::new();
            for (name, raw) in pending.finish().values {
                let Some(value) = parse_saved(&raw) else { continue };
                if value.expires.is_some_and(|t| t <= now) {
                    expired.push((name, raw));
                } else {
                    saved.insert(name, value);
                }
            }
            redis.remove_expired(&key, expired);
            Mine { key, saved }
        };
        OwnerVariables { room: parse(self.room), world: self.world.map(parse) }
    }
}

impl Mine {
    pub async fn load_scopes(redis: &RedisStore, room: String, world: Option<String>) -> Option<(Self, Option<Self>)> {
        let owner = PendingVariables::load(redis, room, world).await?.finish(redis);
        Some((owner.room, owner.world))
    }

    /// Saves one (an empty value removes it); the hash expires with its last variable when they all have one.
    pub fn save(&mut self, redis: &RedisStore, name: &str, value: &str, public: bool, ttl: Option<Duration>) {
        self.set(name, value, public, ttl.map(|t| deadline(now_ms(), t)), Some(redis));
    }

    fn set(&mut self, name: &str, value: &str, public: bool, expires: Option<u64>, writer: Option<&RedisStore>) {
        let saved = (!value.is_empty()).then(|| Saved { value: value.to_owned(), public, expires });
        if let Some(redis) = writer {
            redis.save_player_variable(&self.key, name, saved.as_ref().map(encode));
        }
        if let Some(saved) = saved {
            self.saved.insert(name.to_owned(), saved);
        } else {
            self.saved.remove(name);
        }
    }
}

/// Both scopes for one authenticated tab. Private data never enters the observer view.
pub struct OwnerVariables {
    room: Mine,
    world: Option<Mine>,
}

impl OwnerVariables {
    pub(crate) fn join(&self) -> (VisibleVariables, Vec<VariableMessage>) {
        let room = self.room.saved.iter().map(|(name, s)| (name.clone(), s.public.then(|| s.value.clone()))).collect();
        let world = self.world.as_ref().map(|w| {
            w.saved.iter().filter(|(_, s)| s.public).map(|(name, s)| (name.clone(), s.value.clone())).collect()
        });
        let owner = self
            .world
            .iter()
            .flat_map(|w| &w.saved)
            .filter(|(name, _)| !self.room.saved.contains_key(*name))
            .chain(&self.room.saved)
            .map(|(name, s)| VariableMessage { name: name.clone(), value: s.value.clone() })
            .collect();
        (VisibleVariables::new(room, world), owner)
    }

    /// Clear a stale fallback before a room deletion can expose it to the owner or observers.
    pub(crate) fn expire_world_fallback(&mut self, name: &str, now: u64) -> Option<PlayerVariable> {
        let world = self.world.as_mut()?;
        if world.saved.get(name)?.expires? > now {
            return None;
        }
        world.saved.remove(name);
        Some(PlayerVariable {
            name: name.to_owned(),
            value: String::new(),
            public: false,
            scope: Scope::World as i32,
            persist: false,
            ttl: None,
        })
    }

    /// Only the author persists the write. Siblings retain their own transient overrides.
    pub(crate) fn apply(
        &mut self,
        update: &PlayerVariable,
        writer: Option<&RedisStore>,
        expires: Option<u64>,
    ) -> Option<PlayerVariable> {
        let name = &update.name;
        let in_world = update.scope == Scope::World as i32 && self.world.is_some();
        let target = if in_world { self.world.as_mut()? } else { &mut self.room };
        target.set(name, &update.value, update.public, expires, writer.filter(|_| update.persist));

        let replacement = if in_world {
            self.room.saved.get(name).map(|v| (Scope::Room, v))
        } else if update.value.is_empty() {
            self.world.as_ref().and_then(|w| w.saved.get(name)).map(|v| (Scope::World, v))
        } else {
            None
        };
        let Some((scope, value)) = replacement else { return Some(update.clone()) };
        if in_world && writer.is_none() {
            return None;
        }
        Some(PlayerVariable {
            name: name.clone(),
            value: value.value.clone(),
            public: value.public,
            scope: scope as i32,
            persist: false,
            ttl: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_values_read_back_and_expired_or_broken_ones_are_dropped() {
        let s = Saved { value: "{\"a\":1}".into(), public: true, expires: Some(5000) };
        assert_eq!(encode(&s), "5000:1:{\"a\":1}");
        assert_eq!(decode(&encode(&s), 1000), Some(s.clone()));
        assert_eq!(decode(&encode(&s), 5000), None);
        assert_eq!(decode(":0:\"x:y\"", 0).unwrap().value, "\"x:y\"");
        assert_eq!(decode("abc:1:1", 0), None);
        assert_eq!(decode("1:2:1", 0), None);
        let cap = Some(Duration::from_secs(60));
        let short = Some(Duration::from_secs(10));
        assert_eq!(ttl(None, None), None);
        assert_eq!(ttl(Some(10), None), short);
        assert_eq!(ttl(None, cap), cap);
        assert_eq!(ttl(Some(10), cap), short);
        assert_eq!(ttl(Some(3600), cap), cap);
        assert_eq!(ttl(Some(-1), cap), Some(Duration::ZERO));
        assert_eq!(deadline(100, Duration::MAX), (1 << 53) - 1);
        assert_eq!(key("u", "http://r"), "pr_u_|@|_http://r");
        assert_eq!(world_key("u", "acme"), "pw_u_|@|_acme");
    }
}
