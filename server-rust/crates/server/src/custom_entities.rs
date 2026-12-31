//! The map editor's own files: custom entities (CustomEntityCollectionService: images under
//! `assets/entities/`, listed in `assets/entities/entities.json`, which the front loads) and the files of
//! openFile and playAudio properties (CustomFileService: `private/files/` for documents, `assets/sounds/` for
//! sounds). All of them live in the map's world folder (`dir`, empty without USE_DOMAIN_NAME_IN_PATH), where
//! map-storage serves them for that world's host.

use serde_json::{Value, json};
use wa_core::wam::{Editor, FileKind, uploaded_file_path};
use wa_proto::messages as pb;

use crate::map_storage::{IndexEdit, Storage};
use crate::wire;

const COLLECTION: &str = "assets/entities/entities.json";

fn empty_collection() -> Value {
    json!({"version": "1.0", "collection": [], "collectionName": "custom entities", "tags": []})
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn extension_in(name: &str, allowed: &[&str]) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| allowed.contains(&ext.to_ascii_lowercase().as_str()))
}

/// Resolves relative WAM links at the storage root, like AttachmentReferences.ts.
pub(crate) fn link_url(link: &str) -> Option<reqwest::Url> {
    static ROOT: std::sync::LazyLock<reqwest::Url> =
        std::sync::LazyLock::new(|| reqwest::Url::parse("https://maps.invalid/").unwrap());
    ROOT.join(link).ok()
}

/// Where a link points to, as a decoded path.
fn link_path(link: &str) -> String {
    let Some(url) = link_url(link) else { return String::new() };
    percent_encoding::percent_decode_str(url.path()).decode_utf8_lossy().into_owned()
}

/// A copied property initially points to the source upload. Rewrite its link only after the copy succeeds.
pub(crate) async fn copy_shared_file(
    app: &crate::AppState,
    claim: &mut crate::map_storage::RevisionClaim,
    property: &mut Value,
) -> Result<(), String> {
    let Some((from, to, copied)) = attachment_copy(property) else { return Ok(()) };
    claim.copy_attachment(app, &from, &to).await.map_err(|error| {
        tracing::warn!(%from, %to, %error, "could not copy an attachment");
        "Could not copy the map attachment".to_owned()
    })?;
    *property = copied;
    Ok(())
}

/// The file that [`copy_shared_file`] would copy for this property.
pub(crate) fn copied_file(property: &Value) -> Option<String> {
    attachment_copy(property).map(|(from, ..)| from)
}

fn attachment_copy(property: &Value) -> Option<(String, String, Value)> {
    let (name, kind) = wa_core::wam::uploaded_file(property)?;
    let field = if property["type"] == "openFile" { "link" } else { "audioLink" };
    let link = property[field].as_str().filter(|l| !l.is_empty())?;
    let id = property["id"].as_str()?;
    let (stem, ext) = basename(name).rsplit_once('.')?;
    let linked = basename(&link_path(link)).to_owned();
    let linked_id = linked.strip_prefix(&format!("{stem}-"))?.strip_suffix(&format!(".{ext}"))?;
    if linked_id == id {
        return None;
    }
    let from = wa_core::wam::uploaded_file_path(name, linked_id, kind).ok()?;
    let to = wa_core::wam::uploaded_file_path(name, id, kind).ok()?;
    let mut url = reqwest::Url::parse(link).ok()?;
    // The static file handler decodes a raw plus as a space. Escape the new basename only.
    let (parent, _) = url.path().rsplit_once('/')?;
    url.set_path(&format!("{parent}/{}", crate::map_storage::encode_path(basename(&to))));
    let mut copied = property.clone();
    copied[field] = Value::String(url.to_string());
    Some((from, to, copied))
}

fn collision_grid(raw: Option<&prost_types::Value>) -> Result<Option<Value>, String> {
    let grid = raw.map(wire::json_from);
    if let Some(value) = &grid {
        wa_core::wam_properties::check_collision_grid(value)?;
    }
    Ok(grid)
}

/// The room actor stamps the owner. A retry must match both the stored entry and its image.
pub async fn upload(storage: &Storage, dir: &str, m: &pb::UploadEntityMessage) -> Result<(), String> {
    let grid = collision_grid(m.collision_grid.as_ref())?;
    let image = basename(&m.image_path).to_owned();
    if !extension_in(&image, &["jpg", "jpeg", "png", "webp"]) {
        return Err(format!("Invalid image extension for {image}"));
    }
    let path = format!("{dir}assets/entities/{image}");
    let direction = ["Up", "Right", "Down", "Left"].get(m.direction as usize).copied().unwrap_or("Down");
    let mut entry = json!({
        "id": m.id, "name": m.name, "tags": m.tags, "imagePath": m.image_path,
        "direction": direction, "color": m.color, "ownerId": m.owner_id,
    });
    if let Some(grid) = grid {
        entry["collisionGrid"] = grid;
    }
    if let Some(depth) = m.depth_offset {
        entry["depthOffset"] = depth.into();
    }
    storage
        .edit_index(&format!("{dir}{COLLECTION}"), empty_collection(), move |c| {
            let list = c["collection"].as_array_mut().ok_or("Invalid custom entity collection")?;
            if let Some(previous) = list.iter().find(|e| e["id"] == entry["id"]) {
                if previous == &entry && m.owner_id.is_some() {
                    return Ok(IndexEdit::Verify(path.clone(), m.file.clone()));
                }
                return Err("Custom entity ID already exists".into());
            }
            if list.iter().any(|e| e["imagePath"].as_str().map(basename) == Some(image.as_str())) {
                return Err("Custom entity image already exists".into());
            }
            list.push(entry.clone());
            Ok(IndexEdit::Create(path.clone(), m.file.clone()))
        })
        .await
}

/// A sibling map may have deleted the shared prefab. Only a full editor can
/// finish an edit without a collection entry proving ownership.
fn editable_index(list: &[Value], id: &str, uuid: &str, can_edit: bool) -> Result<Option<usize>, String> {
    let index = list.iter().position(|entry| entry["id"] == id);
    if can_edit {
        return Ok(index);
    }
    let index = index.ok_or_else(|| format!("Custom entity {id} not found"))?;
    if list[index]["ownerId"].as_str() != Some(uuid) {
        return Err(format!("User {uuid} is not allowed to edit this custom entity"));
    }
    Ok(Some(index))
}

pub async fn modify(
    storage: &Storage,
    dir: &str,
    m: &pb::ModifyCustomEntityMessage,
    editor: Editor<'_>,
) -> Result<(), String> {
    let (id, name, tags) = (m.id.clone(), m.name.clone(), m.tags.clone());
    let grid = collision_grid(m.collision_grid.as_ref())?;
    let depth = m.depth_offset;
    let (can_edit, uuid) = (editor.can_edit, editor.uuid.to_owned());
    storage
        .update_json(&format!("{dir}{COLLECTION}"), empty_collection(), move |c| {
            let list = c["collection"].as_array_mut().ok_or("Invalid custom entity collection")?;
            let Some(i) = editable_index(list, &id, &uuid, can_edit)? else { return Ok(None) };
            let entry = &mut list[i];
            entry["name"] = name.into();
            entry["tags"] = tags.into();
            // Replaced, so an unset grid erases it (CustomEntityCollectionService.modifyEntity).
            match grid {
                Some(g) => entry["collisionGrid"] = g,
                None => drop(entry.as_object_mut().and_then(|e| e.remove("collisionGrid"))),
            }
            match depth {
                Some(d) => entry["depthOffset"] = d.into(),
                None => drop(entry.as_object_mut().and_then(|e| e.remove("depthOffset"))),
            }
            Ok(Some(()))
        })
        .await
        .map(|_| ())
}

/// Removes the entry and its image; the caller removes the map's entities made from it.
pub async fn delete(storage: &Storage, dir: &str, id: &str, editor: Editor<'_>) -> Result<(), String> {
    let (id, can_edit, uuid) = (id.to_owned(), editor.can_edit, editor.uuid.to_owned());
    storage
        .edit_index(&format!("{dir}{COLLECTION}"), empty_collection(), move |c| {
            let list = c["collection"].as_array_mut().ok_or("Invalid custom entity collection")?;
            let Some(i) = editable_index(list, &id, &uuid, can_edit)? else { return Ok(IndexEdit::Skip) };
            let entry = list.remove(i);
            let Some(image) = entry["imagePath"].as_str().map(basename) else { return Ok(IndexEdit::Save) };
            if !extension_in(image, &["jpg", "jpeg", "png", "webp"])
                || list.iter().any(|e| e["imagePath"].as_str().map(basename) == Some(image))
            {
                return Ok(IndexEdit::Save);
            }
            Ok(IndexEdit::Remove(format!("{dir}assets/entities/{image}")))
        })
        .await
}

/// Where `uploadFileMessage` stores the file of an openFile or playAudio property: `<folder>/<name>-<propertyId><ext>`
/// in the folder of the kind the client says it is. A kind this version does not know is refused.
pub(crate) fn upload_path(m: &pb::UploadFileMessage) -> Result<String, String> {
    let kind = match pb::UploadedFileKind::try_from(m.kind) {
        Ok(pb::UploadedFileKind::Document) => FileKind::Document,
        Ok(pb::UploadedFileKind::Sound) => FileKind::Sound,
        Err(_) => return Err(format!("Unknown kind {} for the file \"{}\"", m.kind, m.name)),
    };
    uploaded_file_path(&m.name, &m.property_id, kind)
}

pub async fn upload_file(storage: &Storage, dir: &str, m: &pb::UploadFileMessage) -> Result<(), String> {
    let path = upload_path(m)?;
    storage.put_asset(format!("{dir}{path}"), m.file.to_vec()).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_become_storage_paths() {
        assert_eq!(link_path("http://maps.test:8880/private/files/a%20b-1.pdf?x=1"), "/private/files/a b-1.pdf");
        assert_eq!(link_path("assets/sounds/bell.ogg?src=https://example.org/"), "/assets/sounds/bell.ogg");
        assert_eq!(link_path("../private/files/a%2Bb.pdf#page=1"), "/private/files/a+b.pdf");
        assert_eq!(link_path("//maps.test/prefix/../assets/sounds/a.ogg"), "/assets/sounds/a.ogg");
        assert_eq!(basename("dir/img.PNG"), "img.PNG");
        assert!(extension_in("img.PNG", &["png"]));
        assert!(!extension_in("img.exe", &["png"]));
    }
}
