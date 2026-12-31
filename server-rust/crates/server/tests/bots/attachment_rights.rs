//! What an editor of a single desk may do with the files other areas, desks and maps own.
use std::path::Path;

use pb::edit_map_message::Message as E;
use serde_json::{Value, json};
use wa_bot::{Bot, Inbox};
use wa_proto::messages as pb;
use wa_server::jwt::{Claims, create};
use wa_server::wire::json_to;

use crate::harness::*;

const ROOM: &str = "http://play.test/~/office.wam";
const FILES: &str = "http://maps.test/private/files";

fn document(id: &str, name: &str, link: &str) -> Value {
    json!({"id":id,"type":"openFile","name":name,"link":link,"newTab":false,"hideUrl":false})
}

fn sound(id: &str, name: &str) -> Value {
    json!({"id":id,"type":"playAudio","audioName":name,"audioLink":format!("http://maps.test/assets/sounds/{name}")})
}

fn entity(x: i32, properties: Value) -> Value {
    json!({"x":x,"y":10,"prefabRef":{"id":"chair","collectionName":"office"},"properties":properties})
}

fn area(id: &str, x: i32, properties: Value) -> Value {
    json!({"id":id,"name":id,"x":x,"y":0,"width":100,"height":100,"visible":true,"properties":properties})
}

/// Alice owns the desk at 0, Bob the one at 200. The board room has a restricted document and a sound; the lobby
/// two documents for everyone. Another map of the same world restricts a document of its own and one of the lobby's.
fn office(root: &Path) {
    let desk = |id: &str, owner: &str| json!([{"id":id,"type":"personalAreaPropertyData","accessClaimMode":"static","allowedTags":[],"ownerId":owner}]);
    let members =
        json!({"id":"rights","type":"restrictedRightsPropertyData","readTags":["board"],"writeTags":["board"]});
    let map = |areas: Value, entities: Value| json!({"version":"2.1.0","mapUrl":"./office.tmj","entityCollections":[],"areas":areas,"entities":entities});
    let office = map(
        json!([
            area("alice", 0, desk("a", "alice")),
            area("bob", 200, desk("b", "bob")),
            area(
                "board",
                400,
                json!([
                    document("secret", "minutes.pdf", &format!("{FILES}/minutes-secret.pdf")),
                    sound("gong", "gong.mp3"),
                    members
                ])
            ),
            area(
                "lobby",
                600,
                json!([
                    document("open", "guide.pdf", &format!("{FILES}/guide-open.pdf")),
                    document("rules", "rules.pdf", &format!("{FILES}/rules-shared.pdf")),
                ])
            ),
        ]),
        json!({
            "mine": entity(10, json!([document("mine", "notes.pdf", &format!("{FILES}/notes-mine.pdf"))])),
            "bobs": entity(210, json!([document("bobs", "notes.pdf", &format!("{FILES}/notes-bobs.pdf"))])),
        }),
    );
    let annex = map(
        json!([area(
            "vault",
            0,
            json!([
                document("vault", "plans.pdf", &format!("{FILES}/plans-vault.pdf")),
                document("shared", "rules.pdf", &format!("{FILES}/rules-shared.pdf")),
                document("web", "page.pdf", "http://maps.test/page.pdf"),
                members
            ])
        )]),
        json!({}),
    );
    std::fs::create_dir_all(root.join("private/files")).unwrap();
    std::fs::create_dir_all(root.join("assets/sounds")).unwrap();
    std::fs::write(root.join("office.wam"), office.to_string()).unwrap();
    std::fs::write(root.join("annex.wam"), annex.to_string()).unwrap();
    for file in [
        "minutes-secret.pdf",
        "guide-open.pdf",
        "rules-shared.pdf",
        "notes-mine.pdf",
        "notes-bobs.pdf",
        "plans-vault.pdf",
    ] {
        std::fs::write(root.join("private/files").join(file), "original").unwrap();
    }
    std::fs::write(root.join("page.pdf"), "public").unwrap();
    std::fs::write(root.join("assets/sounds/gong-gong.mp3"), "original").unwrap();
}

struct Desk {
    root: tempfile::TempDir,
    maps: String,
    alice: Bot,
    inbox: Inbox,
    next: u32,
}

impl Desk {
    async fn open() -> Self {
        let root = tempfile::tempdir().unwrap();
        office(root.path());
        let (server, maps) = start_with(&[
            ("SECRET_KEY", "test"),
            ("STORAGE_DIRECTORY", root.path().to_str().unwrap()),
            ("ENABLE_MAP_EDITOR", "true"),
            ("MAP_EDITOR_ALLOW_ALL_USERS", "false"),
        ])
        .await;
        let token = create("test", Claims { identifier: "alice".into(), ..Default::default() });
        let (alice, inbox) = bot_with_ids(&server, ROOM, "Alice", 50, 50, token, "desk", "first").await;
        Self { root, maps, alice, inbox, next: 0 }
    }

    /// The command as the room accepted it, or the reason it refused it.
    async fn send(&mut self, message: E) -> Result<E, String> {
        self.next += 1;
        let id = format!("edit-{}", self.next);
        self.alice.send(edit(&id, message)).await.unwrap();
        let echo = self.inbox.expect(WAIT, |m| edit_echo(m).filter(|c| c.id == id).cloned()).await.unwrap();
        match echo.edit_map_message.unwrap().message.unwrap() {
            E::ErrorCommandMessage(error) => Err(error.reason),
            accepted => Ok(accepted),
        }
    }

    async fn place(&mut self, id: &str, properties: &[Value]) -> Result<E, String> {
        self.send(E::CreateEntityMessage(pb::CreateEntityMessage {
            id: id.into(),
            x: 20,
            y: 20,
            prefab_id: "chair".into(),
            collection_name: "office".into(),
            properties: properties.iter().map(json_to).collect(),
            ..Default::default()
        }))
        .await
    }

    async fn attach(&mut self, properties: &[Value]) -> Result<E, String> {
        self.send(E::ModifyEntityMessage(pb::ModifyEntityMessage {
            id: "mine".into(),
            modify_properties: Some(true),
            properties: properties.iter().map(json_to).collect(),
            ..Default::default()
        }))
        .await
    }

    async fn delete(&mut self, id: &str) -> Result<E, String> {
        self.send(E::DeleteEntityMessage(pb::DeleteEntityMessage { id: id.into() })).await
    }

    /// Waits until the files released by the previous edits are gone. One release ends before the next starts, so
    /// the second file proves that the release which removed the first one is over.
    async fn settle(&mut self) {
        for id in ["first", "second"] {
            let file = self.root.path().join(format!("private/files/spare-{id}.pdf"));
            std::fs::write(&file, "spare").unwrap();
            self.place("spare", &[document(id, "spare.pdf", "")]).await.unwrap();
            self.delete("spare").await.unwrap();
            tokio::time::timeout(WAIT, async {
                while file.exists() {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("an unused file should be removed with its property");
        }
    }

    async fn upload(&mut self, name: &str, property: &str, kind: pb::UploadedFileKind) -> Result<E, String> {
        self.send(E::UploadFileMessage(pb::UploadFileMessage {
            id: "upload".into(),
            name: name.into(),
            property_id: property.into(),
            kind: kind as i32,
            file: b"replaced".to_vec().into(),
            ..Default::default()
        }))
        .await
    }

    fn stored(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.root.path().join(path)).ok()
    }

    async fn download(&self, file: &str) -> reqwest::StatusCode {
        let claims = json!({"wamUrl":"http://maps.test/office.wam","tags":[],"exp":wa_server::jwt::now_secs()+60});
        let token = wa_server::jwt::sign("test", &claims);
        let url = format!("{}/private/files/{file}?token={token}", self.maps);
        reqwest::get(url).await.unwrap().status()
    }
}

fn refused(result: Result<E, String>, case: &str) {
    let reason = result.err().unwrap_or_else(|| panic!("{case} was accepted"));
    assert!(reason.contains("not allowed"), "{case}: {reason}");
}

#[tokio::test]
async fn a_desk_owner_cannot_attach_a_document_restricted_to_others() {
    let mut desk = Desk::open().await;
    let secret = format!("{FILES}/minutes-secret.pdf");
    refused(desk.place("copy", &[document("copy", "minutes.pdf", &secret)]).await, "a new entity");
    refused(desk.attach(&[document("copy", "minutes.pdf", &secret)]).await, "a changed entity");
    refused(desk.attach(&[document("mine", "notes.pdf", &secret)]).await, "a changed link");
    assert_eq!(desk.stored("private/files/minutes-copy.pdf"), None);
    assert_eq!(desk.download("minutes-secret.pdf").await, 403);
}

#[tokio::test]
async fn a_desk_owner_cannot_attach_a_document_of_another_map() {
    let mut desk = Desk::open().await;
    let plans = format!("{FILES}/plans-vault.pdf");
    refused(desk.place("copy", &[document("copy", "plans.pdf", &plans)]).await, "a copy");
    // Neither of these would copy the file: the property keeps the link it was sent with.
    refused(desk.place("same", &[document("vault", "plans.pdf", &plans)]).await, "the same property");
    refused(desk.place("renamed", &[document("other", "holiday.pdf", &plans)]).await, "another name");
    let relative = "/private//files/./plans%2Dvault.pdf";
    refused(desk.place("relative", &[document("other", "holiday.pdf", relative)]).await, "a relative link");
    assert_eq!(desk.stored("private/files/plans-copy.pdf"), None);
}

/// Only the link of a document opens its file. A property with the same name and ID, or a sound, does not.
#[tokio::test]
async fn a_property_that_opens_no_document_gives_no_right_to_attach_it() {
    let secret = format!("{FILES}/minutes-secret.pdf");
    let plans = format!("{FILES}/plans-vault.pdf");
    let linked_sound = |id: &str, link: &str| json!({"id":id,"type":"playAudio","audioName":"","audioLink":link});
    let mut accepted = Vec::new();
    for (kind, minutes, vault) in [
        ("name", document("secret", "minutes.pdf", ""), document("vault", "plans.pdf", "")),
        ("sound", linked_sound("secret", &secret), linked_sound("vault", &plans)),
    ] {
        let mut desk = Desk::open().await;
        desk.attach(&[minutes.clone(), vault.clone()]).await.unwrap();
        let copy = document("copy", "minutes.pdf", &secret);
        let results = [
            ("another entity", desk.place("reader", &[document("other", "holiday.pdf", &plans)]).await),
            ("the same property", desk.attach(&[minutes.clone(), document("vault", "plans.pdf", &plans)]).await),
            ("a copy", desk.attach(&[minutes, vault, copy]).await),
        ];
        for (case, result) in results {
            match result {
                Ok(_) => accepted.push(format!("{kind}: {case}")),
                Err(reason) => assert!(reason.contains("not allowed"), "{kind}: {case}: {reason}"),
            }
        }
        if desk.stored("private/files/minutes-copy.pdf").is_some() {
            accepted.push(format!("{kind}: the copied file"));
        }
    }
    assert_eq!(accepted, Vec::<String>::new());
}

#[tokio::test]
async fn a_desk_owner_attaches_the_documents_they_may_read() {
    let mut desk = Desk::open().await;
    let guide = document("guide", "guide.pdf", &format!("{FILES}/guide-open.pdf"));
    let notes = document("theirs", "notes.pdf", &format!("{FILES}/notes-bobs.pdf"));
    // This map opens the rules to everyone, whatever the other map does.
    let rules = document("ours", "rules.pdf", &format!("{FILES}/rules-shared.pdf"));
    desk.place("copies", &[guide, notes, rules, sound("bell", "gong.mp3")]).await.unwrap();
    assert_eq!(desk.stored("private/files/rules-ours.pdf").as_deref(), Some("original"));
    assert_eq!(desk.stored("private/files/guide-guide.pdf").as_deref(), Some("original"));
    assert_eq!(desk.stored("private/files/notes-theirs.pdf").as_deref(), Some("original"));

    desk.upload("cv.pdf", "cv", pb::UploadedFileKind::Document).await.unwrap();
    desk.attach(&[document("cv", "cv.pdf", "")]).await.unwrap();
    let cv = document("cv", "cv.pdf", &format!("{FILES}/cv-cv.pdf"));
    desk.attach(&[cv, document("web", "page.pdf", "http://maps.test/page.pdf")]).await.unwrap();
    assert_eq!(desk.stored("private/files/cv-cv.pdf").as_deref(), Some("replaced"));
    assert_eq!(desk.download("guide-guide.pdf").await, 200);
}

#[tokio::test]
async fn a_desk_owner_cannot_replace_the_files_of_others() {
    use pb::UploadedFileKind::{Document, Sound};
    let mut desk = Desk::open().await;
    let files = [
        ("minutes.pdf", "secret", Document, "private/files/minutes-secret.pdf"),
        ("guide.pdf", "open", Document, "private/files/guide-open.pdf"),
        ("gong.mp3", "gong", Sound, "assets/sounds/gong-gong.mp3"),
        ("notes.pdf", "bobs", Document, "private/files/notes-bobs.pdf"),
        ("plans.pdf", "vault", Document, "private/files/plans-vault.pdf"),
    ];
    for (name, property, kind, path) in files {
        refused(desk.upload(name, property, kind).await, path);
        assert_eq!(desk.stored(path).as_deref(), Some("original"), "{path}");
    }
    // Naming the same property on their own desk does not make the file theirs.
    desk.place("alias", &[document("secret", "minutes.pdf", ""), document("vault", "plans.pdf", "")]).await.unwrap();
    for (name, property, kind, path) in files {
        refused(desk.upload(name, property, kind).await, path);
        assert_eq!(desk.stored(path).as_deref(), Some("original"), "{path}");
    }
}

#[tokio::test]
async fn a_desk_owner_replaces_their_own_files() {
    let mut desk = Desk::open().await;
    desk.upload("notes.pdf", "mine", pb::UploadedFileKind::Document).await.unwrap();
    assert_eq!(desk.stored("private/files/notes-mine.pdf").as_deref(), Some("replaced"));
    // A file that no map uses yet, such as an upload whose property was never saved.
    std::fs::write(desk.root.path().join("private/files/draft-new.pdf"), "original").unwrap();
    desk.upload("draft.pdf", "new", pb::UploadedFileKind::Document).await.unwrap();
    assert_eq!(desk.stored("private/files/draft-new.pdf").as_deref(), Some("replaced"));
}

/// A property takes any name and ID, those of a file of someone else included. Removing it leaves that file alone.
#[tokio::test]
async fn a_desk_owner_cannot_remove_the_files_of_others() {
    let mut desk = Desk::open().await;
    let names = [
        document("secret", "minutes.pdf", ""),
        document("open", "guide.pdf", ""),
        document("bobs", "notes.pdf", ""),
        document("vault", "plans.pdf", ""),
        document("shared", "rules.pdf", ""),
        json!({"id":"gong","type":"playAudio","audioName":"gong.mp3","audioLink":""}),
    ];
    let files = [
        "private/files/minutes-secret.pdf",
        "private/files/guide-open.pdf",
        "private/files/notes-bobs.pdf",
        "private/files/plans-vault.pdf",
        "private/files/rules-shared.pdf",
        "assets/sounds/gong-gong.mp3",
    ];
    for case in ["a deleted entity", "removed properties", "renamed files"] {
        if case == "a deleted entity" {
            desk.place("alias", &names).await.unwrap();
            desk.delete("alias").await.unwrap();
        } else {
            desk.attach(&names).await.unwrap();
            let mut renamed = names.clone();
            for property in &mut renamed {
                let (field, name) =
                    if property["type"] == "openFile" { ("name", "x.pdf") } else { ("audioName", "x.mp3") };
                property[field] = name.into();
            }
            desk.attach(if case == "renamed files" { &renamed } else { &[] }).await.unwrap();
        }
        desk.settle().await;
        for file in files {
            assert_eq!(desk.stored(file).as_deref(), Some("original"), "{case}: {file}");
        }
    }
}

/// Older copies of a property share the file of the original, so only their link tells that they use it.
#[tokio::test]
async fn a_file_stays_while_another_map_links_to_it() {
    let mut desk = Desk::open().await;
    let playing = |link: &str| json!({"id":"copy","type":"playAudio","audioName":"","audioLink":link});
    let opening = |link: &str| document("copy", "copy.pdf", link);
    let cases = [
        ("assets/sounds/bell-a.mp3", playing("http://maps.test/assets/sounds/bell-a.mp3")),
        ("assets/sounds/team bell-b.mp3", playing("http://maps.test/assets/sounds/team%20bell-b.mp3")),
        ("assets/sounds/team bell-c.mp3", playing("http://maps.test/assets/sounds/team+bell-c.mp3")),
        ("assets/sounds/bell-d.mp3", playing("http://maps.test/assets//sounds/bell-d.mp3")),
        ("assets/sounds/bell-e.mp3", opening("http://maps.test/assets/sounds/bell-e.mp3")),
        ("private/files/plan-f.pdf", opening("http://maps.test/private/files//plan-f.pdf")),
        ("private/files/a+b-g.pdf", opening("http://maps.test/private/files/a+b-g.pdf")),
        ("private/files/50% off-h.pdf", opening("http://maps.test/private/files/50%25%20off-h.pdf")),
        ("private/files/50%%20off-i.pdf", opening("http://maps.test/private/files/50%%20off-i.pdf")),
    ];
    let mut names = Vec::new();
    for (i, (file, copy)) in cases.iter().enumerate() {
        std::fs::write(desk.root.path().join(file), "original").unwrap();
        let map = json!({"version":"2.1.0","mapUrl":"./office.tmj","entityCollections":[],"entities":{},
            "areas":[area("copies", 0, json!([copy]))]});
        std::fs::write(desk.root.path().join(format!("copy-{i}.wam")), map.to_string()).unwrap();
        let (stem, ext) = file.rsplit('/').next().unwrap().rsplit_once('.').unwrap();
        let (stem, id) = stem.rsplit_once('-').unwrap();
        let name = format!("{stem}.{ext}");
        names.push(match ext {
            "pdf" => document(id, &name, ""),
            _ => json!({"id":id,"type":"playAudio","audioName":name,"audioLink":""}),
        });
    }
    desk.place("alias", &names).await.unwrap();
    desk.delete("alias").await.unwrap();
    desk.settle().await;
    let lost: Vec<_> = cases.iter().map(|(file, _)| *file).filter(|file| desk.stored(file).is_none()).collect();
    assert_eq!(lost, Vec::<&str>::new());
}

/// The cleanup after a save holds the storage lock, so its cost must not grow with removed files times links.
#[tokio::test]
async fn removing_many_files_does_not_hold_up_the_next_edits() {
    let mut desk = Desk::open().await;
    let kept = "assets/sounds/bell-0.mp3";
    std::fs::write(desk.root.path().join(kept), "original").unwrap();
    let sounds = |link: fn(usize) -> String| -> Vec<Value> {
        (0..20_000)
            .map(|i| json!({"id":i.to_string(),"type":"playAudio","audioName":"bell.mp3","audioLink":link(i)}))
            .collect()
    };
    let mut linked = sounds(|i| format!("http://maps.test/assets/sounds/bell-{i}.mp3"));
    for property in &mut linked {
        property["audioName"] = "".into();
    }
    let map = json!({"version":"2.1.0","mapUrl":"./office.tmj","entityCollections":[],"entities":{},
        "areas":[area("jukebox", 0, linked.into())]});
    std::fs::write(desk.root.path().join("jukebox.wam"), map.to_string()).unwrap();
    desk.place("alias", &sounds(|_| String::new())).await.unwrap();
    desk.delete("alias").await.unwrap();
    desk.settle().await;
    assert_eq!(desk.stored(kept).as_deref(), Some("original"));
}
