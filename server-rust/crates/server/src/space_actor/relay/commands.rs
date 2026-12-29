use super::*;
use pb::replica_command::Action;
use wa_core::user::{Availability, AvatarTextures, Texture};

pub(super) fn join(
    key: &str,
    local: &str,
    user: SpaceUser,
    filter: FilterType,
    properties: Vec<String>,
    query_id: i32,
) -> Action {
    let filter = match filter {
        FilterType::AllUsers => 0,
        FilterType::LiveStreamingUsers => 1,
        FilterType::LiveStreamingUsersWithFeedback => 2,
    };
    Action::Join(pb::ReplicaJoin {
        key: key.into(),
        local_name: local.into(),
        user: Some(wire::space_user_to(&user)),
        filter,
        properties,
        query_id,
    })
}

fn textures(items: Vec<pb::CharacterTextureMessage>) -> Vec<Texture> {
    items.into_iter().map(|t| Texture { id: t.id, url: t.url }).collect()
}

pub(super) fn member(user: pb::SpaceUser) -> SpaceUser {
    SpaceUser {
        space_user_id: user.space_user_id,
        name: user.name,
        play_uri: user.play_uri,
        color: user.color,
        textures: textures(user.character_textures),
        is_logged: user.is_logged,
        availability: Availability(user.availability_status),
        room_name: user.room_name,
        visit_card_url: user.visit_card_url,
        tags: user.tags,
        camera_state: user.camera_state,
        microphone_state: user.microphone_state,
        screen_sharing_state: user.screen_sharing_state,
        megaphone_state: user.megaphone_state,
        uuid: user.uuid,
        chat_id: user.chat_id,
        show_voice_indicator: user.show_voice_indicator,
        attendees_state: user.attendees_state,
        cpu_limited: user.cpu_limited,
        camera_held: user.camera_held,
        microphone_held: user.microphone_held,
    }
}

pub(super) fn encode(command: SpaceCmd) -> Action {
    match command {
        SpaceCmd::Watch { .. } => Action::Watch(true),
        SpaceCmd::Unwatch { .. } => Action::Watch(false),
        SpaceCmd::Update { patch, .. } => Action::Patch(pb::ReplicaPatch {
            flags: patch.iter().map(|(field, value)| pb::ReplicaFlag { name: field.path().into(), value }).collect(),
        }),
        SpaceCmd::Details { update, .. } => Action::Details(pb::ReplicaDetails {
            availability: update.availability.0,
            chat_id: update.chat_id,
            show_voice_indicator: update.show_voice_indicator,
            textures: update.textures.map(|t| wire::textures_to(t.as_slice())).unwrap_or_default(),
        }),
        SpaceCmd::Metadata { delta, .. } => Action::Metadata(pb::ReplicaMetadata {
            entries: delta.into_iter().map(|(name, value)| pb::ReplicaEntry { name, value }).collect(),
        }),
        SpaceCmd::Public { event, moderator, .. } => {
            Action::Broadcast(pb::ReplicaPublic { event: Some(event), moderator })
        }
        SpaceCmd::Private { event, receiver, moderator, .. } => {
            Action::Whisper(pb::ReplicaPrivate { event: Some(event), receiver, moderator })
        }
        SpaceCmd::MicrophonePublished { message, .. } => Action::Microphone(message),
        SpaceCmd::Restart { peer, connection_id, .. } => Action::Restart(pb::ReplicaRestart { peer, connection_id }),
        _ => unreachable!("only participant updates cross this boundary"),
    }
}

pub(super) fn decode(id: String, action: Action) -> Option<SpaceCmd> {
    Some(match action {
        Action::Watch(true) => SpaceCmd::Watch { id },
        Action::Watch(false) => SpaceCmd::Unwatch { id },
        Action::Patch(p) => SpaceCmd::Update {
            id,
            patch: ClientPatch::new(
                p.flags.into_iter().filter_map(|flag| Some((ClientField::from_path(&flag.name)?, flag.value))),
            ),
        },
        Action::Details(d) => SpaceCmd::Details {
            id,
            update: DetailsUpdate {
                availability: Availability(d.availability),
                chat_id: d.chat_id,
                show_voice_indicator: d.show_voice_indicator,
                textures: AvatarTextures::new(textures(d.textures)),
            },
        },
        Action::Metadata(m) => {
            SpaceCmd::Metadata { id, delta: m.entries.into_iter().map(|e| (e.name, e.value)).collect() }
        }
        Action::Broadcast(e) => SpaceCmd::Public { id, event: e.event?, moderator: e.moderator },
        Action::Whisper(e) => SpaceCmd::Private { id, receiver: e.receiver, event: e.event?, moderator: e.moderator },
        Action::Microphone(message) => SpaceCmd::MicrophonePublished { id, message },
        Action::Restart(r) => SpaceCmd::Restart { id, peer: r.peer, connection_id: r.connection_id },
        _ => return None,
    })
}
