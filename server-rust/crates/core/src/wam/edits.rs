//! Authorization and application of map editor commands against a [`Wam`] document.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{Applied, Edit, Editor, Wam, first_property, normalize_area_update, num, props};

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

impl Wam {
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

    pub(super) fn ensure_object_mut(&mut self, key: &str) -> &mut Map<String, Value> {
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
}
