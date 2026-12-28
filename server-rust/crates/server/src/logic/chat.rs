//! Serialize Matrix area membership changes per session so a late invite cannot outlive a leave.

use super::*;
use crate::matrix::Matrix;
use crate::session::Session;
use pb::answer_message::Answer;
use std::sync::Arc;
use tokio::sync::mpsc;

const ENTRY_ERROR: &str = "Error entering chat room area, try again later 🙏";

pub(super) enum AreaAction {
    Enter { id: i32, room: String, chat_id: String },
    Leave(String),
}

impl Logic {
    pub(super) fn enter_chat_room_area(&mut self, id: i32, room: String) {
        let session = &self.parts_session;
        let (Some(chat_id), Some(matrix)) = (self.chat_id.clone().filter(|c| !c.is_empty()), &self.app.matrix) else {
            session.push(wire::answer_error(id, ENTRY_ERROR));
            return;
        };
        let actions = self.chat_areas.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel(32);
            tokio::spawn(track_memberships(matrix.clone(), session.clone(), rx));
            tx
        });
        if actions.try_send(AreaAction::Enter { id, room, chat_id }).is_err() {
            session.push(wire::answer_error(id, ENTRY_ERROR));
        }
    }

    pub(super) async fn leave_chat_room_area(&self, room: String) {
        if let Some(actions) = &self.chat_areas {
            // Apply backpressure instead of dropping a leave when the queue is full.
            let _ = actions.send(AreaAction::Leave(room)).await;
        }
    }
}

async fn track_memberships(matrix: Arc<Matrix>, session: Arc<Session>, mut actions: mpsc::Receiver<AreaAction>) {
    let admin = session.info.tags.iter().any(|t| t == "admin");
    let mut invited = HashMap::<String, String>::new();
    while let Some(action) = actions.recv().await {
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
