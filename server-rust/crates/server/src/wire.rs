//! Wire encoding: frames, batches, envelopes, and the translation between core types and protobuf.
//!
//! A message for many recipients is encoded once. A batch is built by concatenating pre-encoded payload
//! entries, and the nonce envelope by prefixing a few bytes: per recipient, only memcpy is left.

use bytes::{BufMut, Bytes, BytesMut};
use prost::Message;
use prost::encoding::{WireType, encode_key, encode_varint, encoded_len_varint};
use wa_core::geometry::{Direction, Position, Viewport};
use wa_core::room::{Group, User};
use wa_core::space::{ClientField, ClientPatch, SpaceUser, SpaceUserField};
use wa_core::space_state::{ScreenAnnotationElement, ScreenAnnotationPoint, StateQuery};
use wa_core::user::{Availability, DetailsChange, PlayerVariable, Say, Texture};
use wa_proto::messages as pb;

use crate::outbox::{Frame, Sub, SubCue};

// ------------------------------------------------------------------ frames

/// Writes a `BatchMessage.payload` entry: field 2's tag, length, and `SubMessage` body.
pub(crate) fn sub_entry(message: pb::sub_message::Message) -> Sub {
    let (kind, cue) = sub_metadata(&message);
    let sub = pb::SubMessage { message: Some(message) };
    let len = sub.encoded_len();
    let mut buf = BytesMut::with_capacity(1 + encoded_len_varint(len as u64) + len);
    encode_key(2, WireType::LengthDelimited, &mut buf);
    encode_varint(len as u64, &mut buf);
    sub.encode_raw(&mut buf);
    Sub::new(buf.freeze(), kind, cue)
}

pub fn sub(message: pb::sub_message::Message) -> Frame {
    Frame::Sub(sub_entry(message))
}

pub(crate) fn sub_metadata(message: &pb::sub_message::Message) -> (&'static str, SubCue) {
    use pb::sub_message::Message as M;
    match message {
        M::UserMovedMessage(m) => (
            "userMovedMessage",
            if m.position.as_ref().is_some_and(|position| !position.moving) { SubCue::Urgent } else { SubCue::Plain },
        ),
        M::GroupUpdateMessage(m) => ("groupUpdateMessage", SubCue::GroupUpdate(m.group_id)),
        M::GroupDeleteMessage(m) => ("groupDeleteMessage", SubCue::GroupBoundary(m.group_id)),
        M::UserJoinedMessage(_) => ("userJoinedMessage", SubCue::Plain),
        M::UserLeftMessage(_) => ("userLeftMessage", SubCue::Urgent),
        M::ItemEventMessage(_) => ("itemEventMessage", SubCue::Plain),
        M::EmoteEventMessage(_) => ("emoteEventMessage", SubCue::Plain),
        M::VariableMessage(_) => ("variableMessage", SubCue::Plain),
        M::ErrorMessage(_) => ("errorMessage", SubCue::Plain),
        M::PlayerDetailsUpdatedMessage(_) => ("playerDetailsUpdatedMessage", SubCue::Plain),
        M::PingMessage(_) => ("pingMessage", SubCue::Plain),
        M::EditMapCommandMessage(_) => ("editMapCommandMessage", SubCue::Plain),
        M::AddSpaceUserMessage(_) => ("addSpaceUserMessage", SubCue::Plain),
        M::UpdateSpaceUserMessage(_) => ("updateSpaceUserMessage", SubCue::Plain),
        M::RemoveSpaceUserMessage(_) => ("removeSpaceUserMessage", SubCue::Plain),
        M::ReceivedEventMessage(_) => ("receivedEventMessage", SubCue::Plain),
        M::UpdateSpaceMetadataMessage(_) => ("updateSpaceMetadataMessage", SubCue::Plain),
        M::GroupUsersUpdateMessage(m) => ("groupUsersUpdateMessage", SubCue::GroupBoundary(m.group_id)),
        M::KickOffMessage(_) => ("kickOffMessage", SubCue::Plain),
        M::PublicEvent(_) => ("publicEvent", SubCue::Plain),
        M::PrivateEvent(_) => ("privateEvent", SubCue::Plain),
        M::SpaceDestroyedMessage(_) => ("spaceDestroyedMessage", SubCue::Plain),
        M::InitSpaceUsersMessage(_) => ("initSpaceUsersMessage", SubCue::Plain),
        M::AreaPropertyVariableMessage(_) => ("areaPropertyVariableMessage", SubCue::Plain),
        M::DuplicateUserConnectedMessage(_) => ("duplicateUserConnectedMessage", SubCue::Plain),
        M::EntityMessage(_) => ("entityMessage", SubCue::Plain),
        M::SpaceStatePatchMessage(_) => ("spaceStatePatchMessage", SubCue::Plain),
    }
}

/// A top-level `ServerToClientMessage`.
pub fn direct(message: pb::server_to_client_message::Message) -> Frame {
    let join = matches!(message, pb::server_to_client_message::Message::RoomJoinedMessage(_));
    let bytes = pb::ServerToClientMessage { message: Some(message) }.encode_to_vec().into();
    if join { Frame::RoomSnapshot(bytes) } else { Frame::Direct(bytes) }
}

pub fn answer(id: i32, answer: pb::answer_message::Answer) -> Frame {
    direct(pb::server_to_client_message::Message::AnswerMessage(pb::AnswerMessage { id, answer: Some(answer) }))
}

pub fn answer_error(id: i32, message: impl Into<String>) -> Frame {
    answer(id, pb::answer_message::Answer::Error(pb::ErrorMessage { message: message.into() }))
}

/// `PusherToFrontWebSocketMessage{nonce, message: ServerToClientMessage{batchMessage{event: "", payload}}}` from
/// pre-encoded payload entries, written straight into the frame: the entries are copied once per recipient.
pub fn batch_envelope(nonce: u32, entries: &[Sub]) -> Bytes {
    let batch_len: usize = entries.iter().map(|entry| entry.bytes.len()).sum();
    let body_len = 1 + encoded_len_varint(batch_len as u64) + batch_len;
    let mut buf = BytesMut::with_capacity(body_len + 12);
    encode_key(1, WireType::Varint, &mut buf);
    encode_varint(u64::from(nonce), &mut buf);
    encode_key(2, WireType::LengthDelimited, &mut buf);
    encode_varint(body_len as u64, &mut buf);
    encode_key(1, WireType::LengthDelimited, &mut buf);
    encode_varint(batch_len as u64, &mut buf);
    for entry in entries {
        buf.put_slice(&entry.bytes);
    }
    buf.freeze()
}

/// `PusherToFrontWebSocketMessage{nonce, message}` around an encoded `ServerToClientMessage`.
pub fn envelope(nonce: u32, server_to_client: &[u8]) -> Bytes {
    let mut buf = BytesMut::with_capacity(server_to_client.len() + 12);
    encode_key(1, WireType::Varint, &mut buf);
    encode_varint(u64::from(nonce), &mut buf);
    encode_key(2, WireType::LengthDelimited, &mut buf);
    encode_varint(server_to_client.len() as u64, &mut buf);
    buf.put_slice(server_to_client);
    buf.freeze()
}

pub fn ping_entry() -> Sub {
    sub_entry(pb::sub_message::Message::PingMessage(pb::PingMessage {}))
}

// ------------------------------------------------------------------ core <-> protobuf

pub fn position_from(p: &pb::PositionMessage) -> Position {
    use pb::position_message::Direction as D;
    Position {
        x: p.x,
        y: p.y,
        direction: match D::try_from(p.direction).unwrap_or(D::Down) {
            D::Up => Direction::Up,
            D::Right => Direction::Right,
            D::Down => Direction::Down,
            D::Left => Direction::Left,
        },
        moving: p.moving,
    }
}

pub fn position_to(p: &Position) -> pb::PositionMessage {
    use pb::position_message::Direction as D;
    pb::PositionMessage {
        x: p.x,
        y: p.y,
        direction: match p.direction {
            Direction::Up => D::Up,
            Direction::Right => D::Right,
            Direction::Down => D::Down,
            Direction::Left => D::Left,
        } as i32,
        moving: p.moving,
    }
}

pub fn viewport_from(v: &pb::ViewportMessage) -> Viewport {
    Viewport { left: v.left, top: v.top, right: v.right, bottom: v.bottom }
}

pub fn textures_to(textures: &[Texture]) -> Vec<pb::CharacterTextureMessage> {
    textures.iter().map(|t| pb::CharacterTextureMessage { url: t.url.clone(), id: t.id.clone() }).collect()
}

fn say_to(s: &Say) -> pb::SayMessage {
    pb::SayMessage { message: s.message.clone(), r#type: s.kind }
}

pub fn user_joined(u: &User) -> pb::sub_message::Message {
    pb::sub_message::Message::UserJoinedMessage(pb::UserJoinedMessage {
        user_id: u.id,
        name: u.profile.name.clone(),
        character_textures: textures_to(&u.profile.textures),
        position: Some(position_to(&u.position)),
        companion_texture: u
            .profile
            .companion
            .as_ref()
            .map(|c| pb::CompanionTextureMessage { url: c.url.clone(), id: c.id.clone() }),
        visit_card_url: u.profile.visit_card_url.clone().unwrap_or_default(),
        user_uuid: u.profile.uuid.clone(),
        outline_color: u.appearance.outline_color.unwrap_or(0),
        has_outline: u.appearance.outline_color.is_some(),
        availability_status: u.appearance.availability.0,
        variables: u.appearance.variables.visible().map(|(k, v)| (k.clone(), v.clone())).collect(),
        chat_id: u.appearance.chat_id.clone(),
        say_message: u.appearance.say.as_ref().map(say_to),
    })
}

pub fn user_moved(u: &User) -> pb::sub_message::Message {
    pb::sub_message::Message::UserMovedMessage(pb::UserMovedMessage {
        user_id: u.id,
        position: Some(position_to(&u.position)),
    })
}

pub fn group_update(g: &Group) -> pb::sub_message::Message {
    pb::sub_message::Message::GroupUpdateMessage(pb::GroupUpdateMessage {
        group_id: g.id,
        position: Some(pb::PointMessage { x: g.x.floor() as i32, y: g.y.floor() as i32 }),
        group_size: Some(g.users.len() as u32),
        locked: Some(g.locked),
        user_ids: g.users.clone(),
    })
}

pub fn details_from(d: &pb::SetPlayerDetailsMessage) -> DetailsChange {
    DetailsChange {
        outline_color: d.outline_color,
        remove_outline_color: d.remove_outline_color,
        show_voice_indicator: d.show_voice_indicator,
        availability: Availability(d.availability_status),
        variable: d.set_variable.as_ref().map(|v| PlayerVariable {
            name: v.name.clone(),
            value: v.value.clone(),
            public: v.public,
            persist: v.persist,
            ttl: v.ttl,
            scope: v.scope,
        }),
        chat_id: d.chat_id.clone(),
        say: d.say_message.as_ref().map(|s| Say { message: s.message.clone(), kind: s.r#type }),
    }
}

pub fn details_to(d: &DetailsChange) -> pb::SetPlayerDetailsMessage {
    pb::SetPlayerDetailsMessage {
        outline_color: d.outline_color,
        remove_outline_color: d.remove_outline_color,
        show_voice_indicator: d.show_voice_indicator,
        availability_status: d.availability.0,
        set_variable: d.variable.as_ref().map(|v| pb::SetPlayerVariableMessage {
            name: v.name.clone(),
            value: v.value.clone(),
            public: v.public,
            persist: v.persist,
            ttl: v.ttl,
            scope: v.scope,
        }),
        chat_id: d.chat_id.clone(),
        say_message: d.say.as_ref().map(say_to),
    }
}

pub fn space_user_to(u: &SpaceUser) -> pb::SpaceUser {
    pb::SpaceUser {
        space_user_id: u.space_user_id.clone(),
        name: u.name.clone(),
        play_uri: u.play_uri.clone(),
        color: u.color.clone(),
        character_textures: textures_to(&u.textures),
        is_logged: u.is_logged,
        availability_status: u.availability.0,
        room_name: u.room_name.clone(),
        visit_card_url: u.visit_card_url.clone(),
        tags: u.tags.clone(),
        camera_state: u.camera_state,
        microphone_state: u.microphone_state,
        screen_sharing_state: u.screen_sharing_state,
        megaphone_state: u.megaphone_state,
        jitsi_participant_id: None,
        uuid: u.uuid.clone(),
        chat_id: u.chat_id.clone(),
        show_voice_indicator: u.show_voice_indicator,
        attendees_state: u.attendees_state,
        cpu_limited: u.cpu_limited,
        camera_held: u.camera_held,
        microphone_held: u.microphone_held,
    }
}

pub fn client_update_from(user: &pb::SpaceUser, paths: &[String]) -> (ClientPatch, Vec<String>) {
    let mut fields = Vec::new();
    let mut rejected = Vec::new();
    for path in paths {
        let Some(field) = ClientField::from_path(path) else {
            rejected.push(path.clone());
            continue;
        };
        let value = match field {
            ClientField::MicrophoneState => user.microphone_state,
            ClientField::CameraState => user.camera_state,
            ClientField::ScreenSharingState => user.screen_sharing_state,
            ClientField::MegaphoneState => user.megaphone_state,
            ClientField::AttendeesState => user.attendees_state,
            ClientField::CpuLimited => user.cpu_limited,
            ClientField::CameraHeld => user.camera_held,
            ClientField::MicrophoneHeld => user.microphone_held,
        };
        fields.push((field, value));
    }
    (ClientPatch::new(fields), rejected)
}

pub fn space_user_update(
    space_name: String,
    user: &SpaceUser,
    fields: &[SpaceUserField],
) -> pb::UpdateSpaceUserPusherToFrontMessage {
    let mut masked = pb::SpaceUser { space_user_id: user.space_user_id.clone(), ..Default::default() };
    for field in fields {
        match field {
            SpaceUserField::Availability => masked.availability_status = user.availability.0,
            SpaceUserField::ChatId => masked.chat_id.clone_from(&user.chat_id),
            SpaceUserField::ShowVoiceIndicator => masked.show_voice_indicator = user.show_voice_indicator,
            SpaceUserField::CharacterTextures => masked.character_textures = textures_to(&user.textures),
            SpaceUserField::Client(ClientField::MicrophoneState) => masked.microphone_state = user.microphone_state,
            SpaceUserField::Client(ClientField::CameraState) => masked.camera_state = user.camera_state,
            SpaceUserField::Client(ClientField::ScreenSharingState) => {
                masked.screen_sharing_state = user.screen_sharing_state;
            }
            SpaceUserField::Client(ClientField::MegaphoneState) => masked.megaphone_state = user.megaphone_state,
            SpaceUserField::Client(ClientField::AttendeesState) => masked.attendees_state = user.attendees_state,
            SpaceUserField::Client(ClientField::CpuLimited) => masked.cpu_limited = user.cpu_limited,
            SpaceUserField::Client(ClientField::CameraHeld) => masked.camera_held = user.camera_held,
            SpaceUserField::Client(ClientField::MicrophoneHeld) => masked.microphone_held = user.microphone_held,
        }
    }
    pb::UpdateSpaceUserPusherToFrontMessage {
        space_name,
        user: Some(masked),
        update_mask: Some(prost_types::FieldMask {
            paths: fields.iter().map(|field| field.path().to_owned()).collect(),
        }),
    }
}

/// `Color.getColorByString` of shared-utils: a 32-bit string hash turned into #rrggbb.
pub fn color_of(name: &str) -> String {
    let mut hash: i32 = 0;
    for c in name.encode_utf16() {
        hash = i32::from(c).wrapping_add(hash.wrapping_shl(5)).wrapping_sub(hash);
    }
    let mut color = String::from("#");
    for i in 0..3 {
        let value = (hash >> (i * 8)) & 0xff;
        color.push_str(&format!("{value:02x}"));
    }
    color
}

/// ts-proto unwraps a Value with no kind as undefined. JSON.stringify omits it
/// from objects but preserves its position as null in arrays.
pub(crate) fn defined_json(v: &prost_types::Value) -> Option<serde_json::Value> {
    v.kind.as_ref().map(|_| json_from(v))
}

/// google.protobuf.Value as JSON. Whole numbers come out as integers, as JSON.stringify writes them.
pub fn json_from(v: &prost_types::Value) -> serde_json::Value {
    use prost_types::value::Kind;
    use serde_json::Value as J;
    match &v.kind {
        None | Some(Kind::NullValue(_)) => J::Null,
        Some(Kind::BoolValue(b)) => J::Bool(*b),
        Some(Kind::StringValue(s)) => J::String(s.clone()),
        Some(Kind::NumberValue(n)) if n.fract() == 0.0 && n.abs() < 9e15 => J::from(*n as i64),
        Some(Kind::NumberValue(n)) => serde_json::Number::from_f64(*n).map_or(J::Null, J::Number),
        Some(Kind::ListValue(l)) => J::Array(l.values.iter().map(json_from).collect()),
        Some(Kind::StructValue(s)) => {
            J::Object(s.fields.iter().filter_map(|(k, v)| defined_json(v).map(|value| (k.clone(), value))).collect())
        }
    }
}

/// The editor commands that change the WAM; None for those that change files (uploads, custom entities).
/// The other way: JSON to a protobuf Value.
pub fn json_to(v: &serde_json::Value) -> prost_types::Value {
    use prost_types::value::Kind;
    use serde_json::Value as J;
    let kind = match v {
        J::Null => Kind::NullValue(0),
        J::Bool(b) => Kind::BoolValue(*b),
        J::Number(n) => Kind::NumberValue(n.as_f64().unwrap_or(0.0)),
        J::String(s) => Kind::StringValue(s.clone()),
        J::Array(a) => Kind::ListValue(prost_types::ListValue { values: a.iter().map(json_to).collect() }),
        J::Object(o) => {
            Kind::StructValue(prost_types::Struct { fields: o.iter().map(|(k, v)| (k.clone(), json_to(v))).collect() })
        }
    };
    prost_types::Value { kind: Some(kind) }
}

pub fn edit_from(m: &pb::edit_map_message::Message) -> Option<wa_core::wam::Edit> {
    use pb::edit_map_message::Message as M;
    use serde_json::{Map, Value};
    use wa_core::wam::Edit;
    let properties = |p: &[prost_types::Value]| Value::Array(p.iter().map(json_from).collect());
    Some(match m {
        M::CreateAreaMessage(a) => {
            let mut area = Map::new();
            area.insert("id".into(), a.id.clone().into());
            area.insert("x".into(), a.x.into());
            area.insert("y".into(), a.y.into());
            area.insert("width".into(), a.width.into());
            area.insert("height".into(), a.height.into());
            area.insert("name".into(), a.name.clone().into());
            area.insert("properties".into(), properties(&a.properties));
            Edit::CreateArea(area)
        }
        M::ModifyAreaMessage(a) => {
            let mut fields = Map::new();
            if let Some(v) = &a.name {
                fields.insert("name".into(), v.clone().into());
            }
            for (k, v) in [("x", a.x), ("y", a.y)] {
                if let Some(v) = v {
                    fields.insert(k.into(), v.into());
                }
            }
            for (k, v) in [("width", a.width), ("height", a.height)] {
                if let Some(v) = v {
                    fields.insert(k.into(), v.into());
                }
            }
            Edit::ModifyArea {
                id: a.id.clone(),
                fields,
                properties: (a.modify_properties == Some(true)).then(|| a.properties.iter().map(json_from).collect()),
            }
        }
        M::DeleteAreaMessage(a) => Edit::DeleteArea(a.id.clone()),
        M::CreateEntityMessage(e) => {
            let mut entity = Map::new();
            entity.insert(
                "prefabRef".into(),
                serde_json::json!({"id": e.prefab_id, "collectionName": e.collection_name}),
            );
            entity.insert("x".into(), e.x.into());
            entity.insert("y".into(), e.y.into());
            entity.insert("properties".into(), properties(&e.properties));
            if let Some(name) = &e.name {
                entity.insert("name".into(), name.clone().into());
            }
            Edit::CreateEntity { id: e.id.clone(), entity }
        }
        M::ModifyEntityMessage(e) => {
            let mut fields = Map::new();
            fields.insert("x".into(), e.x.into());
            fields.insert("y".into(), e.y.into());
            if let Some(name) = &e.name {
                fields.insert("name".into(), name.clone().into());
            }
            Edit::ModifyEntity {
                id: e.id.clone(),
                fields,
                properties: (e.modify_properties == Some(true)).then(|| e.properties.iter().map(json_from).collect()),
            }
        }
        M::DeleteEntityMessage(e) => Edit::DeleteEntity(e.id.clone()),
        M::DeleteCustomEntityMessage(e) => Edit::DeleteCustomEntity(e.id.clone()),
        M::ModifiyWamMetadataMessage(m) => {
            let mut fields = Map::new();
            fields.insert("name".into(), m.name.clone().into());
            for (k, v) in [("description", &m.description), ("thumbnail", &m.thumbnail), ("copyright", &m.copyright)] {
                fields.insert(k.into(), v.clone().map_or(Value::Null, Value::String));
            }
            let tags = m.tags.as_deref().filter(|t| !t.is_empty()).map(|t| t.split(',').map(str::to_owned).collect());
            Edit::Metadata { fields, tags: tags.unwrap_or_default() }
        }
        M::UpdateWamSettingsMessage(s) => {
            use pb::update_wam_settings_message::Message as S;
            match s.message.as_ref()? {
                S::UpdateMegaphoneSettingMessage(m) => {
                    Edit::Settings { key: "megaphone", value: m.settings.as_ref().and_then(defined_json) }
                }
                S::UpdateRecordingSettingMessage(m) => {
                    Edit::Settings { key: "recording", value: m.settings.as_ref().and_then(defined_json) }
                }
            }
        }
        _ => return None,
    })
}

/// The protobuf query, in core terms. Recording needs a configured recorder, which this server does not have:
/// the pusher refuses it before the back (canRecord).
pub(crate) fn state_query(query: Option<pb::space_state_query::Query>) -> Result<StateQuery, &'static str> {
    use pb::space_state_query::Query as Q;
    Ok(match query.ok_or("SpaceStateQuery has no query")? {
        Q::RaiseHand(q) => StateQuery::RaiseHand(q.raised),
        Q::LowerHand(q) => StateQuery::LowerHand(q.target_space_user_id),
        Q::GiveFloor(q) => StateQuery::GiveFloor(q.target_space_user_id),
        Q::RevokeFloor(q) => StateQuery::RevokeFloor(q.target_space_user_id),
        Q::StartRecording(_) | Q::StopRecording(_) => return Err("You are not allowed to record"),
        Q::CreatePoll(q) => StateQuery::CreatePoll {
            question: q.question,
            kind: q.kind,
            answers: q.answers,
            max_selections: q.max_selections,
        },
        Q::VotePoll(q) => StateQuery::VotePoll { poll_id: q.poll_id, answer_ids: q.answer_ids },
        Q::ClosePoll(q) => StateQuery::ClosePoll { poll_id: q.poll_id, closing_message: q.closing_message },
        Q::DeletePoll(q) => StateQuery::DeletePoll(q.poll_id),
        Q::AskQuestion(q) => StateQuery::AskQuestion(q.body),
        Q::UpvoteQuestion(q) => StateQuery::UpvoteQuestion { question_id: q.question_id, upvoted: q.upvoted },
        Q::AnswerQuestion(q) => StateQuery::AnswerQuestion(q.question_id),
        Q::DeleteQuestion(q) => StateQuery::DeleteQuestion(q.question_id),
        Q::SetKind(q) => StateQuery::SetKind(q.kind),
        Q::SetScreenAnnotationOthersAllowed(q) => StateQuery::SetScreenAnnotationOthersAllowed(q.allowed),
        Q::UpsertScreenAnnotation(q) => {
            let element = q.element.ok_or("Missing annotation element")?;
            StateQuery::UpsertScreenAnnotation {
                target_user_id: q.target_user_id,
                element: ScreenAnnotationElement {
                    id: element.id,
                    tool: element.tool,
                    color: element.color,
                    width: element.width,
                    points: element.points.into_iter().map(|p| ScreenAnnotationPoint { x: p.x, y: p.y }).collect(),
                },
            }
        }
        Q::RemoveScreenAnnotation(q) => {
            StateQuery::RemoveScreenAnnotation { target_user_id: q.target_user_id, element_id: q.element_id }
        }
        Q::ClearScreenAnnotations(_) => StateQuery::ClearScreenAnnotations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_missing_or_undefined_settings_clear_the_block() {
        use pb::update_wam_settings_message::Message as Setting;
        use wa_core::wam::Edit;

        for settings in [None, Some(prost_types::Value::default()), Some(json_to(&serde_json::Value::Null))] {
            let expected = settings.as_ref().and_then(|v| v.kind.as_ref()).map(|_| serde_json::Value::Null);
            for message in [
                Setting::UpdateMegaphoneSettingMessage(pb::UpdateMegaphoneSettingMessage {
                    settings: settings.clone(),
                }),
                Setting::UpdateRecordingSettingMessage(pb::UpdateRecordingSettingMessage {
                    settings: settings.clone(),
                }),
            ] {
                let edit = pb::edit_map_message::Message::UpdateWamSettingsMessage(pb::UpdateWamSettingsMessage {
                    message: Some(message),
                });
                assert!(matches!(edit_from(&edit), Some(Edit::Settings { value, .. }) if value == expected));
            }
        }
    }

    #[test]
    fn a_hand_built_batch_decodes_like_a_prost_one() {
        let entries: Vec<Sub> = [1, 2]
            .into_iter()
            .map(|id| sub_entry(pb::sub_message::Message::UserLeftMessage(pb::UserLeftMessage { user_id: id })))
            .collect();
        let frame = batch_envelope(7, &entries);
        let decoded = pb::PusherToFrontWebSocketMessage::decode(frame).unwrap();
        assert_eq!(decoded.nonce, 7);
        let Some(pb::server_to_client_message::Message::BatchMessage(batch)) = decoded.message.unwrap().message else {
            panic!("not a batch")
        };
        assert_eq!(batch.event, "");
        assert_eq!(batch.payload.len(), 2);
        assert_eq!(
            batch.payload[1].message,
            Some(pb::sub_message::Message::UserLeftMessage(pb::UserLeftMessage { user_id: 2 }))
        );
    }

    #[test]
    fn sub_metadata_marks_urgent_moves_and_group_state_boundaries() {
        let moving = sub_entry(pb::sub_message::Message::UserMovedMessage(pb::UserMovedMessage {
            user_id: 1,
            position: Some(pb::PositionMessage { moving: true, ..Default::default() }),
        }));
        assert_eq!(moving.kind, "userMovedMessage");
        assert_eq!(moving.cue, SubCue::Plain);

        let stopped = sub_entry(pb::sub_message::Message::UserMovedMessage(pb::UserMovedMessage {
            user_id: 1,
            position: Some(pb::PositionMessage { moving: false, ..Default::default() }),
        }));
        assert_eq!(stopped.kind, "userMovedMessage");
        assert_eq!(stopped.cue, SubCue::Urgent);

        let left = sub_entry(pb::sub_message::Message::UserLeftMessage(pb::UserLeftMessage { user_id: 1 }));
        assert_eq!(left.cue, SubCue::Urgent);

        let update = sub_entry(pb::sub_message::Message::GroupUpdateMessage(pb::GroupUpdateMessage {
            group_id: 42,
            ..Default::default()
        }));
        assert_eq!(update.kind, "groupUpdateMessage");
        assert_eq!(update.cue, SubCue::GroupUpdate(42));

        let deleted = sub_entry(pb::sub_message::Message::GroupDeleteMessage(pb::GroupDeleteMessage { group_id: 42 }));
        let members = sub_entry(pb::sub_message::Message::GroupUsersUpdateMessage(pb::GroupUsersUpdateMessage {
            group_id: 42,
            user_ids: Vec::new(),
        }));
        assert_eq!(deleted.cue, SubCue::GroupBoundary(42));
        assert_eq!(members.cue, SubCue::GroupBoundary(42));
    }

    #[test]
    fn space_user_update_projects_only_masked_fields_and_always_keeps_the_id() {
        let user = SpaceUser {
            space_user_id: "room_7".into(),
            name: "Alice".into(),
            play_uri: "https://play/room".into(),
            color: "#123456".into(),
            textures: vec![Texture { id: "hat".into(), url: "/hat.png".into() }],
            is_logged: true,
            availability: Availability::ONLINE,
            room_name: Some("room".into()),
            visit_card_url: Some("/card".into()),
            tags: vec!["admin".into()],
            camera_state: true,
            microphone_state: true,
            screen_sharing_state: true,
            megaphone_state: true,
            uuid: "uuid".into(),
            chat_id: Some("chat".into()),
            show_voice_indicator: true,
            attendees_state: true,
            cpu_limited: true,
            camera_held: true,
            microphone_held: true,
        };

        for field in SpaceUserField::ALL {
            let update = space_user_update("meeting".into(), &user, &[field]);
            assert_eq!(update.space_name, "meeting");
            assert_eq!(update.update_mask.unwrap().paths, [field.path()]);
            let actual = update.user.unwrap();
            let mut expected = pb::SpaceUser { space_user_id: user.space_user_id.clone(), ..Default::default() };
            match field {
                SpaceUserField::Availability => expected.availability_status = user.availability.0,
                SpaceUserField::ChatId => expected.chat_id.clone_from(&user.chat_id),
                SpaceUserField::ShowVoiceIndicator => expected.show_voice_indicator = user.show_voice_indicator,
                SpaceUserField::CharacterTextures => expected.character_textures = textures_to(&user.textures),
                SpaceUserField::Client(ClientField::MicrophoneState) => {
                    expected.microphone_state = user.microphone_state
                }
                SpaceUserField::Client(ClientField::CameraState) => expected.camera_state = user.camera_state,
                SpaceUserField::Client(ClientField::ScreenSharingState) => {
                    expected.screen_sharing_state = user.screen_sharing_state;
                }
                SpaceUserField::Client(ClientField::MegaphoneState) => expected.megaphone_state = user.megaphone_state,
                SpaceUserField::Client(ClientField::AttendeesState) => expected.attendees_state = user.attendees_state,
                SpaceUserField::Client(ClientField::CpuLimited) => expected.cpu_limited = user.cpu_limited,
                SpaceUserField::Client(ClientField::CameraHeld) => expected.camera_held = user.camera_held,
                SpaceUserField::Client(ClientField::MicrophoneHeld) => expected.microphone_held = user.microphone_held,
            }
            assert_eq!(actual, expected, "only {} should be projected", field.path());
        }

        let empty = space_user_update("meeting".into(), &user, &[]);
        assert_eq!(empty.update_mask.unwrap().paths, Vec::<String>::new());
        assert_eq!(empty.user.unwrap(), pb::SpaceUser { space_user_id: user.space_user_id, ..Default::default() });
    }

    #[test]
    fn client_space_updates_apply_all_writable_fields_and_report_rejected_paths() {
        let sent = pb::SpaceUser {
            camera_state: true,
            microphone_state: true,
            screen_sharing_state: true,
            megaphone_state: true,
            attendees_state: true,
            cpu_limited: true,
            camera_held: true,
            microphone_held: true,
            name: "forged name".into(),
            availability_status: Availability::BUSY.0,
            ..Default::default()
        };
        let paths = [
            "microphoneState",
            "cameraState",
            "screenSharingState",
            "megaphoneState",
            "attendeesState",
            "cpuLimited",
            "cameraHeld",
            "microphoneHeld",
            "availabilityStatus",
            "name",
            "unknownField",
        ]
        .map(str::to_owned);
        let (patch, rejected) = client_update_from(&sent, &paths);

        assert_eq!(
            patch.iter().collect::<Vec<_>>(),
            [
                (ClientField::MicrophoneState, true),
                (ClientField::CameraState, true),
                (ClientField::ScreenSharingState, true),
                (ClientField::MegaphoneState, true),
                (ClientField::AttendeesState, true),
                (ClientField::CpuLimited, true),
                (ClientField::CameraHeld, true),
                (ClientField::MicrophoneHeld, true),
            ]
        );
        assert_eq!(rejected, ["availabilityStatus", "name", "unknownField"]);
    }

    #[test]
    fn a_batch_written_into_its_envelope_is_the_envelope_of_the_batch() {
        let entries: Vec<Sub> = (0..200)
            .map(|id| sub_entry(pb::sub_message::Message::UserLeftMessage(pb::UserLeftMessage { user_id: id })))
            .collect();
        let body = pb::ServerToClientMessage {
            message: Some(pb::server_to_client_message::Message::BatchMessage(pb::BatchMessage {
                event: String::new(),
                payload: (0..200)
                    .map(|id| pb::SubMessage {
                        message: Some(pb::sub_message::Message::UserLeftMessage(pb::UserLeftMessage { user_id: id })),
                    })
                    .collect(),
            })),
        }
        .encode_to_vec();
        assert_eq!(batch_envelope(300, &entries), envelope(300, &body));
    }

    #[test]
    fn the_devices_a_status_holds_off_cross_the_wire_both_ways() {
        let sent = pb::SpaceUser { camera_held: true, microphone_held: true, ..Default::default() };
        let (patch, rejected) = client_update_from(&sent, &["cameraHeld".into(), "microphoneHeld".into()]);
        assert!(rejected.is_empty());
        let mut user = SpaceUser {
            space_user_id: "r_1".into(),
            name: "Alice".into(),
            play_uri: "https://play/room".into(),
            color: "#123456".into(),
            textures: Vec::new(),
            is_logged: true,
            availability: Availability::ONLINE,
            room_name: None,
            visit_card_url: None,
            tags: Vec::new(),
            camera_state: false,
            microphone_state: false,
            screen_sharing_state: false,
            megaphone_state: false,
            uuid: "u".into(),
            chat_id: None,
            show_voice_indicator: false,
            attendees_state: false,
            cpu_limited: false,
            camera_held: false,
            microphone_held: false,
        };
        let applied = user.apply_client_update(&patch);
        assert_eq!(
            applied,
            [SpaceUserField::Client(ClientField::CameraHeld), SpaceUserField::Client(ClientField::MicrophoneHeld)]
        );
        assert!(user.camera_held && user.microphone_held);
        let back = space_user_to(&user);
        assert!(back.camera_held && back.microphone_held);
    }

    #[test]
    fn colors_match_the_typescript_hash() {
        // Values computed with libs/shared-utils/src/String/color.ts.
        assert_eq!(color_of(""), "#000000");
        assert_eq!(color_of("a"), "#610000");
        assert_eq!(color_of("Alice"), "#60a6c6");
        assert_eq!(color_of("a very long name with ünicode é 🚀 and more and more and more"), "#0a2033");
    }
}
