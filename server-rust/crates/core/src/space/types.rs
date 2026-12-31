use std::collections::BTreeMap;

use super::Comm;
use crate::space_state::SpaceState;
use crate::user::{Availability, AvatarTextures, DetailsChange, Texture};

pub type SpaceUserId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterType {
    AllUsers,
    LiveStreamingUsers,
    LiveStreamingUsersWithFeedback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientField {
    MicrophoneState,
    CameraState,
    ScreenSharingState,
    MegaphoneState,
    AttendeesState,
    CpuLimited,
    CameraHeld,
    MicrophoneHeld,
}

impl ClientField {
    pub const ALL: [Self; 8] = [
        Self::MicrophoneState,
        Self::CameraState,
        Self::ScreenSharingState,
        Self::MegaphoneState,
        Self::AttendeesState,
        Self::CpuLimited,
        Self::CameraHeld,
        Self::MicrophoneHeld,
    ];

    pub const fn path(self) -> &'static str {
        match self {
            Self::MicrophoneState => "microphoneState",
            Self::CameraState => "cameraState",
            Self::ScreenSharingState => "screenSharingState",
            Self::MegaphoneState => "megaphoneState",
            Self::AttendeesState => "attendeesState",
            Self::CpuLimited => "cpuLimited",
            Self::CameraHeld => "cameraHeld",
            Self::MicrophoneHeld => "microphoneHeld",
        }
    }

    pub fn from_path(path: &str) -> Option<Self> {
        match path {
            "microphoneState" => Some(Self::MicrophoneState),
            "cameraState" => Some(Self::CameraState),
            "screenSharingState" => Some(Self::ScreenSharingState),
            "megaphoneState" => Some(Self::MegaphoneState),
            "attendeesState" => Some(Self::AttendeesState),
            "cpuLimited" => Some(Self::CpuLimited),
            "cameraHeld" => Some(Self::CameraHeld),
            "microphoneHeld" => Some(Self::MicrophoneHeld),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpaceUserField {
    Availability,
    ChatId,
    ShowVoiceIndicator,
    CharacterTextures,
    Client(ClientField),
}

impl SpaceUserField {
    pub const ALL: [Self; 12] = [
        Self::Availability,
        Self::ChatId,
        Self::ShowVoiceIndicator,
        Self::CharacterTextures,
        Self::Client(ClientField::MicrophoneState),
        Self::Client(ClientField::CameraState),
        Self::Client(ClientField::ScreenSharingState),
        Self::Client(ClientField::MegaphoneState),
        Self::Client(ClientField::AttendeesState),
        Self::Client(ClientField::CpuLimited),
        Self::Client(ClientField::CameraHeld),
        Self::Client(ClientField::MicrophoneHeld),
    ];

    pub const fn path(self) -> &'static str {
        match self {
            Self::Availability => "availabilityStatus",
            Self::ChatId => "chatID",
            Self::ShowVoiceIndicator => "showVoiceIndicator",
            Self::CharacterTextures => "characterTextures",
            Self::Client(field) => field.path(),
        }
    }

    pub fn from_path(path: &str) -> Option<Self> {
        match path {
            "availabilityStatus" => Some(Self::Availability),
            "chatID" => Some(Self::ChatId),
            "showVoiceIndicator" => Some(Self::ShowVoiceIndicator),
            "characterTextures" => Some(Self::CharacterTextures),
            _ => ClientField::from_path(path).map(Self::Client),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientPatch(Vec<(ClientField, bool)>);

impl ClientPatch {
    pub fn new(entries: impl IntoIterator<Item = (ClientField, bool)>) -> Self {
        let mut fields: Vec<(ClientField, bool)> = Vec::new();
        for (field, value) in entries {
            if let Some((_, current)) = fields.iter_mut().find(|(existing, _)| *existing == field) {
                *current = value;
            } else {
                fields.push((field, value));
            }
        }
        Self(fields)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (ClientField, bool)> + '_ {
        self.0.iter().copied()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetailsUpdate {
    pub availability: Availability,
    pub chat_id: Option<String>,
    pub show_voice_indicator: Option<bool>,
    pub textures: Option<AvatarTextures>,
}

impl From<&DetailsChange> for DetailsUpdate {
    fn from(change: &DetailsChange) -> Self {
        Self {
            availability: change.availability,
            chat_id: change.chat_id.clone(),
            show_voice_indicator: change.show_voice_indicator,
            textures: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpaceUser {
    pub space_user_id: SpaceUserId,
    pub name: String,
    pub play_uri: String,
    pub color: String,
    pub textures: Vec<Texture>,
    pub is_logged: bool,
    pub availability: Availability,
    pub room_name: Option<String>,
    pub visit_card_url: Option<String>,
    pub tags: Vec<String>,
    pub camera_state: bool,
    pub microphone_state: bool,
    pub screen_sharing_state: bool,
    pub megaphone_state: bool,
    pub uuid: String,
    pub chat_id: Option<String>,
    pub show_voice_indicator: bool,
    pub attendees_state: bool,
    pub cpu_limited: bool,
    /// The camera and the microphone the user wants on but their status holds off (away mode, busy...).
    pub camera_held: bool,
    pub microphone_held: bool,
}

impl SpaceUser {
    /// Applies client-writable fields from a typed patch and returns their update paths.
    pub fn apply_client_update(&mut self, patch: &ClientPatch) -> Vec<SpaceUserField> {
        let mut applied = Vec::new();
        for (field, value) in patch.iter() {
            match field {
                ClientField::MicrophoneState => self.microphone_state = value,
                ClientField::CameraState => self.camera_state = value,
                ClientField::ScreenSharingState => self.screen_sharing_state = value,
                ClientField::MegaphoneState => self.megaphone_state = value,
                ClientField::AttendeesState => self.attendees_state = value,
                ClientField::CpuLimited => self.cpu_limited = value,
                ClientField::CameraHeld => self.camera_held = value,
                ClientField::MicrophoneHeld => self.microphone_held = value,
            }
            applied.push(SpaceUserField::Client(field));
        }
        applied
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinError {
    AlreadyMember,
    FilterMismatch,
}

#[derive(Debug)]
pub enum SpaceEvent<'a> {
    UserAdded(&'a SpaceUser),
    UserUpdated(&'a SpaceUser, &'a [SpaceUserField]),
    UserRemoved(&'a str),
    /// Every member the new watcher sees.
    InitUsers(Vec<&'a SpaceUser>, &'a BTreeMap<String, String>),
    /// The whole state, to a new member.
    StateReplace(&'a SpaceState),
    /// The state changed: the adapter sends the difference.
    StatePatch {
        before: &'a SpaceState,
        after: &'a SpaceState,
    },
    /// A delta of metadata, values as raw JSON.
    Metadata(&'a [(String, String)]),
    /// switchMessage: the recipient (`user`) now uses this strategy.
    Switch(&'a SpaceUser, Comm),
    /// finalizeSwitchMessage: the recipient drops what it kept of the previous strategy.
    FinalizeSwitch(&'a SpaceUser, Comm),
    /// livekitInvitationMessage: the adapter makes the recipient's token.
    LivekitInvite(&'a SpaceUser),
    LivekitDisconnect(&'a SpaceUser),
    /// The LiveKit room of the space must exist (true) or may go (false).
    LivekitRoom(bool),
    /// The adapter stops this egress (a recording the server ends: its recorder left, or the last publisher).
    StopEgress(&'a str),
    /// recordingUnexpectedlyStoppedMessage, to the recorder.
    RecordingUnexpectedlyStopped(&'a SpaceUser),
    WebRtcStart {
        sender: &'a SpaceUser,
        initiator: bool,
        connection_id: &'a str,
    },
    WebRtcDisconnect(&'a SpaceUser),
}

pub trait SpaceSink {
    fn emit(&mut self, recipients: &[&str], event: SpaceEvent<'_>);
}

pub(super) fn emit(sink: &mut impl SpaceSink, to: &[&str], event: SpaceEvent<'_>) {
    if !to.is_empty() {
        sink.emit(to, event);
    }
}
