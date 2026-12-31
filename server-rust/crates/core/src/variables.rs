//! Room variables (`WA.state`, the back's VariablesManager): declared in the Tiled map as `variable` objects,
//! values kept as raw JSON strings, checked against `readableBy` / `writableBy`, the `persist` ones saved.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableDef {
    pub name: String,
    /// JSON text of the default value.
    pub default: Option<String>,
    pub persist: bool,
    pub readable_by: Option<String>,
    pub writable_by: Option<String>,
}

/// The `variable` objects of a Tiled map: in object layers, group layers searched too. Objects made from a
/// template are skipped, as on the back.
pub fn from_tmj(map: &Value) -> Result<Vec<VariableDef>, &'static str> {
    fn walk(layers: &Value, out: &mut Vec<VariableDef>) -> Result<(), &'static str> {
        for layer in layers.as_array().into_iter().flatten() {
            match layer["type"].as_str() {
                Some("group") => walk(&layer["layers"], out)?,
                Some("objectgroup") => {
                    for o in layer["objects"].as_array().into_iter().flatten() {
                        let is_variable = o["class"] == "variable" || o["type"] == "variable";
                        if !is_variable || o.get("template").is_some() {
                            continue;
                        }
                        out.push(declaration(o)?);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(&map["layers"], &mut out)?;
    Ok(out)
}

fn declaration(object: &Value) -> Result<VariableDef, &'static str> {
    let mut def = VariableDef {
        name: object["name"].as_str().unwrap_or_default().to_owned(),
        default: None,
        persist: false,
        readable_by: None,
        writable_by: None,
    };
    let Some(properties) = object.get("properties") else { return Ok(def) };
    for property in properties.as_array().ok_or("Variable properties must be an array")? {
        let value = &property["value"];
        match property["name"].as_str() {
            Some("default") => def.default = property.get("value").map(crate::json::stringify),
            Some("persist") => def.persist = value.as_bool().ok_or("Variable persist must be a boolean")?,
            Some(name @ ("readableBy" | "writableBy")) => {
                let tag = value.as_str().ok_or("Variable permissions must be strings")?;
                if !tag.is_empty() {
                    let permission = if name == "readableBy" { &mut def.readable_by } else { &mut def.writable_by };
                    *permission = Some(tag.to_owned());
                }
            }
            _ => {}
        }
    }
    Ok(def)
}

// Protobuf Struct does not preserve key order, and Value represents every number as a double.
// Keep the original bytes for no-op writes. Empty strings are deletions, distinct from JSON null.
fn same_api_value(current: &str, incoming: &str) -> bool {
    let (Ok(old), Ok(new)) = (serde_json::from_str(current), serde_json::from_str(incoming)) else {
        return false;
    };
    crate::json::equal(&old, &new)
}

/// A refused write (VariableError): the map may have changed since it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableError(pub String);

impl std::fmt::Display for VariableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Who writes: a user (name, tags), or the Room API, which may write anything defined.
#[derive(Debug, Clone, Copy)]
pub enum Writer<'a> {
    User { name: &'a str, tags: &'a [String] },
    RoomApi,
}

/// What a change means for the others: who may read it, and whether to save it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    pub readable_by: Option<String>,
    pub persist: bool,
}

/// The effective value and who can see it, independent of its persistence policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedVariable {
    pub value: String,
    readable_by: Option<String>,
}

impl PublishedVariable {
    pub fn visible_to(&self, tags: &[String]) -> bool {
        self.readable_by.as_ref().is_none_or(|tag| tags.contains(tag))
    }
}

#[derive(Debug, Default)]
pub struct RoomVariables {
    /// None: the map could not be read; anything goes and nothing is saved (map=null on the back).
    defs: Option<HashMap<String, VariableDef>>,
    values: HashMap<String, String>,
    written: HashSet<String>,
}

impl RoomVariables {
    pub fn new(defs: Option<Vec<VariableDef>>) -> Self {
        let Some(defs) = defs else { return Self::default() };
        // The last declaration replaces the entire definition, including an omitted default.
        let defs: HashMap<_, _> = defs.into_iter().map(|d| (d.name.clone(), d)).collect();
        let values = defs.values().filter_map(|d| Some((d.name.clone(), d.default.clone()?))).collect();
        Self { defs: Some(defs), values, written: HashSet::new() }
    }

    /// Saved values, kept when the variable still exists and persists.
    pub fn restore(&mut self, saved: impl IntoIterator<Item = (String, String)>) {
        for (name, value) in saved {
            if self.persists(&name) {
                self.values.insert(name, value);
            }
        }
    }

    /// A delayed snapshot may only fill persisted fields untouched by this room.
    pub fn recover(&mut self, name: &str, value: &str) -> Option<Changed> {
        if !self.persists(name) || self.written.contains(name) || self.get(name) == Some(value) {
            return None;
        }
        self.values.insert(name.to_owned(), value.to_owned());
        Some(Changed { readable_by: self.readable_by(name).map(str::to_owned), persist: true })
    }

    /// A complete snapshot can also remove a provisional value. Missing fields
    /// return to their map default, or to undefined when there is no default.
    pub fn recover_snapshot(&mut self, saved: HashMap<String, String>) -> Vec<(String, Changed)> {
        let mut changes = Vec::new();
        for (name, def) in self.defs.iter().flatten() {
            if !def.persist || self.written.contains(name) || saved.contains_key(name) {
                continue;
            }
            if self.values.get(name) == def.default.as_ref() {
                continue;
            }
            if let Some(default) = &def.default {
                self.values.insert(name.clone(), default.clone());
            } else {
                self.values.remove(name);
            }
            changes.push((name.clone(), Changed { readable_by: def.readable_by.clone(), persist: true }));
        }
        for (name, value) in saved {
            if let Some(change) = self.recover(&name, &value) {
                changes.push((name, change));
            }
        }
        changes
    }

    pub fn published(&self) -> std::collections::BTreeMap<String, PublishedVariable> {
        self.values
            .iter()
            .map(|(name, value)| {
                (
                    name.clone(),
                    PublishedVariable { value: value.clone(), readable_by: self.readable_by(name).map(str::to_owned) },
                )
            })
            .collect()
    }

    /// What `roomJoinedMessage.variable` carries for these tags.
    pub fn readable(&self, tags: &[String]) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .values
            .iter()
            .filter(|(name, _)| self.readable_by(name).is_none_or(|t| tags.iter().any(|u| u == t)))
            .map(|(n, v)| (n.clone(), v.clone()))
            .collect();
        out.sort();
        out
    }

    fn readable_by(&self, name: &str) -> Option<&str> {
        self.defs.as_ref()?.get(name)?.readable_by.as_deref()
    }

    /// A failed read keeps the current ACLs. Start a successful reload from the new defaults
    /// and saved data, preserving local persistent writes that may be newer than the snapshot.
    pub fn reload(&mut self, defs: Option<Vec<VariableDef>>, saved: impl IntoIterator<Item = (String, String)>) {
        let Some(defs) = defs else { return };
        self.replace(Self::new(Some(defs)), saved, false);
    }

    /// On the same map only unchanged transient declarations keep their current values.
    pub fn refresh(&mut self, defs: Vec<VariableDef>, saved: impl IntoIterator<Item = (String, String)>) {
        self.replace(Self::new(Some(defs)), saved, true);
    }

    /// An incomplete Redis read contains pending writes only. Fill the gaps
    /// from identical declarations without marking those values as local writes.
    pub fn refresh_during_recovery(&mut self, defs: Vec<VariableDef>, pending: HashMap<String, String>) {
        let mut fresh = Self::new(Some(defs));
        for (name, def) in fresh.defs.iter().flatten() {
            if def.persist
                && self.defs.as_ref().and_then(|old| old.get(name)) == Some(def)
                && let Some(value) = self.values.get(name)
            {
                fresh.values.insert(name.clone(), value.clone());
            }
        }
        self.replace(fresh, pending, true);
    }

    fn replace(&mut self, mut fresh: Self, saved: impl IntoIterator<Item = (String, String)>, same_map: bool) {
        fresh.restore(saved);
        for (name, value) in self.values.drain() {
            let Some(def) = fresh.defs.as_ref().and_then(|defs| defs.get(&name)) else { continue };
            if def.persist {
                if !self.written.contains(&name) {
                    continue;
                }
                fresh.written.insert(name.clone());
            } else if !same_map || self.defs.as_ref().and_then(|defs| defs.get(&name)) != Some(def) {
                continue;
            }
            fresh.values.insert(name, value);
        }
        *self = fresh;
    }

    fn persists(&self, name: &str) -> bool {
        self.defs.as_ref().and_then(|defs| defs.get(name)).is_some_and(|def| def.persist)
    }

    /// A variable's JSON text, whoever may read it (the Room API).
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// Whether the map was read (persistence and checks are on).
    pub fn has_map(&self) -> bool {
        self.defs.is_some()
    }

    /// While the saved snapshot is missing, even a write equal to a provisional map default
    /// must win over the value Redis returns later. Repeated writes still coalesce.
    pub fn set_during_recovery(
        &mut self,
        name: &str,
        value: &str,
        writer: Writer<'_>,
    ) -> Result<Option<Changed>, VariableError> {
        let change = self.set(name, value, writer)?;
        if change.is_none() && self.persists(name) && self.written.insert(name.to_owned()) {
            return Ok(Some(Changed { readable_by: self.readable_by(name).map(str::to_owned), persist: true }));
        }
        Ok(change)
    }

    /// Sets a value (VariablesManager.setVariable). Ok(None) when the value did not change: nothing to send.
    pub fn set(&mut self, name: &str, value: &str, writer: Writer<'_>) -> Result<Option<Changed>, VariableError> {
        let def = match &self.defs {
            None => None,
            Some(defs) => Some(defs.get(name).ok_or_else(|| {
                VariableError(format!(
                    "Trying to set a variable \"{name}\" that is not defined as an object in the map."
                ))
            })?),
        };
        if let (Some(def), Writer::User { name: user, tags }) = (def, writer)
            && let Some(required) = &def.writable_by
            && !tags.iter().any(|t| t == required)
        {
            return Err(VariableError(format!(
                "Trying to set a variable \"{name}\". User \"{user}\" does not have sufficient permission. Required tag: \"{required}\". User tags: {}.",
                tags.join(", ")
            )));
        }
        let changed =
            Changed { readable_by: def.and_then(|d| d.readable_by.clone()), persist: def.is_some_and(|d| d.persist) };
        if self
            .get(name)
            .is_some_and(|old| old == value || matches!(writer, Writer::RoomApi) && same_api_value(old, value))
        {
            return Ok(None);
        }
        if changed.persist {
            self.written.insert(name.to_owned());
        }
        self.values.insert(name.to_owned(), value.to_owned());
        Ok(Some(changed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map() -> Value {
        json!({"layers": [
            {"type": "group", "layers": [{"type": "objectgroup", "objects": [
                {"name": "doorOpen", "class": "variable", "properties": [
                    {"name": "default", "value": true}, {"name": "persist", "value": true},
                    {"name": "writableBy", "value": "admin"}, {"name": "readableBy", "value": ""}
                ]},
                {"name": "secret", "type": "variable", "properties": [{"name": "readableBy", "value": "vip"}]},
                {"name": "fromTemplate", "class": "variable", "template": "x.tx"},
                {"name": "notAVariable", "class": "area"}
            ]}]},
            {"type": "tilelayer"}
        ]})
    }

    #[test]
    fn invalid_access_or_persistence_rejects_the_whole_map() {
        for (name, value) in [("persist", json!("true")), ("readableBy", json!(42)), ("writableBy", json!(false))] {
            let mut map = map();
            map["layers"][0]["layers"][0]["objects"][1]["properties"][0] = json!({"name":name,"value":value});
            assert!(from_tmj(&map).is_err(), "{name}");
        }
    }

    #[test]
    fn a_later_declaration_without_a_default_clears_the_previous_default() {
        let map = json!({"layers": [{"type": "objectgroup", "objects": [
            {"name": "score", "class": "variable", "properties": [
                {"name": "default", "value": 42}, {"name": "readableBy", "value": "vip"}
            ]},
            {"name": "score", "class": "variable"}
        ]}]});
        let vars = RoomVariables::new(Some(from_tmj(&map).unwrap()));
        assert_eq!(vars.get("score"), None);
        assert!(vars.readable(&[]).is_empty());
    }

    #[test]
    fn an_omitted_default_is_unset_but_an_explicit_null_reaches_joining_players() {
        let map = json!({"layers": [{"type": "objectgroup", "objects": [
            {"name": "unset", "class": "variable", "properties": [
                {"name": "default", "type": "string"}
            ]},
            {"name": "nullable", "class": "variable", "properties": [
                {"name": "default", "type": "class", "value": null}
            ]}
        ]}]});
        let vars = RoomVariables::new(Some(from_tmj(&map).unwrap()));
        assert_eq!(vars.get("unset"), None);
        assert_eq!(vars.get("nullable"), Some("null"));
        assert_eq!(vars.readable(&[]), [("nullable".to_owned(), "null".to_owned())]);
    }

    #[test]
    fn saving_an_integral_float_default_via_the_room_api_is_a_no_op() {
        let map = json!({"layers": [{"type": "objectgroup", "objects": [
            {"name": "score", "class": "variable", "properties": [
                {"name": "default", "type": "float", "value": 1.0}, {"name": "persist", "value": true}
            ]}
        ]}]});
        let mut vars = RoomVariables::new(Some(from_tmj(&map).unwrap()));
        assert_eq!(vars.set("score", "1", Writer::RoomApi), Ok(None));
        assert_eq!(vars.set("score", "2", Writer::RoomApi), Ok(Some(Changed { readable_by: None, persist: true })));
    }

    #[test]
    fn writing_a_structured_default_from_a_browser_does_not_pin_it_across_refreshes() {
        let definitions = |level: f64| {
            from_tmj(&json!({"layers": [{"type":"objectgroup","objects":[
                {"name":"state","class":"variable","properties":[
                    {"name":"persist","value":true},
                    {"name":"default","value":{"level":level,"steps":[-0.0,2.0,2.5]}}
                ]}
            ]}]}))
            .unwrap()
        };
        let mut vars = RoomVariables::new(Some(definitions(1.0)));
        let alice = Writer::User { name: "Alice", tags: &[] };
        assert_eq!(vars.set("state", r#"{"level":1,"steps":[0,2,2.5]}"#, alice), Ok(None));
        vars.refresh(definitions(2.0), []);
        assert_eq!(vars.get("state"), Some(r#"{"level":2,"steps":[0,2,2.5]}"#));
    }

    #[test]
    fn structured_variables_compare_by_json_value_before_persisting() {
        let map = json!({"layers": [{"type": "objectgroup", "objects": [
            {"name": "state", "class": "variable", "properties": [
                {"name": "default", "type": "class", "value": {"level":1.0,"steps":[2.0,2.5]}},
                {"name": "persist", "value": true}
            ]}
        ]}]});
        let mut vars = RoomVariables::new(Some(from_tmj(&map).unwrap()));
        let original = vars.get("state").unwrap().to_owned();
        assert_eq!(vars.set("state", r#"{"steps":[2,2.5],"level":1}"#, Writer::RoomApi), Ok(None));
        assert_eq!(vars.get("state"), Some(original.as_str()));
        let changed = r#"{"steps":[2,3],"level":1}"#;
        assert!(vars.set("state", changed, Writer::RoomApi).unwrap().unwrap().persist);
        assert_eq!(vars.set("state", r#"{"level":1,"steps":[2,3]}"#, Writer::RoomApi), Ok(None));
        assert_eq!(vars.get("state"), Some(changed));
        assert!(vars.set("state", r#"{"level":1,"steps":[3,2]}"#, Writer::RoomApi).unwrap().is_some());
    }

    #[test]
    fn a_default_is_provisional_only_until_the_first_authorized_write_during_recovery() {
        let mut vars = RoomVariables::new(Some(from_tmj(&map()).unwrap()));
        assert_eq!(vars.set("doorOpen", "true", Writer::RoomApi).unwrap(), None);
        assert!(vars.set_during_recovery("doorOpen", "true", Writer::User { name: "Alice", tags: &[] }).is_err());
        assert!(vars.set_during_recovery("doorOpen", "true", Writer::RoomApi).unwrap().unwrap().persist);
        assert_eq!(vars.set_during_recovery("doorOpen", "true", Writer::RoomApi).unwrap(), None);
        assert_eq!(vars.recover("doorOpen", "false"), None);
        assert_eq!(vars.get("doorOpen"), Some("true"));
    }

    #[test]
    fn delayed_snapshot_skips_local_writes_and_obeys_current_definitions() {
        let mut defs = from_tmj(&map()).unwrap();
        defs[0].readable_by = Some("vip".into());
        let mut vars = RoomVariables::new(Some(defs));
        assert_eq!(vars.recover("removed", "1"), None);
        assert_eq!(vars.recover("secret", "1"), None);
        assert_eq!(vars.recover("doorOpen", "true"), None);
        assert_eq!(vars.recover("doorOpen", "false").unwrap().readable_by.as_deref(), Some("vip"));
        assert!(vars.readable(&[]).is_empty());
        vars.set("doorOpen", "", Writer::RoomApi).unwrap();
        assert_eq!(vars.recover("doorOpen", "true"), None);
        assert_eq!(vars.get("doorOpen"), Some(""));
    }

    #[test]
    fn variables_come_from_the_map_with_their_rights() {
        let defs = from_tmj(&map()).unwrap();
        assert_eq!(defs.len(), 2);
        assert_eq!(defs[0].default.as_deref(), Some("true"));
        assert!(defs[0].persist && defs[0].readable_by.is_none());
        let mut v = RoomVariables::new(Some(defs));
        assert_eq!(v.readable(&[]), vec![("doorOpen".to_owned(), "true".to_owned())]);
        let admin = ["admin".to_owned()];
        let (alice, boss) = (Writer::User { name: "Alice", tags: &[] }, Writer::User { name: "Boss", tags: &admin });
        let refused = v.set("doorOpen", "false", alice).unwrap_err();
        assert!(refused.0.contains("Required tag: \"admin\""), "{refused}");
        assert_eq!(v.set("doorOpen", "false", boss), Ok(Some(Changed { readable_by: None, persist: true })));
        assert_eq!(v.set("doorOpen", "false", boss), Ok(None));
        assert!(v.set("nope", "1", boss).unwrap_err().0.contains("not defined as an object in the map"));
        // The Room API bypasses the tags.
        assert!(v.set("doorOpen", "true", Writer::RoomApi).unwrap().is_some());
        assert_eq!(v.set("secret", "\"s\"", alice).unwrap().unwrap().readable_by.as_deref(), Some("vip"));
        assert_eq!(v.readable(&[]).len(), 1);
        assert_eq!(v.readable(&["vip".into()]).len(), 2);
        // Saved values come back only for variables that still persist.
        let mut fresh = RoomVariables::new(Some(from_tmj(&map()).unwrap()));
        fresh.restore([("doorOpen".into(), "false".into()), ("secret".into(), "\"x\"".into())]);
        assert_eq!(fresh.readable(&["vip".into()]), vec![("doorOpen".into(), "false".into())]);
    }

    #[test]
    fn without_a_map_anything_goes_and_nothing_persists() {
        let mut v = RoomVariables::new(None);
        let alice = Writer::User { name: "Alice", tags: &[] };
        assert_eq!(v.set("x", "1", alice), Ok(Some(Changed { readable_by: None, persist: false })));
        v.restore([("y".into(), "2".into())]);
        assert_eq!(v.readable(&[]), vec![("x".into(), "1".into())]);
    }

    #[test]
    fn failed_reload_keeps_variable_values_and_access_restrictions() {
        let mut v = RoomVariables::new(Some(from_tmj(&map()).unwrap()));
        v.set("secret", "\"private\"", Writer::RoomApi).unwrap();
        v.reload(None, []);

        assert!(v.has_map());
        assert!(!v.readable(&[]).iter().any(|(name, _)| name == "secret"));
        assert!(v.readable(&["vip".into()]).iter().any(|(name, value)| name == "secret" && value == "\"private\""));
        assert!(v.set("doorOpen", "false", Writer::User { name: "Alice", tags: &[] }).is_err());
        assert!(v.set("unknown", "1", Writer::RoomApi).is_err());
    }

    #[test]
    fn a_map_read_again_brings_new_variables_and_keeps_the_values_of_the_old_ones() {
        let mut v = RoomVariables::new(Some(vec![]));
        let alice = Writer::User { name: "Alice", tags: &[] };
        assert!(v.set("doorOpen", "false", alice).is_err());
        v.reload(Some(from_tmj(&map()).unwrap()), []);
        assert_eq!(v.set("doorOpen", "false", Writer::RoomApi).unwrap().map(|c| c.persist), Some(true));
        v.reload(Some(from_tmj(&map()).unwrap()), []);
        assert_eq!(v.readable(&[]), vec![("doorOpen".into(), "false".into())]);
        v.reload(Some(vec![]), []);
        assert!(v.readable(&[]).is_empty());
    }

    #[test]
    fn transient_values_do_not_survive_a_change_of_permissions_or_map() {
        let mut defs = from_tmj(&map()).unwrap();
        let mut vars = RoomVariables::new(Some(defs.clone()));
        vars.set("secret", "123", Writer::RoomApi).unwrap();
        vars.refresh(defs.clone(), []);
        assert_eq!(vars.get("secret"), Some("123"));
        defs[1].readable_by = None;
        vars.refresh(defs.clone(), []);
        assert_eq!(vars.get("secret"), None);
        vars.set("secret", "456", Writer::RoomApi).unwrap();
        vars.reload(Some(defs), []);
        assert_eq!(vars.get("secret"), None);
    }

    #[test]
    fn reload_restores_new_persistent_variables_and_replaces_transient_values() {
        let mut defs = from_tmj(&map()).unwrap();
        let mut vars = RoomVariables::new(Some(defs.clone()));
        vars.set("secret", "1", Writer::RoomApi).unwrap();
        vars.set("doorOpen", "false", Writer::RoomApi).unwrap();
        defs[1].persist = true;
        let mut added = defs[1].clone();
        added.name = "new".into();
        defs.push(added);
        vars.reload(
            Some(defs.clone()),
            [("secret".into(), "2".into()), ("new".into(), "3".into()), ("doorOpen".into(), "true".into())],
        );
        assert_eq!(vars.get("secret"), Some("2"));
        assert_eq!(vars.get("new"), Some("3"));
        assert_eq!(vars.readable(&[]), vec![("doorOpen".into(), "false".into())]);

        defs[0].persist = false;
        defs[1].persist = false;
        vars.reload(Some(defs), [("secret".into(), "2".into())]);
        assert_eq!(vars.get("doorOpen"), Some("true"));
        assert_eq!(vars.get("secret"), None);
    }
}
