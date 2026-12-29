//! A map's WAM file and the map editor commands that change it: map-storage's MapsManager with the
//! CreateArea, UpdateArea and UpdateWAMSetting commands of libs/map-editor.
//!
//! The document stays JSON: every field the editor writes is kept, including those this server knows nothing
//! about. Only the area and settings commands the editor's zones need are applied (J2); the others are refused.

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::{Map, Value, json};

/// WamFileMigration.getLatestVersion().
pub const LATEST_VERSION: &str = "2.1.0";
/// How long map-storage keeps a command for clients that loaded the file just before it.
pub const HISTORY_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// createAreaMessage: id, x, y, width, height, name, properties.
    CreateArea(Map<String, Value>),
    /// modifyAreaMessage: the fields to set, and the whole new property list when `modifyProperties` is set.
    ModifyArea {
        id: String,
        fields: Map<String, Value>,
        properties: Option<Vec<Value>>,
    },
    DeleteArea(String),
    /// createEntityMessage: the stored entity (prefabRef, x, y, properties, name). The size the client sends is
    /// not kept: the rights are checked at the top-left corner, the only point of an entity the file knows.
    CreateEntity {
        id: String,
        entity: Map<String, Value>,
    },
    /// modifyEntityMessage: fields merged into the entity, properties replaced when `modifyProperties` is set.
    ModifyEntity {
        id: String,
        fields: Map<String, Value>,
        properties: Option<Vec<Value>>,
    },
    DeleteEntity(String),
    /// deleteCustomEntityMessage: the entities made from that prefab go (the caller checks the owner).
    DeleteCustomEntity(String),
    /// updateWAMSettingsMessage: the block to store under `settings`, or None to clear it.
    Settings {
        key: &'static str,
        value: Option<Value>,
    },
    /// modifiyWAMMetadataMessage: `metadata` fields (Null removes one) and the vendor tags.
    Metadata {
        fields: Map<String, Value>,
        tags: Vec<String>,
    },
}

/// Who sends a command, with the rights map-storage receives along with it.
#[derive(Debug, Clone, Copy)]
pub struct Editor<'a> {
    pub uuid: &'a str,
    pub tags: &'a [String],
    pub can_edit: bool,
}

/// What an editor wants to do with an uploaded file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAccess {
    Read,
    Replace,
}

/// Changes outside the WAM that must follow an accepted edit.
#[derive(Debug, Default, PartialEq)]
pub struct Applied {
    /// A delayed update to a deleted object is acknowledged but does not create a revision.
    pub replay_only: bool,
    pub search_counts_changed: bool,
    pub added_files: Vec<String>,
    pub dropped_files: Vec<String>,
}

fn searchable(properties: &[Value]) -> bool {
    properties.iter().any(|property| {
        matches!(property["type"].as_str(), Some("areaDescriptionProperties" | "entityDescriptionProperties"))
            && property["searchable"] == true
    })
}

impl Applied {
    fn track_properties(&mut self, old: &[Value], new: &[Value]) {
        self.search_counts_changed |= searchable(old) != searchable(new);
        self.added_files.extend(file_difference(new, old));
        self.dropped_files.extend(file_difference(old, new));
    }
}

/// What an uploaded file is for (UploadedFileKind of messages.proto), which decides where it is stored and which
/// formats it may have (UPLOADED_FILE_FORMATS of libs/map-editor). The client says it, rather than the server
/// guessing from the extension, so two kinds may one day share an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// A file of the "open file" property, private: served with a token that honors the area's read restrictions.
    Document,
    /// A sound of the "play audio" property, a public map asset like the tilesets.
    Sound,
}

impl FileKind {
    fn folder(self) -> &'static str {
        match self {
            Self::Document => "private/files",
            Self::Sound => "assets/sounds",
        }
    }

    fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Document => &["pdf", "jpg", "jpeg", "png", "gif", "webp", "bmp", "svg"],
            Self::Sound => &["mp3", "ogg", "wav", "m4a", "flac"],
        }
    }
}

/// CustomFileService.getFilePath: where the file `name` of a property is stored, under the map's world folder: the
/// folder of its kind, if the kind accepts its format. The property id comes from the client (a front-generated
/// UUID): a separator in it would let the path climb out of the world's folder, into another world's files.
pub fn uploaded_file_path(name: &str, property_id: &str, kind: FileKind) -> Result<String, String> {
    if property_id.contains(['/', '\\']) {
        return Err(format!("Invalid property id: {property_id}"));
    }
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match base.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && kind.extensions().contains(&ext.to_ascii_lowercase().as_str()) => {
            Ok(format!("{}/{stem}-{property_id}.{ext}", kind.folder()))
        }
        _ => Err(format!("Unsupported file \"{name}\" for kind {kind:?}")),
    }
}

/// uploadedFile: the file a property uploaded, if any, its kind following from the property type (the `name` of an
/// openFile, the `audioName` of a playAudio; a playAudio with only a typed URL has none).
pub fn uploaded_file(p: &Value) -> Option<(&str, FileKind)> {
    let (name, kind) = match p["type"].as_str()? {
        "openFile" => (&p["name"], FileKind::Document),
        "playAudio" => (&p["audioName"], FileKind::Sound),
        _ => return None,
    };
    Some((name.as_str().filter(|n| !n.is_empty())?, kind))
}

/// Uploads referenced by the first property list but absent from the second.
fn file_difference(old: &[Value], new: &[Value]) -> Vec<String> {
    old.iter()
        .filter_map(|p| {
            let (id, (name, kind)) = (p["id"].as_str()?, uploaded_file(p)?);
            let kept = new.iter().find(|n| n["id"] == id).is_some_and(|n| uploaded_file(n).map(|f| f.0) == Some(name));
            // An id or a format the upload would have refused never stored a file.
            (!kept).then(|| uploaded_file_path(name, id, kind).ok()).flatten()
        })
        .collect()
}

fn props(v: &Value) -> &[Value] {
    v["properties"].as_array().map_or(&[], Vec::as_slice)
}

// JavaScript truthiness for values from the map editor. Arrays and objects are truthy.
fn is_falsy(value: &Value) -> bool {
    value.is_null() || value == false || value.as_f64() == Some(0.0) || value == ""
}

// GameMapAreas.updateArea treats {} as a placeholder. Matrix validates an
// explicit serverData object before merging, unlike the untyped base property.
fn needs_stored_data(property: &Value) -> bool {
    match property.get("serverData") {
        None => true,
        Some(Value::Object(fields)) => fields.is_empty(),
        Some(value) => property["type"] != "matrixRoomPropertyData" && is_falsy(value),
    }
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// MathUtils.isOverlappingWithRectangle: bounds included.
fn inside(x: f64, y: f64, area: &Value) -> bool {
    let (ax, ay) = (num(&area["x"]), num(&area["y"]));
    (ax..=ax + num(&area["width"])).contains(&x) && (ay..=ay + num(&area["height"])).contains(&y)
}

fn first_property<'a>(properties: &'a [Value], kind: &str) -> Option<&'a Value> {
    properties.iter().find(|p| p["type"] == kind)
}

/// AreaPermissions.isUserHasAreaAccess: either kind of tag opens a restricted area, and map editors enter them all.
fn may_enter(area: &Value, tags: &[String], can_edit: bool) -> bool {
    let Some(rights) = first_property(props(area), "restrictedRightsPropertyData") else { return true };
    let mut allowed = ["writeTags", "readTags"].iter().filter_map(|kind| rights[*kind].as_array()).flatten().peekable();
    can_edit || allowed.peek().is_none() || allowed.any(|tag| tags.iter().any(|own| tag == own))
}

/// An empty rights property leaves uploads to the personal desk owner. Read-only tags still restrict uploads.
fn tag_write_access(area: &Value, editor: Editor<'_>) -> Option<bool> {
    let rights = first_property(props(area), "restrictedRightsPropertyData")?;
    let write = rights["writeTags"].as_array().map_or(&[][..], Vec::as_slice);
    if write.is_empty() && rights["readTags"].as_array().is_none_or(Vec::is_empty) {
        return None;
    }
    Some(write.iter().any(|tag| editor.tags.iter().any(|user_tag| tag == user_tag)))
}

/// The download rule of private files: the read tags of the area, if it has any.
fn can_read_files(area: &Value, editor: Editor<'_>) -> bool {
    let tags = first_property(props(area), "restrictedRightsPropertyData").and_then(|p| p["readTags"].as_array());
    tags.is_none_or(|tags| tags.is_empty() || tags.iter().any(|tag| editor.tags.iter().any(|own| tag == own)))
}

fn owns_desk(area: &Value, editor: Editor<'_>) -> bool {
    !editor.uuid.is_empty()
        && first_property(props(area), "personalAreaPropertyData").is_some_and(|p| p["ownerId"] == editor.uuid)
}

/// `isModifyAreaMessageOnlyClaim`: someone who may not edit can still take a free personal area, or give
/// back their own, and change nothing else.
fn is_claim(area: &Value, fields: &Map<String, Value>, properties: Option<&[Value]>, uuid: &str) -> bool {
    let old = props(area);
    let Some(new_props) = properties else { return false };
    let Some(existing) = first_property(old, "personalAreaPropertyData") else { return false };
    let Some(new_personal) = first_property(new_props, "personalAreaPropertyData") else { return false };
    let before = &existing["ownerId"];
    let after = &new_personal["ownerId"];
    let claim = before.is_null() && after == uuid;
    let revoke = before == uuid && after.is_null();
    if !claim && !revoke {
        return false;
    }
    if ["x", "y", "width", "height"].iter().any(|k| fields.get(*k).is_some_and(|v| num(v) != num(&area[*k]))) {
        return false;
    }
    // All properties are checked by ID below. Also preserve which rights rule takes precedence.
    fn first_rights_id(properties: &[Value]) -> Option<&Value> {
        first_property(properties, "restrictedRightsPropertyData").map(|p| &p["id"])
    }
    if new_props.len() != old.len()
        || existing["id"] != new_personal["id"]
        || first_rights_id(old) != first_rights_id(new_props)
    {
        return false;
    }
    let comparable = |property: &Value| {
        let mut p = property.clone();
        crate::wam_properties::apply_property_defaults(&mut p);
        if p["id"] == existing["id"]
            && let Some(fields) = p.as_object_mut()
        {
            fields.remove("ownerId");
            fields.remove("name");
        }
        p
    };
    let mut by_id: HashMap<_, _> = new_props.iter().filter_map(|p| Some((p["id"].as_str()?, p))).collect();
    old.iter().all(|o| {
        let Some(n) = o["id"].as_str().and_then(|id| by_id.remove(id)) else { return false };
        if n == o {
            return true;
        }
        let mut stored = comparable(o);
        let submitted = comparable(n);
        crate::wam_properties::omit_legacy_fields(&mut stored, &submitted);
        crate::json::equal(&submitted, &stored)
    })
}

/// UpdateAreaCommand keeps the first property of each singleton type.
/// Apply the same rule before running property hooks and before storing an update.
pub fn normalize_area_update(old: &[Value], properties: &mut Vec<Value>) {
    const SINGLETONS: [&str; 8] = [
        "start",
        "focusable",
        "silent",
        "jitsiRoomProperty",
        "personalAreaPropertyData",
        "restrictedRightsPropertyData",
        "matrixRoomPropertyData",
        "tooltipPropertyData",
    ];
    let mut seen = [false; SINGLETONS.len()];
    properties.retain_mut(|property| {
        crate::wam_properties::apply_property_defaults(property);
        // The frontend sends a localized label on revoke. The personal property schema omits it.
        if property["type"] == "personalAreaPropertyData"
            && let Some(fields) = property.as_object_mut()
        {
            fields.remove("name");
        }
        let Some(index) = SINGLETONS.iter().position(|kind| property["type"] == *kind) else {
            return true;
        };
        !std::mem::replace(&mut seen[index], true)
    });
    // Hooks need the same resource identity that will be saved. Never inherit data across endpoints.
    for property in properties {
        if needs_stored_data(property)
            && let Some(previous) = old.iter().find(|p| p["id"] == property["id"])
            && previous["type"] == property["type"]
            && previous["resourceUrl"] == property["resourceUrl"]
            && !is_falsy(&previous["serverData"])
        {
            property["serverData"] = previous["serverData"].clone();
        }
    }
}

/// Only the resource hook assigns a Matrix room. A submitted room ID stands when it is the one already stored for
/// that property; otherwise the stored server data, if any, takes its place. Returns whether something changed.
pub fn keep_assigned_chat_rooms(old: &[Value], properties: &mut [Value]) -> bool {
    let mut changed = false;
    for property in properties.iter_mut().filter(|p| p["type"] == "matrixRoomPropertyData") {
        let submitted = &property["serverData"]["matrixRoomId"];
        if submitted.is_null() {
            continue;
        }
        let stored = old
            .iter()
            .find(|p| ["id", "type", "resourceUrl"].iter().all(|key| p[*key] == property[*key]))
            .and_then(|p| p.get("serverData"));
        if stored.is_some_and(|data| data["matrixRoomId"] == *submitted) {
            continue;
        }
        if let Some(data) = stored {
            property["serverData"] = data.clone();
        } else if let Some(fields) = property.as_object_mut() {
            fields.remove("serverData");
        }
        changed = true;
    }
    changed
}

#[derive(Debug, Clone)]
pub struct Wam {
    doc: Map<String, Value>,
}

/// Object.entries visits array indices first and other keys in insertion order.
pub(super) fn entity_entries(entities: &Map<String, Value>) -> impl DoubleEndedIterator<Item = (&String, &Value)> {
    let mut entries: Vec<_> = entities.iter().collect();
    entries
        .sort_by_key(|(key, _)| key.parse::<u32>().ok().filter(|index| index.to_string() == **key).unwrap_or(u32::MAX));
    entries.into_iter()
}

impl Wam {
    /// Reads a file as map-storage loads it: migrated to the latest version.
    pub fn parse(bytes: &[u8]) -> Option<Wam> {
        Self::read(bytes).ok()
    }

    fn read(bytes: &[u8]) -> Result<Self, String> {
        let value = serde_json::from_slice(bytes)
            .map_err(|error| format!("Invalid JSON at line {}, column {}", error.line(), error.column()))?;
        let Value::Object(doc) = value else {
            return Err(crate::wam_properties::invalid_wam_root(&value));
        };
        let mut wam = Wam { doc };
        wam.migrate();
        Ok(wam)
    }

    /// Validate the migrated file before accepting it into storage.
    pub fn parse_checked(bytes: &[u8]) -> Result<Self, String> {
        let wam = Self::read(bytes)?;
        wam.check()?;
        Ok(wam)
    }

    /// getFreshWAMFileContent from WAM_TEMPLATE_URL's file: the template, migrated, with the map's URL and
    /// metadata. None if the template is not a WAM file.
    pub fn fresh_from_template(template: &[u8], map_url: &str, tmj: &[u8]) -> Option<Wam> {
        let mut wam = Wam::parse_checked(template).ok()?;
        wam.apply_editor_defaults();
        let fresh = Wam::fresh(map_url, tmj);
        wam.doc.insert("mapUrl".into(), map_url.into());
        let metadata = wam.ensure_object_mut("metadata");
        for key in ["name", "description", "thumbnail", "copyright"] {
            if let Some(value) = fresh.doc["metadata"].get(key) {
                metadata.insert(key.into(), value.clone());
            } else {
                metadata.remove(key);
            }
        }
        Some(wam)
    }

    /// The file map-storage creates for an uploaded map that has none (getFreshWAMFileContent).
    pub fn fresh(map_url: &str, tmj: &[u8]) -> Wam {
        Self::fresh_with_collections(map_url, tmj, &[])
    }

    pub fn fresh_with_collections(map_url: &str, tmj: &[u8], urls: &[String]) -> Wam {
        let tmj: Value = serde_json::from_slice(tmj).unwrap_or(Value::Null);
        let property = |name: &str| {
            tmj["properties"]
                .as_array()?
                .iter()
                .find(|p| p["name"] == name)
                .filter(|p| p["type"] == "string")
                .and_then(|p| p.get("value").cloned())
        };
        let mut metadata = Map::new();
        for (key, name) in [
            ("name", "mapName"),
            ("description", "mapDescription"),
            ("thumbnail", "mapImage"),
            ("copyright", "mapCopyright"),
        ] {
            if let Some(v) = property(name) {
                metadata.insert(key.into(), v);
            }
        }
        let Value::Object(doc) = json!({
            "version": LATEST_VERSION,
            "mapUrl": map_url,
            "areas": [],
            "entities": {},
            "entityCollections": urls.iter().map(|url| json!({"url":url,"type":"file"})).collect::<Vec<_>>(),
            "metadata": metadata,
        }) else {
            unreachable!("object literal")
        };
        Wam { doc }
    }

    pub fn into_document(self) -> Value {
        Value::Object(self.doc)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(&self.doc).unwrap_or_default()
    }

    /// JSON Patch resolves paths against the parsed map, including defaults from the editor schema.
    pub fn into_patch_document(mut self) -> Value {
        for key in ["vendor", "metadata"] {
            let value = self.doc.entry(key).or_insert(Value::Null);
            if is_falsy(value) {
                *value = json!({});
            }
        }
        self.apply_editor_defaults();
        self.into_document()
    }

    fn apply_editor_defaults(&mut self) {
        let apply_defaults = |item: &mut Value| {
            if let Some(properties) = item.get_mut("properties").and_then(Value::as_array_mut) {
                properties.iter_mut().for_each(crate::wam_properties::apply_property_defaults);
            }
        };
        if let Some(areas) = self.doc.get_mut("areas").and_then(Value::as_array_mut) {
            areas.iter_mut().for_each(apply_defaults);
        }
        if let Some(entities) = self.doc.get_mut("entities").and_then(Value::as_object_mut) {
            entities.values_mut().for_each(apply_defaults);
        }
    }

    /// The map (TMJ) of this file, relative to it.
    pub fn map_url(&self) -> Option<&str> {
        self.doc.get("mapUrl").and_then(Value::as_str)
    }

    pub fn last_command_id(&self) -> Option<&str> {
        self.doc.get("lastCommandId").and_then(Value::as_str)
    }

    pub fn areas(&self) -> &[Value] {
        self.doc.get("areas").and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    /// Exploration counts each area or entity once, regardless of the number of descriptions.
    pub fn search_counts(&self) -> (usize, usize) {
        let included = |item: &&Value| searchable(props(item));
        (self.areas().iter().filter(included).count(), self.entity_values().filter(included).count())
    }

    pub fn entity_properties(&self, id: &str) -> Option<&[Value]> {
        self.doc.get("entities")?.get(id).map(props)
    }

    pub fn settings(&self) -> Option<&Value> {
        self.doc.get("settings")
    }

    pub fn area_and_entity_properties(&self) -> impl Iterator<Item = &Value> {
        self.areas().iter().chain(self.entity_values()).flat_map(props)
    }

    fn entity_values(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.doc
            .get("entities")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(entity_entries)
            .map(|(_, entity)| entity)
    }

    /// WAM registrations override Tiled ones. The last matching area or entity wins.
    pub fn jitsi_room_admin_tag(&self, room: &str, meeting: &str) -> Option<String> {
        self.areas().iter().chain(self.entity_values()).rev().find_map(|item| {
            let p = props(item).iter().find(|p| p["type"] == "jitsiRoomProperty")?;
            let tag = p["jitsiRoomAdminTag"].as_str()?;
            matches_jitsi(p["roomName"].as_str()?, p["noPrefix"] == true, room, meeting).then(|| tag.to_owned())
        })
    }

    /// findLivekitRoomAdminTag: the tag that grants moderation rights in the meeting room (LiveKit area or entity)
    /// whose space is `space_name`, the slug the front joins. A meeting room only exists in the WAM.
    pub fn livekit_room_admin_tag(&self, room_url: &str, space_name: &str) -> Option<String> {
        let entities = self.entity_values();
        let properties = self.areas().iter().chain(entities).filter_map(|i| i.get("properties")?.as_array()).flatten();
        properties
            .filter(|p| p["type"] == "livekitRoomProperty")
            .filter_map(|p| {
                let tag = p["livekitRoomAdminTag"].as_str().filter(|t| !t.is_empty())?;
                let room = p["roomName"]
                    .as_str()
                    .filter(|r| !r.trim_matches(js_whitespace).is_empty())
                    .or_else(|| p["id"].as_str())?;
                (slugify_jitsi_room_name(room, room_url).trim() == space_name).then(|| tag.to_owned())
            })
            .next()
    }

    /// Whether an area that this user may enter holds the Matrix room `room`.
    pub fn opens_chat_room(&self, room: &str, tags: &[String], can_edit: bool) -> bool {
        self.areas().iter().any(|area| {
            let holds_room = props(area)
                .iter()
                .any(|p| p["type"] == "matrixRoomPropertyData" && p["serverData"]["matrixRoomId"] == room);
            holds_room && may_enter(area, tags, can_edit)
        })
    }

    /// Applies an editor command, with map-storage's rights. A refused or invalid command changes nothing.
    pub fn apply(&mut self, command_id: &str, edit: Edit, editor: Editor<'_>) -> Result<Applied, String> {
        self.authorize(&edit, editor)?;
        let before = self.doc.clone();
        let result = self.apply_authorized(command_id, edit, editor);
        if result.is_err() {
            self.doc = before;
        }
        result
    }

    /// Check the proposed WAM before a hook can touch an external resource.
    /// The final apply checks the hook's output as well.
    pub fn preflight(&self, command_id: &str, edit: Edit, editor: Editor<'_>) -> Result<Applied, String> {
        self.authorize(&edit, editor)?;
        match edit {
            Edit::CreateArea(ref data) | Edit::CreateEntity { entity: ref data, .. }
                if data.get("properties").and_then(Value::as_array).is_none_or(Vec::is_empty) =>
            {
                Ok(Applied::default())
            }
            Edit::CreateArea(_)
            | Edit::CreateEntity { .. }
            | Edit::DeleteArea(_)
            | Edit::DeleteCustomEntity(_)
            | Edit::ModifyArea { properties: Some(_), .. }
            | Edit::ModifyEntity { properties: Some(_), .. } => self.clone().apply_authorized(command_id, edit, editor),
            Edit::DeleteEntity(id) => {
                let mut applied = Applied::default();
                applied.track_properties(self.entity_properties(&id).unwrap_or_default(), &[]);
                Ok(applied)
            }
            _ => Ok(Applied::default()),
        }
    }

    pub fn authorize(&self, edit: &Edit, editor: Editor<'_>) -> Result<(), String> {
        let refused = || Err(format!("User {} is not allowed to edit the map", editor.uuid));
        match edit {
            Edit::CreateArea(area) if editor.can_edit => {
                let id = area.get("id").and_then(Value::as_str).unwrap_or_default();
                if self.areas().iter().any(|a| a["id"] == id) {
                    return Err(format!("MapEditorError: Could not execute CreateArea Command. Area ID: {id}"));
                }
                Ok(())
            }
            Edit::CreateArea(_) | Edit::DeleteArea(_) | Edit::Settings { .. } | Edit::Metadata { .. } => {
                if editor.can_edit { Ok(()) } else { refused() }
            }
            Edit::ModifyArea { id, fields, properties } => {
                let Some(current) = self.areas().iter().find(|a| a["id"] == id.as_str()) else {
                    return if editor.can_edit { Ok(()) } else { refused() };
                };
                if editor.can_edit || is_claim(current, fields, properties.as_deref(), editor.uuid) {
                    Ok(())
                } else {
                    Err(format!(
                        "User {} is not allowed to edit the map and this modification is not a valid claim or revoke",
                        editor.uuid
                    ))
                }
            }
            Edit::CreateEntity { entity, .. } => {
                if self.can_write_at(num(&entity["x"]), num(&entity["y"]), editor) {
                    Ok(())
                } else {
                    Err(format!("User {} is not allowed to place an entity here", editor.uuid))
                }
            }
            Edit::ModifyEntity { id, fields, .. } => {
                let Some(current) = self.doc.get("entities").and_then(Value::as_object).and_then(|e| e.get(id)) else {
                    return Ok(());
                };
                let x = fields.get("x").map_or_else(|| num(&current["x"]), num);
                let y = fields.get("y").map_or_else(|| num(&current["y"]), num);
                if self.can_write_at(num(&current["x"]), num(&current["y"]), editor) && self.can_write_at(x, y, editor)
                {
                    Ok(())
                } else {
                    Err(format!("User {} is not allowed to edit this entity", editor.uuid))
                }
            }
            Edit::DeleteEntity(id) => {
                let Some(current) = self.doc.get("entities").and_then(Value::as_object).and_then(|e| e.get(id)) else {
                    return Ok(());
                };
                if self.can_write_at(num(&current["x"]), num(&current["y"]), editor) {
                    Ok(())
                } else {
                    Err(format!("User {} is not allowed to delete this entity", editor.uuid))
                }
            }
            Edit::DeleteCustomEntity(_) => Ok(()),
        }
    }

    fn apply_authorized(&mut self, command_id: &str, edit: Edit, editor: Editor<'_>) -> Result<Applied, String> {
        let mut applied = Applied::default();
        match edit {
            Edit::CreateArea(mut area) => {
                area.insert("visible".into(), true.into());
                let area = Value::Object(area);
                applied.track_properties(&[], props(&area));
                self.areas_mut().push(area);
            }
            Edit::ModifyArea { id, fields, properties: Some(properties) } if !editor.can_edit => {
                // A desk claim changes only its display name and owner. Keep the stored property order and metadata.
                let area = self.areas_mut().iter_mut().find(|a| a["id"] == id).ok_or("Missing personal area")?;
                let owner = first_property(&properties, "personalAreaPropertyData").ok_or("Missing desk owner")?;
                let desk = area["properties"]
                    .as_array_mut()
                    .and_then(|props| props.iter_mut().find(|p| p["type"] == "personalAreaPropertyData"))
                    .ok_or("Missing personal property")?;
                desk["ownerId"] = owner["ownerId"].clone();
                if let Some(name) = fields.get("name") {
                    area["name"] = name.clone();
                }
            }
            Edit::ModifyArea { id, fields, properties } => {
                self.apply_modify_area(&id, fields, properties, &mut applied);
            }
            Edit::DeleteArea(id) => self.apply_delete_area(&id, &mut applied),
            Edit::CreateEntity { id, entity } => {
                // An id that is already there is ignored (GameMapEntities.addEntity).
                self.entities_mut().entry(id).or_insert_with(|| {
                    let entity = Value::Object(entity);
                    applied.track_properties(&[], props(&entity));
                    entity
                });
            }
            Edit::ModifyEntity { id, fields, properties } => {
                self.apply_modify_entity(&id, fields, properties, &mut applied);
            }
            Edit::DeleteEntity(id) => self.apply_delete_entity(&id, &mut applied),
            Edit::DeleteCustomEntity(prefab) => {
                self.entities_mut().retain(|_, entity| {
                    let keep = entity["prefabRef"]["id"] != prefab.as_str();
                    if !keep {
                        applied.track_properties(props(entity), &[]);
                    }
                    keep
                });
            }
            Edit::Settings { key, value } => self.apply_settings(key, value)?,
            Edit::Metadata { fields, tags } => self.apply_metadata(fields, tags)?,
        }
        if applied.replay_only {
            return Ok(applied);
        }
        self.doc.insert("lastCommandId".into(), command_id.into());
        self.check()?;
        Ok(applied)
    }

    fn ensure_object_mut(&mut self, key: &str) -> &mut Map<String, Value> {
        let entry = self.doc.entry(key).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        entry.as_object_mut().expect("just made an object")
    }

    fn apply_modify_area(
        &mut self,
        id: &str,
        fields: Map<String, Value>,
        properties: Option<Vec<Value>>,
        applied: &mut Applied,
    ) {
        let area = self
            .doc
            .get_mut("areas")
            .and_then(Value::as_array_mut)
            .and_then(|areas| areas.iter_mut().find(|a| a["id"] == id));
        let Some(Value::Object(area)) = area else {
            applied.replay_only = true;
            return;
        };
        for (k, v) in fields {
            area.insert(k, v);
        }
        if let Some(mut new) = properties {
            let old = area.get("properties").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            normalize_area_update(old, &mut new);
            applied.track_properties(old, &new);
            area.insert("properties".into(), Value::Array(new));
        }
    }

    fn apply_delete_area(&mut self, id: &str, applied: &mut Applied) {
        let areas = self.areas_mut();
        if let Some(i) = areas.iter().position(|a| a["id"] == id) {
            let area = areas.remove(i);
            applied.track_properties(props(&area), &[]);
        }
    }

    fn apply_modify_entity(
        &mut self,
        id: &str,
        mut fields: Map<String, Value>,
        properties: Option<Vec<Value>>,
        applied: &mut Applied,
    ) {
        let Some(entity) = self.doc.get_mut("entities").and_then(|entities| entities.get_mut(id)) else {
            applied.replay_only = true;
            return;
        };
        if let Some(new) = properties {
            applied.track_properties(props(entity), &new);
            fields.insert("properties".into(), Value::Array(new));
        }
        let Some(entity) = entity.as_object_mut() else { return };
        for (k, v) in fields {
            match (entity.get_mut(&k), v) {
                (Some(Value::Object(old)), Value::Object(new)) if k != "properties" => old.extend(new),
                (_, v) => {
                    entity.insert(k, v);
                }
            }
        }
    }

    fn apply_delete_entity(&mut self, id: &str, applied: &mut Applied) {
        let Some(current) = self.doc.get("entities").and_then(|entities| entities.get(id)).cloned() else { return };
        self.entities_mut().shift_remove(id);
        applied.track_properties(props(&current), &[]);
    }

    fn apply_settings(&mut self, key: &str, value: Option<Value>) -> Result<(), String> {
        if value.as_ref().is_some_and(|v| !v.is_object()) {
            return Err(format!("Invalid {key} settings"));
        }
        let settings = self.ensure_object_mut("settings");
        match value {
            Some(v) => settings.insert(key.into(), v),
            None => settings.remove(key),
        };
        Ok(())
    }

    fn apply_metadata(&mut self, fields: Map<String, Value>, tags: Vec<String>) -> Result<(), String> {
        // The WAM schema permits any JSON in vendor. Only objects can carry named tags.
        let vendor = self.doc.entry("vendor").or_insert(Value::Null);
        match vendor {
            Value::Null => *vendor = json!({"tags": tags}),
            Value::Object(object) => {
                object.insert("tags".into(), tags.into());
            }
            _ if tags.is_empty() => {}
            _ => return Err("Cannot set tags on non-object vendor data".into()),
        }
        let metadata = self.ensure_object_mut("metadata");
        for (key, value) in fields {
            if value.is_null() {
                metadata.remove(&key);
            } else {
                metadata.insert(key, value);
            }
        }
        Ok(())
    }

    /// EntityPermissions at an entity's top-left corner: the editor edits the map, or the point lies in an area
    /// they write to.
    pub fn can_write_at(&self, x: f64, y: f64, editor: Editor<'_>) -> bool {
        editor.can_edit
            || self
                .areas()
                .iter()
                .any(|a| inside(x, y, a) && (owns_desk(a, editor) || tag_write_access(a, editor) == Some(true)))
    }

    /// Whether the editor may read or replace a file, given the properties that refer to it. Every area and entity
    /// using the file must allow it. None when nothing on this map uses it.
    pub fn file_access(&self, editor: Editor<'_>, access: FileAccess, refers: impl Fn(&Value) -> bool) -> Option<bool> {
        let uses = |item: &&Value| props(item).iter().any(&refers);
        // Changing the properties of an area takes the right to edit the map.
        let areas = self
            .areas()
            .iter()
            .filter(uses)
            .map(|area| editor.can_edit || (access == FileAccess::Read && can_read_files(area, editor)));
        let entities = self.entity_values().filter(uses).map(|entity| {
            access == FileAccess::Read || self.can_write_at(num(&entity["x"]), num(&entity["y"]), editor)
        });
        areas.chain(entities).reduce(|all, one| all && one)
    }

    /// For uploads, a restricted area's tags take precedence over desk ownership.
    pub fn has_editor_access(&self, editor: Editor<'_>) -> bool {
        editor.can_edit
            || self.areas().iter().any(|area| tag_write_access(area, editor).unwrap_or_else(|| owns_desk(area, editor)))
    }

    /// WAMFileFormat, structurally: the fields the server and the front rely on, with their types. Unknown
    /// fields pass, as zod strips them rather than refuses them.
    /// Properties are checked against their schemas (wam_properties).
    pub fn check(&self) -> Result<(), String> {
        crate::wam_properties::check_wam(&self.doc)
    }

    fn entities_mut(&mut self) -> &mut Map<String, Value> {
        let entities = self.doc.entry("entities").or_insert_with(|| json!({}));
        if !entities.is_object() {
            *entities = json!({});
        }
        entities.as_object_mut().expect("just made an object")
    }

    fn areas_mut(&mut self) -> &mut Vec<Value> {
        let areas = self.doc.entry("areas").or_insert_with(|| json!([]));
        if !areas.is_array() {
            *areas = json!([]);
        }
        areas.as_array_mut().expect("just made an array")
    }

    /// WamFileMigration: 1.0.0 -> 2.0.0 -> 2.1.0.
    fn migrate(&mut self) {
        let legacy = match self.doc.get("version") {
            None | Some(Value::Null) => true,
            Some(Value::String(version)) if version == "1.0.0" => true,
            Some(Value::String(version)) if version == "2.0.0" => false,
            _ => return,
        };
        for area in self.doc.get_mut("areas").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(props) = area.get_mut("properties").and_then(Value::as_array_mut) else { continue };
            if legacy {
                for p in props.iter_mut().filter(|p| p["type"] == "jitsiRoomProperty") {
                    let tag = p
                        .get_mut("jitsiRoomConfig")
                        .and_then(Value::as_object_mut)
                        .and_then(|c| c.remove("jitsiRoomAdminTag"));
                    if let Some(tag) = tag.filter(|v| !v.is_null()) {
                        p["jitsiRoomAdminTag"] = tag;
                    }
                }
            }
            if props.iter().any(|p| p["type"] == "lockableAreaPropertyData") {
                continue;
            }
            // The migration chooses by property type, independently of document order.
            let parent = ["livekitRoomProperty", "jitsiRoomProperty", "speakerMegaphone"]
                .into_iter()
                .find_map(|kind| props.iter().find(|p| p["type"] == kind));
            if let Some(id) = parent.and_then(|p| p["id"].as_str()) {
                let used: HashSet<_> = props.iter().filter_map(|p| p["id"].as_str()).collect();
                let base = format!("{id}-lock");
                let mut lock_id = base.clone();
                let mut suffix = 2;
                while used.contains(lock_id.as_str()) {
                    lock_id = format!("{base}-{suffix}");
                    suffix += 1;
                }
                props.push(json!({"id": lock_id, "type": "lockableAreaPropertyData"}));
            }
        }
        self.doc.insert("version".into(), LATEST_VERSION.into());
    }
}

/// The commands of the last 30 s, for clients that loaded the file before they were saved.
#[derive(Debug)]
pub struct History<T> {
    items: VecDeque<(u64, String, T)>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self { items: VecDeque::new() }
    }
}

impl<T> History<T> {
    pub fn push(&mut self, now_ms: u64, id: String, item: T) {
        self.expire(now_ms);
        self.items.push_back((now_ms, id, item));
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Discard expired commands before deciding whether an idle queue is still needed.
    pub fn has_recent_commands(&mut self, now_ms: u64) -> bool {
        self.expire(now_ms);
        !self.items.is_empty()
    }

    fn expire(&mut self, now_ms: u64) {
        while self.items.front().is_some_and(|(at, _, _)| now_ms.saturating_sub(*at) >= HISTORY_MS) {
            self.items.pop_front();
        }
    }

    /// The queue includes asset edits that do not change the WAM's lastCommandId.
    /// Replay everything still retained when the client's cursor has expired.
    pub fn after(&mut self, now_ms: u64, known: Option<&str>) -> Vec<&T> {
        self.expire(now_ms);
        // Redo reuses the original command id. Unless the cursor is already current,
        // start at the first match so intervening edits from other authors are replayed.
        if self.items.back().is_some_and(|(_, id, _)| Some(id.as_str()) == known) {
            return Vec::new();
        }
        let start = known.and_then(|k| self.items.iter().position(|(_, id, _)| id == k)).map_or(0, |i| i + 1);
        self.items.iter().skip(start).map(|(_, _, t)| t).collect()
    }
}

// ECMAScript trim includes the byte order mark and excludes NEXT LINE.
fn js_whitespace(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// shared-utils' slugify: accents dropped, lower case, dashes for spaces.
pub fn slugify(value: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let plain: String = value.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    let kept: String = plain
        .to_lowercase()
        .trim_matches(js_whitespace)
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | ' '))
        .collect();
    // Every run of spaces becomes one dash, at the ends too: the trim came before the filter.
    let mut out = String::with_capacity(kept.len());
    for c in kept.chars() {
        match c {
            ' ' if out.ends_with(' ') => {}
            c => out.push(c),
        }
    }
    out.replace(' ', "-")
}

/// slugifyJitsiRoomName, with the room's prefix (the space name of a meeting room).
pub fn slugify_jitsi_room_name(room_name: &str, room_id: &str) -> String {
    slugify(&format!("{}-{room_name}", short_hash(room_id)))
}

/// shared-utils' shortHash: Java's String.hashCode, over UTF-16 units, in base 36.
pub fn short_hash(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mut hash: i32 = 0;
    for unit in s.encode_utf16() {
        hash = (hash << 5).wrapping_sub(hash).wrapping_add(i32::from(unit));
    }
    let mut n = i64::from(hash).unsigned_abs();
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

fn matches_jitsi(name: &str, no_prefix: bool, room: &str, meeting: &str) -> bool {
    if no_prefix { slugify(name) == meeting } else { slugify_jitsi_room_name(name, room) == meeting }
}

/// Tiled moderator rules, in registration order. Later layers and then tiles override earlier tags.
#[derive(Default)]
pub struct MeetingTags {
    jitsi: HashMap<String, String>,
    bbb: HashMap<String, String>,
}

impl MeetingTags {
    pub fn from_tmj(map: &Value, room: &str) -> Self {
        fn items(value: &Value) -> &[Value] {
            value.as_array().map_or(&[], Vec::as_slice)
        }
        fn layers(list: &[Value], register: &mut impl FnMut(&Value)) {
            for layer in list {
                match layer["type"].as_str() {
                    Some("group") => layers(items(&layer["layers"]), register),
                    Some("tilelayer") => register(layer),
                    Some("objectgroup") => {
                        for area in items(&layer["objects"]) {
                            if area["class"] == "area" || area["type"] == "area" {
                                register(area)
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut tags = Self::default();
        let mut register = |item: &Value| {
            let props = items(&item["properties"]);
            let string = |name: &str| {
                props.iter().rev().find_map(|p| if p["name"] == name { p["value"].as_str() } else { None })
            };
            if let (Some(name), Some(tag)) = (string("jitsiRoom"), string("jitsiRoomAdminTag")) {
                // In Tiled, even false counts as present. WAM uses the boolean value.
                let no_prefix = props.iter().any(|p| p["name"] == "jitsiNoPrefix" && p.get("value").is_some());
                let id = if no_prefix { slugify(name) } else { slugify_jitsi_room_name(name, room) };
                tags.jitsi.insert(id, tag.to_owned());
            }
            if let (Some(name), Some(tag)) = (string("bbbMeeting"), string("bbbMeetingAdminTag")) {
                tags.bbb.insert(name.to_owned(), tag.to_owned());
            }
        };
        layers(items(&map["layers"]), &mut register);
        for tileset in items(&map["tilesets"]) {
            for tile in items(&tileset["tiles"]) {
                register(tile)
            }
        }
        tags
    }

    pub fn tag(&self, meeting: &str, jitsi: bool) -> Option<&String> {
        if jitsi { self.jitsi.get(meeting) } else { self.bbb.get(meeting) }
    }
}

pub fn meeting_tag(map: &Value, wam: Option<&Wam>, room: &str, meeting: &str, jitsi: bool) -> Option<String> {
    if jitsi && let Some(tag) = wam.and_then(|w| w.jitsi_room_admin_tag(room, meeting)) {
        return Some(tag);
    }
    MeetingTags::from_tmj(map, room).tag(meeting, jitsi).cloned()
}
