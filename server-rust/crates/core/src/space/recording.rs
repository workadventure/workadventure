use super::Space;
use super::types::{SpaceEvent, SpaceSink, SpaceUserId, emit};
use crate::space_state::RecordingStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub session_id: String,
    pub recorder: SpaceUserId,
    /// Kept for the end of the recording, which may come after the recorder left.
    pub recorder_uuid: String,
    pub play_uri: String,
    pub status: RecordingStatus,
    pub egress_id: Option<String>,
    /// A stop asked while it was starting: done once it has started.
    stop_after_start: bool,
}

impl Recording {
    pub fn needs_stop_on_start(&self) -> bool {
        self.status == RecordingStatus::Starting && self.stop_after_start
    }
}

/// What to start: the egress of this space's room, into the recorder's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartEgress {
    pub session_id: String,
    pub recorder_uuid: String,
}

pub(super) const MEDIA_PROPERTIES: [&str; 3] = ["cameraState", "microphoneState", "screenSharingState"];

impl Space {
    pub fn recording_session(&self) -> Option<&Recording> {
        self.session.as_ref()
    }

    /// SpaceState.recording follows the session.
    pub(super) fn publish_recording(&mut self, sink: &mut impl SpaceSink) {
        let (recorder, status) = match &self.session {
            Some(r) => (Some(r.recorder.clone()), r.status),
            None => (None, RecordingStatus::Idle),
        };
        self.recording = self.session.is_some();
        self.update_state(sink, |s| {
            s.recording.recorder = recorder;
            s.recording.status = status;
            s.recording.recording = matches!(status, RecordingStatus::Recording | RecordingStatus::Stopping);
        });
    }

    /// startRecording: the space moves to LiveKit if needed, then the adapter starts the egress (Some). None:
    /// already started by that recorder. A room needs a publisher: without one, it fails.
    pub fn start_recording(
        &mut self,
        sender: &str,
        session_id: String,
        sink: &mut impl SpaceSink,
    ) -> Result<Option<StartEgress>, String> {
        let recorder = self.member(sender).ok_or("Unknown user")?;
        let (uuid, play_uri) = (recorder.uuid.clone(), recorder.play_uri.clone());
        if let Some(r) = &self.session {
            if r.recorder != sender
                || r.status == RecordingStatus::Stopping
                || (r.status == RecordingStatus::Starting && r.egress_id.is_some())
            {
                return Err(match r.status {
                    RecordingStatus::Starting => "Recording is already starting",
                    RecordingStatus::Stopping => "Recording is already stopping",
                    _ => "Recording already started",
                }
                .into());
            }
            return Ok(None);
        }
        self.session = Some(Recording {
            session_id: session_id.clone(),
            recorder: sender.to_owned(),
            recorder_uuid: uuid.clone(),
            play_uri,
            status: RecordingStatus::Starting,
            egress_id: None,
            stop_after_start: false,
        });
        self.publish_recording(sink);
        if !self.ensure_livekit(sink) || !self.room_open {
            self.session = None;
            self.publish_recording(sink);
            return Err("Failed to start recording".into());
        }
        Ok(Some(StartEgress { session_id, recorder_uuid: uuid }))
    }

    /// The egress call answered: its id, or the failure.
    pub fn egress_started(&mut self, session_id: &str, egress_id: Result<String, ()>, sink: &mut impl SpaceSink) {
        let Some(r) = self.session.as_mut().filter(|r| r.session_id == session_id) else { return };
        // A signed start webhook can beat the HTTP response, including a timeout.
        if r.egress_id.is_some() {
            return;
        }
        match egress_id {
            Ok(id) => {
                r.egress_id = Some(id);
            }
            Err(()) => {
                self.session = None;
                self.publish_recording(sink);
                self.evaluate(sink);
            }
        }
    }

    /// stopRecording by a user: only its recorder. Returns the egress to stop now, if any.
    pub fn stop_recording(&mut self, sender: &str, sink: &mut impl SpaceSink) -> Result<Option<String>, String> {
        let Some(r) = &mut self.session else { return Ok(None) };
        if r.recorder != sender {
            return Err("User is not the one recording".into());
        }
        Ok(self.stop_session(sink))
    }

    pub(super) fn stop_session(&mut self, sink: &mut impl SpaceSink) -> Option<String> {
        let r = self.session.as_mut()?;
        match r.status {
            RecordingStatus::Starting => {
                r.stop_after_start = true;
                None
            }
            RecordingStatus::Recording => {
                r.status = RecordingStatus::Stopping;
                let egress = r.egress_id.clone();
                self.publish_recording(sink);
                egress
            }
            _ => None,
        }
    }

    /// An end webhook or a newer session takes precedence over a late RPC failure.
    pub fn egress_stop_failed(&mut self, egress_id: &str, sink: &mut impl SpaceSink) {
        let Some(r) = self.session.as_mut() else { return };
        if r.status == RecordingStatus::Stopping && r.egress_id.as_deref() == Some(egress_id) {
            r.status = RecordingStatus::Recording;
            r.stop_after_start = false;
            self.publish_recording(sink);
        }
    }

    /// A stop the server decides (the recorder is gone, or the last publisher): the egress stops too.
    pub(super) fn server_stops_recording(&mut self, sink: &mut impl SpaceSink) {
        if let Some(egress) = self.stop_session(sink) {
            sink.emit(&[], SpaceEvent::StopEgress(&egress));
        }
    }

    /// The egress_started webhook. Returns the egress to stop if a stop was asked meanwhile.
    pub fn webhook_started(&mut self, session_id: &str, egress_id: &str, sink: &mut impl SpaceSink) -> Option<String> {
        let r = self.session.as_mut().filter(|r| r.session_id == session_id)?;
        if r.egress_id.as_deref().is_some_and(|e| e != egress_id) {
            return None;
        }
        r.egress_id = Some(egress_id.to_owned());
        if r.status != RecordingStatus::Starting {
            return None;
        }
        r.status = RecordingStatus::Recording;
        let stop = r.stop_after_start;
        self.publish_recording(sink);
        if stop { self.stop_session(sink) } else { None }
    }

    /// The recorder treats idle as success. Notify it of a failed capture before publishing idle,
    /// even if the failure arrived in response to a requested stop.
    pub fn webhook_ended(&mut self, session_id: &str, failed: bool, sink: &mut impl SpaceSink) -> Option<Recording> {
        let r = self.session.take_if(|r| r.session_id == session_id)?;
        if failed {
            self.warn_recorder(&r, sink);
        }
        self.publish_recording(sink);
        if !failed && r.status != RecordingStatus::Stopping && !r.needs_stop_on_start() {
            self.warn_recorder(&r, sink);
        }
        self.evaluate(sink);
        Some(r)
    }

    fn warn_recorder(&self, recording: &Recording, sink: &mut impl SpaceSink) {
        if let Some(member) = self.member(&recording.recorder) {
            emit(sink, &[recording.recorder.as_str()], SpaceEvent::RecordingUnexpectedlyStopped(member));
        }
    }
}
