//! Serialize Matrix area membership changes per session so a late invite cannot outlive a leave.

use super::*;
use crate::matrix::{Matrix, Membership};
use crate::session::Session;
use pb::answer_message::Answer;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

const ENTRY_ERROR: &str = "Error entering chat room area, try again later 🙏";

enum AreaAction {
    Enter { id: i32, room: String, chat_id: String, rejected: oneshot::Sender<()> },
    Leave(String),
}

struct LeaveSlot {
    permit: mpsc::OwnedPermit<AreaAction>,
    rejected: oneshot::Receiver<()>,
}

/// Reserve a leave before admitting an entry. A slow Synapse must never block the game loop.
pub(super) struct AreaQueue {
    tx: mpsc::Sender<AreaAction>,
    leaves: HashMap<String, LeaveSlot>,
}

impl AreaQueue {
    fn enter(&mut self, id: i32, room: String, chat_id: String) -> Result<(), ()> {
        // Only the most recent attempt for a room can release its reserved leave.
        self.leaves.retain(|_, slot| slot.rejected.try_recv().is_err());
        let entry = self.tx.try_reserve().map_err(|_| ())?;
        let (rejected, outcome) = oneshot::channel();
        match self.leaves.entry(room.clone()) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                let permit = self.tx.clone().try_reserve_owned().map_err(|_| ())?;
                slot.insert(LeaveSlot { permit, rejected: outcome });
            }
            std::collections::hash_map::Entry::Occupied(mut slot) => slot.get_mut().rejected = outcome,
        }
        entry.send(AreaAction::Enter { id, room, chat_id, rejected });
        Ok(())
    }

    fn leave(&mut self, room: String) {
        if let Some(slot) = self.leaves.remove(&room) {
            slot.permit.send(AreaAction::Leave(room));
        }
    }
}

impl Logic {
    pub(super) fn enter_chat_room_area(&mut self, id: i32, room: String) {
        let session = &self.parts_session;
        let (Some(chat_id), Some(matrix)) = (self.matrix_chat_id.clone().filter(|c| !c.is_empty()), &self.app.matrix)
        else {
            session.push(wire::answer_error(id, ENTRY_ERROR));
            return;
        };
        let actions = self.chat_areas.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel(64);
            tokio::spawn(track_memberships(matrix.clone(), session.clone(), self.room.downgrade(), rx));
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

/// Only the areas of the session's own map open a chat room. A weak handle lets an empty room end meanwhile.
async fn opens_chat_room(room: &mpsc::WeakSender<RoomCmd>, session: &Arc<Session>, chat_room: &str) -> bool {
    let Some(room) = room.upgrade() else { return false };
    let (reply, answer) = oneshot::channel();
    let query = RoomCmd::OpensChatRoom { session: session.clone(), chat_room: chat_room.to_owned(), reply };
    room.send(query).await.is_ok() && answer.await == Ok(true)
}

async fn track_memberships(
    matrix: Arc<Matrix>,
    session: Arc<Session>,
    map: mpsc::WeakSender<RoomCmd>,
    mut actions: mpsc::Receiver<AreaAction>,
) {
    let mut invited = HashMap::<String, Membership>::new();
    while let Some(action) = actions.recv().await {
        if actions.is_closed() {
            break;
        }
        match action {
            AreaAction::Enter { id, room, chat_id, rejected } => {
                let allowed = opens_chat_room(&map, &session, &room).await;
                if !allowed || invited.get(&room).map(|member| &member.user) != Some(&chat_id) {
                    if let Some(previous) = invited.remove(&room) {
                        matrix.leave_area(&room, previous).await;
                    }
                    if session.is_disconnecting() {
                        break;
                    }
                    let entry = if allowed {
                        matrix.enter_area(&room, chat_id, &session).await
                    } else {
                        Err("no area of this map opens this chat room to the user".to_owned())
                    };
                    match entry {
                        Ok(member) => {
                            invited.insert(room, member);
                        }
                        Err(error) => {
                            tracing::warn!(%room, %error, "could not enter the chat area");
                            let _ = rejected.send(());
                            session.push(wire::answer_error(id, ENTRY_ERROR));
                            continue;
                        }
                    }
                }
                session.push(wire::answer(id, Answer::EnterChatRoomAreaAnswer(pb::EnterChatRoomAreaAnswer {})));
            }
            AreaAction::Leave(room) => {
                if let Some(member) = invited.remove(&room) {
                    matrix.leave_area(&room, member).await;
                }
            }
        }
    }
    for (room, member) in invited {
        matrix.leave_area(&room, member).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejected_entries_release_only_their_own_leave_slots() {
        let (tx, mut rx) = mpsc::channel(3);
        let mut queue = AreaQueue { tx, leaves: HashMap::new() };
        for id in 0..64 {
            queue.enter(id, format!("!room{id}:d"), "@user:d".into()).unwrap();
            let Some(AreaAction::Enter { rejected, .. }) = rx.recv().await else { panic!() };
            rejected.send(()).unwrap();
        }
        queue.enter(64, "room".into(), "@user:d".into()).unwrap();
        queue.enter(65, "room".into(), "@user:d".into()).unwrap();
        let Some(AreaAction::Enter { rejected, .. }) = rx.recv().await else { panic!() };
        assert!(rejected.send(()).is_err());
        assert!(queue.enter(66, "other".into(), "@user:d".into()).is_err());
        queue.leave("room".into());
        assert!(matches!(rx.recv().await, Some(AreaAction::Enter { id: 65, .. })));
        assert!(matches!(rx.recv().await, Some(AreaAction::Leave(_))));
    }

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
