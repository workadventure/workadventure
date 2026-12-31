//! Who a player is, as the room sees them.

use std::collections::BTreeMap;

use serde::Serialize;

/// Availability status, by its wire code (the values of the `AvailabilityStatus` enum). The core only needs
/// to know which ones keep a player out of proximity bubbles; the others pass through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Availability(pub i32);

impl Availability {
    pub const UNCHANGED: Self = Self(0);
    pub const ONLINE: Self = Self(1);
    pub const SILENT: Self = Self(2);
    pub const AWAY: Self = Self(3);
    pub const JITSI: Self = Self(4);
    pub const BBB: Self = Self(5);
    pub const DENY_PROXIMITY_MEETING: Self = Self(6);
    pub const SPEAKER: Self = Self(7);
    pub const BUSY: Self = Self(8);
    pub const DO_NOT_DISTURB: Self = Self(9);
    pub const BACK_IN_A_MOMENT: Self = Self(10);
    pub const LIVEKIT: Self = Self(11);
    pub const LISTENER: Self = Self(12);
    pub const SOUND_BLOCKED: Self = Self(13);
    /// Set by the front when it has not seen the user for a while. Not silent: an idle player still joins bubbles.
    pub const IDLE: Self = Self(14);

    /// A silent player never joins a bubble (User.silent in the back).
    pub fn is_silent(self) -> bool {
        matches!(
            self,
            Self::DENY_PROXIMITY_MEETING
                | Self::SILENT
                | Self::JITSI
                | Self::BBB
                | Self::SPEAKER
                | Self::DO_NOT_DISTURB
                | Self::BACK_IN_A_MOMENT
                | Self::LIVEKIT
                | Self::LISTENER
                | Self::SOUND_BLOCKED
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Texture {
    pub id: String,
    pub url: String,
}

pub const AVATAR_VARIABLE: &str = "workadventure.avatar";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvatarTextures(Vec<Texture>);

impl AvatarTextures {
    pub const MAX: usize = 7;

    pub fn new(textures: Vec<Texture>) -> Option<Self> {
        (1..=Self::MAX).contains(&textures.len()).then_some(Self(textures))
    }

    pub fn as_slice(&self) -> &[Texture] {
        &self.0
    }

    pub fn to_vec(&self) -> Vec<Texture> {
        self.0.clone()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.0).expect("textures serialize to JSON")
    }
}

/// What does not change while the player is in the room.
#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub uuid: String,
    pub name: String,
    pub textures: Vec<Texture>,
    pub companion: Option<Texture>,
    pub visit_card_url: Option<String>,
    pub tags: Vec<String>,
    pub is_logged: bool,
    pub can_edit: bool,
    pub ip_address: String,
    /// The browser tab: a new connection from the same tab replaces the old one.
    pub tab_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Say {
    pub message: String,
    /// Speech bubble or thinking cloud, by wire code.
    pub kind: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerVariable {
    pub name: String,
    pub value: String,
    pub public: bool,
    pub persist: bool,
    pub ttl: Option<i32>,
    /// Room or world, by wire code.
    pub scope: i32,
}

/// A change of player details (SetPlayerDetailsMessage). `None` means "unchanged".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetailsChange {
    pub outline_color: Option<u32>,
    pub remove_outline_color: Option<bool>,
    pub show_voice_indicator: Option<bool>,
    pub availability: Availability,
    pub variable: Option<PlayerVariable>,
    pub chat_id: Option<String>,
    pub say: Option<Say>,
}

/// The mutable state of a player that others see.
#[derive(Debug, Clone, Default)]
pub struct Appearance {
    pub availability: Availability,
    pub show_voice_indicator: bool,
    pub outline_color: Option<u32>,
    pub chat_id: Option<String>,
    pub say: Option<Say>,
    /// Public player variables, shown to everyone who sees the player.
    pub variables: VisibleVariables,
}

/// A private room override hides the world value without storing private data in the public view.
/// A player outside a world uses the room for both scopes.
#[derive(Debug, Clone, Default)]
pub struct VisibleVariables {
    room: BTreeMap<String, Option<String>>,
    world: Option<BTreeMap<String, String>>,
}

impl VisibleVariables {
    const WORLD_SCOPE: i32 = 1;

    pub fn new(room: BTreeMap<String, Option<String>>, world: Option<BTreeMap<String, String>>) -> Self {
        Self { room, world }
    }

    pub fn get(&self, name: &str) -> Option<&String> {
        match self.room.get(name) {
            Some(value) => value.as_ref(),
            None => self.world.as_ref()?.get(name),
        }
    }

    pub fn visible(&self) -> impl Iterator<Item = (&String, &String)> {
        let room = self.room.iter().filter_map(|(name, value)| Some((name, value.as_ref()?)));
        let world = self.world.iter().flatten().filter(|(name, _)| !self.room.contains_key(*name));
        room.chain(world)
    }

    pub(crate) fn set_avatar(&mut self, value: String) {
        self.room.insert(AVATAR_VARIABLE.to_owned(), Some(value));
    }

    /// Return whether observers need an update. Only expose the effective public value.
    pub(crate) fn apply(&mut self, update: &mut PlayerVariable, other_scope_expired: bool) -> bool {
        let name = &update.name;
        let was_visible = self.get(name).is_some();
        // Resolve both changes together so an old public fallback is never broadcast in between.
        if other_scope_expired && let Some(world) = &mut self.world {
            if update.scope == Self::WORLD_SCOPE {
                self.room.remove(name);
            } else {
                world.remove(name);
            }
        }
        if update.scope == Self::WORLD_SCOPE
            && let Some(world) = &mut self.world
        {
            if update.public && !update.value.is_empty() {
                world.insert(name.clone(), update.value.clone());
            } else {
                world.remove(name);
            }
            if self.room.contains_key(name) {
                return false;
            }
        } else if update.value.is_empty() {
            self.room.remove(name);
        } else {
            self.room.insert(name.clone(), update.public.then(|| update.value.clone()));
        }
        if !update.public || update.value.is_empty() {
            if let Some(restored) = self.get(name) {
                // Removing a room override reveals the public world variable.
                update.value.clone_from(restored);
                update.scope = Self::WORLD_SCOPE;
            } else if was_visible {
                update.value.clear();
            } else {
                return false;
            }
            update.public = true;
            update.ttl = None;
            update.persist = false;
        }
        true
    }
}
