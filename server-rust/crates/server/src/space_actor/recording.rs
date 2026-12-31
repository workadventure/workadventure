//! Recording RPCs and the handoff to LiveKit webhooks after a space closes.

use std::collections::HashMap;
use std::sync::Arc;

use wa_core::space::{Space, StartEgress};
use wa_proto::messages as pb;

use super::{MAILBOX, Media, Out, Recipient, SpaceCmd};
use crate::AppState;
use crate::livekit::{self, Livekit};
use crate::wire;

#[derive(Clone)]
pub(crate) struct PendingRecording {
    recording: wa_core::space::Recording,
    livekit: Livekit,
    pub(super) handoff: RecordingHandoff,
}

// The RPC can supply an ID before LiveKit confirms the start. Only the signed
// start and the actor handoff together authorize a deferred stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecordingHandoff {
    Attached,
    StartConfirmed,
    StopOnStart,
    Detached,
}

impl PendingRecording {
    fn confirm_start(&mut self, app: &AppState) {
        match self.handoff {
            RecordingHandoff::Attached => self.handoff = RecordingHandoff::StartConfirmed,
            RecordingHandoff::StopOnStart => self.dispatch_stop(app),
            RecordingHandoff::StartConfirmed | RecordingHandoff::Detached => {}
        }
    }

    fn dispatch_stop(&mut self, app: &AppState) {
        self.handoff = RecordingHandoff::Detached;
        let id = self.recording.egress_id.clone().expect("confirmed start has an egress ID");
        let livekit = self.livekit.clone();
        app.spawn_recording_task(async move {
            stop_egress(Some(livekit), &id).await;
        });
    }
}

pub(crate) fn retain_pending_recording(
    app: &AppState,
    key: &str,
    space: &wa_core::space::Space,
    livekit: Option<&Livekit>,
) {
    if let (Some(recording), Some(livekit)) = (space.recording_session().cloned(), livekit.cloned()) {
        app.recording_webhooks.insert(
            (key.to_owned(), recording.session_id.clone()),
            PendingRecording { recording, livekit, handoff: RecordingHandoff::Attached },
        );
    }
}

/// A detached recording can still report its final files. Bound the lifetime
/// of its per-world credentials if the worker never reports completion.
pub(crate) fn detach_recording(
    app: &AppState,
    key: &str,
    recording: &wa_core::space::Recording,
    delay: std::time::Duration,
) -> Option<tokio::task::JoinHandle<()>> {
    let index = (key.to_owned(), recording.session_id.clone());
    {
        let mut pending = app.recording_webhooks.get_mut(&index)?;
        match pending.handoff {
            RecordingHandoff::StopOnStart | RecordingHandoff::Detached => return None,
            RecordingHandoff::StartConfirmed if recording.needs_stop_on_start() => pending.dispatch_stop(app),
            RecordingHandoff::Attached if recording.needs_stop_on_start() => {
                pending.handoff = RecordingHandoff::StopOnStart
            }
            _ => pending.handoff = RecordingHandoff::Detached,
        }
    }
    let registry = Arc::downgrade(&app.recording_webhooks);
    Some(tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        if let Some(pending) = registry.upgrade() {
            pending.remove(&index);
        }
    }))
}

/// Only the matching recording may change a space. A delayed completion can still
/// notify Admin after the space has gone away.
pub(crate) enum EgressChange {
    Started(String),
    Ended { failed: bool },
    Ignored,
}

pub(crate) fn recording_webhook(
    app: &AppState,
    key: &str,
    session_id: &str,
    auth: &str,
    body: &[u8],
) -> Result<EgressChange, axum::http::StatusCode> {
    use axum::http::StatusCode;
    use dashmap::mapref::entry::Entry;
    use livekit_api::webhooks::WebhookError;

    let index = (key.to_owned(), session_id.to_owned());
    let Some(lk) = app.recording_webhooks.get(&index).map(|entry| entry.livekit.clone()) else {
        return Ok(EgressChange::Ignored);
    };
    let event = livekit::verify_webhook(&lk, auth, body).map_err(|error| {
        tracing::warn!(%error, "egress webhook refused");
        match error {
            WebhookError::InvalidData(_) => StatusCode::BAD_REQUEST,
            WebhookError::InvalidAuth(_) | WebhookError::InvalidSignature | WebhookError::InvalidBase64(_) => {
                StatusCode::UNAUTHORIZED
            }
        }
    })?;
    let ended = match event["event"].as_str() {
        Some("egress_started") => false,
        Some("egress_ended") => true,
        _ => return Ok(EgressChange::Ignored),
    };
    let info = livekit::field(&event, "egressInfo", "egress_info");
    let id = livekit::field(info, "egressId", "egress_id")
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let room = livekit::field(info, "roomName", "room_name")
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(StatusCode::BAD_REQUEST)?;
    if room != livekit::room_name(key) {
        return Ok(EgressChange::Ignored);
    }

    // The webhook and the start RPC can arrive in either order. Bind the first ID
    // and consume the entry exactly once, even if the actor is shutting down.
    let Entry::Occupied(mut pending) = app.recording_webhooks.entry(index) else {
        return Ok(EgressChange::Ignored);
    };
    let expected = &mut pending.get_mut().recording.egress_id;
    if expected.as_deref().is_some_and(|known| known != id) {
        return Ok(EgressChange::Ignored);
    }
    if !ended {
        *expected = Some(id.to_owned());
        pending.get_mut().confirm_start(app);
        return Ok(EgressChange::Started(id.to_owned()));
    }
    let recording = pending.remove().recording;
    if let Some(admin) = app.admin.clone().filter(|a| a.has("api/recordings/events")) {
        let event = recording_event(&recording, id, info);
        let observability = app.observability.clone();
        app.spawn_recording_task(async move {
            if let Err(message) = admin.recording_ended(event).await {
                tracing::error!(%message, "recording notification failed");
                observability.capture_back_error(crate::error::ErrorReport::new(
                    "RecordingDeliveryError",
                    message,
                    "back.recording.ended",
                ));
            }
        });
    }
    Ok(EgressChange::Ended { failed: capture_failed(info) })
}

type RecordingWaiter = (std::sync::Weak<dyn Recipient>, i32);

/// Each RPC resolves all queries that joined it, without keeping disconnected sessions alive.
#[derive(Default)]
pub(super) struct RecordingQueries(HashMap<String, Vec<RecordingWaiter>>);

impl RecordingQueries {
    pub(super) fn pending(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub(super) fn wait(&mut self, key: &str, session: &Arc<dyn Recipient>, query_id: i32) {
        Self::enqueue(self.0.entry(key.to_owned()).or_default(), session, query_id);
    }

    /// Only join a live RPC. Once it answers, the same ID must not create a new queue.
    pub(super) fn join(&mut self, key: &str, session: &Arc<dyn Recipient>, query_id: i32) -> bool {
        let Some(pending) = self.0.get_mut(key) else { return false };
        Self::enqueue(pending, session, query_id);
        true
    }

    fn enqueue(pending: &mut Vec<RecordingWaiter>, session: &Arc<dyn Recipient>, query_id: i32) {
        if pending.len() >= MAILBOX {
            session.push(wire::answer_error(query_id, "Too many pending recording queries"));
        } else {
            pending.push((Arc::downgrade(session), query_id));
        }
    }

    pub(super) fn transfer(&mut self, session_id: &str, stops: &mut Self, egress_id: &str) {
        if let Some(waiting) = self.0.remove(session_id) {
            stops.0.entry(egress_id.to_owned()).or_default().extend(waiting);
        }
    }

    pub(super) fn finish(&mut self, key: &str, error: Option<&str>) {
        if let Some(waiting) = self.0.remove(key) {
            Self::reply(waiting, error);
        }
    }

    pub(super) fn close(&mut self) {
        for (_, waiting) in self.0.drain() {
            Self::reply(waiting, Some("Space closed"));
        }
    }

    fn reply(waiting: Vec<RecordingWaiter>, error: Option<&str>) {
        for (session, id) in waiting {
            if let Some(session) = session.upgrade() {
                session.push(match error {
                    Some(e) => wire::answer_error(
                        id,
                        format!("Error received from the back: Error while handling query : {e}}}"),
                    ),
                    None => wire::answer(id, pb::answer_message::Answer::SpaceStateAnswer(pb::SpaceStateAnswer {})),
                });
            }
        }
    }
}

impl Out<'_> {
    pub(super) fn start_egress(&mut self, app: &AppState, key: &str, space: &Space, plan: StartEgress) {
        retain_pending_recording(app, key, space, self.media.livekit.as_ref());
        if !self.media.ready && self.media.opening.is_none() {
            self.change_room(true);
        }
        let opening = self.media.opening.clone();
        let call = self.media.egress_calls.subscribe();
        let (lk, me) = (self.media.livekit.clone(), self.media.replies.upgrade());
        let (http, room, key) = (self.media.http.clone(), self.media.room.clone(), key.to_owned());
        let webhooks = app.recording_webhooks.clone();
        let s3 = livekit::s3_upload(&app.config);
        let webhook = app.config.recording_webhook_url.clone();
        app.spawn_recording_task(async move {
            let result = match (lk, webhook, opening) {
                (Some(lk), Some(mut hook), Some(opening)) => {
                    hook.query_pairs_mut()
                        .append_pair("space", &key)
                        .append_pair("recordingSessionId", &plan.session_id);
                    let stamp = crate::clock::iso_now()[..19].to_owned();
                    let body = livekit::composite_egress(
                        &room,
                        &plan.recorder_uuid,
                        &stamp,
                        &plan.session_id,
                        hook.as_str(),
                        &lk.key,
                        s3,
                    );
                    // As startRecording awaits createRoomPromise: the egress needs the room.
                    match opening.await {
                        Ok(()) => lk.start_composite_egress(&http, body).await,
                        Err(e) => Err(e),
                    }
                }
                _ => Err("PLAY_URL and LiveKit are needed to record".to_owned()),
            };
            drop(call);
            let index = (key, plan.session_id.clone());
            if let Ok(id) = &result {
                if let Some(mut pending) = webhooks.get_mut(&index) {
                    pending.recording.egress_id.get_or_insert_with(|| id.clone());
                }
            } else {
                webhooks.remove_if(&index, |_, pending| pending.recording.egress_id.is_none());
            }
            if let Some(me) = me {
                let _ = me.send(SpaceCmd::EgressAnswer { session_id: plan.session_id, result }).await;
            }
        });
    }
}

async fn request_egress_stop(livekit: &Livekit, egress_id: &str) -> Result<(), String> {
    let Err(error) = livekit.stop_egress(egress_id).await else { return Ok(()) };
    let message = error.to_ascii_uppercase();
    if ["EGRESS_COMPLETE", "EGRESS_FAILED", "EGRESS_ABORTED", "EGRESS_LIMIT_REACHED"]
        .iter()
        .any(|status| message.contains(status))
    {
        Ok(())
    } else {
        Err(error)
    }
}

impl Media {
    /// stopEgress, off the actor; a recording that already ended is not an error.
    pub(super) fn stop_egress(&mut self, egress_id: &str) {
        // A server-initiated stop can also acquire waiters before the RPC returns.
        self.stops.0.entry(egress_id.to_owned()).or_default();
        let call = self.egress_calls.subscribe();
        let replies = self.replies.upgrade();
        let livekit = self.livekit.clone();
        let egress_id = egress_id.to_owned();
        crate::spawn_recording_task(self.recording_shutdown.subscribe(), async move {
            let success = stop_egress(livekit, &egress_id).await;
            drop(call);
            if let Some(tx) = replies {
                let _ = tx.send(SpaceCmd::EgressStopAnswer { egress_id, success }).await;
            }
        });
    }
}

async fn stop_egress(lk: Option<Livekit>, egress_id: &str) -> bool {
    let success = match lk {
        Some(lk) => matches!(
            tokio::time::timeout(std::time::Duration::from_secs(60), request_egress_stop(&lk, egress_id)).await,
            Ok(Ok(()))
        ),
        None => false,
    };
    if !success {
        tracing::warn!(%egress_id, "could not stop a recording");
    }
    success
}

fn egress_status(info: &serde_json::Value) -> Option<&str> {
    let status = &info["status"];
    status.as_str().or_else(|| {
        let code = i32::try_from(status.as_i64()?).ok()?;
        Some(livekit_protocol::EgressStatus::try_from(code).ok()?.as_str_name())
    })
}

pub(super) fn capture_failed(info: &serde_json::Value) -> bool {
    matches!(egress_status(info), Some("EGRESS_FAILED" | "EGRESS_ABORTED"))
}

/// RecordingEventPayload: the end of an egress, its files and times as LiveKit reports them (nanoseconds).
pub(crate) fn recording_event(
    r: &wa_core::space::Recording,
    egress_id: &str,
    info: &serde_json::Value,
) -> serde_json::Value {
    let ns = |v: &serde_json::Value| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0);
    let iso = |v: &serde_json::Value| -> serde_json::Value {
        let ms = ns(v) / 1_000_000;
        if ms <= 0 { serde_json::Value::Null } else { crate::clock::iso_at(ms as u64).into() }
    };
    // Older LiveKit workers use the single file result instead of fileResults.
    let results = match livekit::field(info, "fileResults", "file_results").as_array() {
        Some(files) if !files.is_empty() => files.as_slice(),
        _ if info["file"].is_object() => std::slice::from_ref(&info["file"]),
        _ => &[],
    };
    let files: Vec<serde_json::Value> = results
        .iter()
        .map(|file| {
            serde_json::json!({
                "filename": file["filename"].as_str().unwrap_or_default(),
                "sizeBytes": ns(&file["size"]),
                "durationSeconds": (ns(&file["duration"]) as f64 / 1e9).round() as i64,
            })
        })
        .collect();
    let error = info["error"].as_str().filter(|e| !e.is_empty());
    serde_json::json!({
        "phase": "ended",
        "status": egress_status(info).unwrap_or_default(),
        "egressId": egress_id,
        "recordingSessionId": r.session_id,
        "playUri": r.play_uri,
        "recorder": {"uuid": r.recorder_uuid, "spaceUserId": r.recorder},
        "startedAt": iso(livekit::field(info, "startedAt", "started_at")),
        "endedAt": iso(livekit::field(info, "endedAt", "ended_at")),
        "error": error,
        "files": files,
    })
}
