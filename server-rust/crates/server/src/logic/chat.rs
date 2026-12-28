//! Serialize Matrix area membership changes per session so a late invite cannot outlive a leave.

use super::*;
use crate::matrix::Matrix;
use crate::session::Session;
use pb::answer_message::Answer;
use std::sync::Arc;
use tokio::sync::mpsc;

const ENTRY_ERROR: &str = "Error entering chat room area, try again later 🙏";

enum AreaAction {
    Enter { id: i32, room: String, chat_id: String },
    Leave(String),
}

/// Reserve a leave before admitting an entry. A slow Synapse must never block the game loop.
pub(super) struct AreaQueue {
    tx: mpsc::Sender<AreaAction>,
    leaves: HashMap<String, mpsc::OwnedPermit<AreaAction>>,
}

impl AreaQueue {
    fn enter(&mut self, id: i32, room: String, chat_id: String) -> Result<(), ()> {
        let entry = self.tx.try_reserve().map_err(|_| ())?;
        if let std::collections::hash_map::Entry::Vacant(slot) = self.leaves.entry(room.clone()) {
            slot.insert(self.tx.clone().try_reserve_owned().map_err(|_| ())?);
        }
        entry.send(AreaAction::Enter { id, room, chat_id });
        Ok(())
    }

    fn leave(&mut self, room: String) {
        if let Some(permit) = self.leaves.remove(&room) {
            permit.send(AreaAction::Leave(room));
        }
    }
}

impl Logic {
    pub(super) fn enter_chat_room_area(&mut self, id: i32, room: String) {
        let session = &self.parts_session;
        let (Some(chat_id), Some(matrix)) = (self.chat_id.clone().filter(|c| !c.is_empty()), &self.app.matrix) else {
            session.push(wire::answer_error(id, ENTRY_ERROR));
            return;
        };
        let actions = self.chat_areas.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel(64);
            tokio::spawn(track_memberships(matrix.clone(), session.clone(), rx));
            AreaQueue { tx, leaves: HashMap::new() }
        });
        if actions.enter(id, room, chat_id).is_err() {
            session.push(wire::answer_error(id, ENTRY_ERROR));
        }
    }

    pub(super) fn leave_chat_room_area(&mut self, room: String) {
        if let Some(actions) = &mut self.chat_areas {
            actions.leave(room);
        }
    }
}

async fn track_memberships(matrix: Arc<Matrix>, session: Arc<Session>, mut actions: mpsc::Receiver<AreaAction>) {
    let admin = session.info.tags.iter().any(|t| t == "admin");
    let mut invited = HashMap::<String, String>::new();
    while let Some(action) = actions.recv().await {
        if actions.is_closed() {
            break;
        }
        match action {
            AreaAction::Enter { id, room, chat_id } => {
                if invited.get(&room) != Some(&chat_id) {
                    if let Some(previous) = invited.remove(&room) {
                        leave(&matrix, &room, &previous).await;
                    }
                    if let Err(error) = matrix.invite(&chat_id, &room).await {
                        tracing::warn!(%room, %error, "could not invite a player into an area's chat room");
                        session.push(wire::answer_error(id, ENTRY_ERROR));
                        continue;
                    }
                    if admin && let Err(error) = matrix.promote(&chat_id, &room).await {
                        tracing::warn!(%room, %error, "could not make an admin moderator of an area's chat room");
                    }
                    invited.insert(room, chat_id);
                }
                session.push(wire::answer(id, Answer::EnterChatRoomAreaAnswer(pb::EnterChatRoomAreaAnswer {})));
            }
            AreaAction::Leave(room) => {
                if let Some(chat_id) = invited.remove(&room) {
                    leave(&matrix, &room, &chat_id).await;
                }
            }
        }
    }
    for (room, chat_id) in invited {
        leave(&matrix, &room, &chat_id).await;
    }
}

async fn leave(matrix: &Matrix, room: &str, chat_id: &str) {
    if let Err(error) = matrix.kick(chat_id, room).await {
        tracing::warn!(%room, %error, "could not kick a player out of an area's chat room");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn full_queue_keeps_a_leave_for_each_room_and_closes_on_disconnect() {
        let (tx, mut rx) = mpsc::channel(4);
        let mut queue = AreaQueue { tx, leaves: HashMap::new() };
        let enter = |queue: &mut AreaQueue, id| queue.enter(id, "room".into(), "@user:d".into());
        for id in 1..=3 {
            enter(&mut queue, id).unwrap();
        }
        assert!(enter(&mut queue, 4).is_err());
        queue.leave("room".into());
        queue.leave("room".into());
        drop(queue);
        for expected in 1..=3 {
            assert!(matches!(rx.recv().await, Some(AreaAction::Enter {id, ..}) if id == expected));
        }
        assert!(matches!(rx.recv().await, Some(AreaAction::Leave(_))));
        assert!(rx.recv().await.is_none());
    }
}
