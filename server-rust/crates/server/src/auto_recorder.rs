//! The space actor owns one recorder when the world and recording bucket opt in.
//! A meeting follows analytics, independently of user-initiated composite recordings.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::future::join_all;
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use wa_core::meetings::{OpenedSession, iso_at};
use wa_core::space::SpaceUser;
use wa_proto::messages::MicrophoneTrackPublishedMessage;

use crate::AppState;
use crate::livekit::{self, EgressFile, Livekit, MicrophoneOutput};
use crate::redis_store::now_ms;
use crate::s3::Bucket;

pub(crate) struct AutoRecorder {
    world: String,
    room: String,
    livekit: Livekit,
    bucket: Bucket,
    upload: livekit_protocol::S3Upload,
    microphones: Vec<Microphone>,
    meeting: Option<Meeting>,
    shutdown: watch::Receiver<bool>,
}

#[derive(Clone)]
struct Microphone {
    identity: String,
    speaker: String,
    publication: MicrophoneTrackPublishedMessage,
}

struct Meeting {
    session: OpenedSession,
    folder: String,
    active: HashMap<String, Active>,
    file_counts: HashMap<String, usize>,
    recordings: Vec<JoinHandle<Option<StartedTrack>>>,
}

struct Active {
    track_sid: String,
    // Dropping the sender stops the egress, even if LiveKit hasn't returned its ID yet.
    stop: oneshot::Sender<()>,
}

struct StartedTrack {
    recording: Recording,
    stop: JoinHandle<()>,
}

struct Recording {
    file: String,
    mic: Microphone,
    requested_at_ms: u64,
    egress_id: String,
}

fn segment(value: &str) -> String {
    let mut out = String::new();
    let mut replacing = false;
    for c in value.chars() {
        if out.len() == 100 {
            break;
        }
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
            out.push(c);
            replacing = false;
        } else if !replacing {
            out.push('_');
            replacing = true;
        }
    }
    if matches!(out.as_str(), "" | "." | "..") { "_".into() } else { out }
}

fn folder(world: &str, session: &OpenedSession) -> String {
    let room = reqwest::Url::parse(&session.room_id)
        .ok()
        .and_then(|url| url.path().rsplit('/').find(|s| !s.is_empty()).map(segment))
        .unwrap_or_else(|| "_".into());
    let date = iso_at(session.opened_at_ms);
    format!("auto-recordings/{}/{room}/{}/{}", segment(world), &date[..10], session.event_id)
}

impl AutoRecorder {
    pub(crate) fn new(app: &AppState, world: String, room: String, livekit: Livekit, bucket: Bucket) -> Self {
        Self {
            world,
            room,
            livekit,
            bucket,
            upload: livekit::s3_upload(&app.config),
            microphones: Vec::new(),
            meeting: None,
            shutdown: app.recording_shutdown.subscribe(),
        }
    }

    pub(crate) fn session_changed(&mut self, session: Option<&OpenedSession>) {
        let session = session.filter(|s| matches!(s.kind.as_str(), "bubble" | "area"));
        if self.meeting.as_ref().map(|m| &m.session.event_id) == session.map(|s| &s.event_id) {
            return;
        }
        if let Some(meeting) = self.meeting.take() {
            meeting.close(self.world.clone(), self.livekit.clone(), self.bucket.clone(), self.shutdown.clone());
        }
        let Some(session) = session else { return };
        let mut meeting = Meeting::new(&self.world, session);
        for mic in &self.microphones {
            meeting.record(mic, &self.room, &self.livekit, &self.upload, self.shutdown.clone());
        }
        self.meeting = Some(meeting);
    }

    pub(crate) fn microphone_published(&mut self, user: &SpaceUser, publication: MicrophoneTrackPublishedMessage) {
        let mic = Microphone { identity: user.space_user_id.clone(), speaker: user.uuid.clone(), publication };
        if let Some(meeting) = &mut self.meeting {
            meeting.record(&mic, &self.room, &self.livekit, &self.upload, self.shutdown.clone());
        }
        if let Some(previous) = self.microphones.iter_mut().find(|m| m.identity == mic.identity) {
            *previous = mic;
        } else {
            self.microphones.push(mic);
        }
    }

    pub(crate) fn user_left(&mut self, id: &str) {
        self.microphones.retain(|m| m.identity != id);
        if let Some(meeting) = &mut self.meeting {
            meeting.active.remove(id);
        }
    }
}

impl Meeting {
    fn new(world: &str, session: &OpenedSession) -> Self {
        Self {
            session: session.clone(),
            folder: folder(world, session),
            active: HashMap::new(),
            file_counts: HashMap::new(),
            recordings: Vec::new(),
        }
    }

    fn recording_file(&mut self, speaker: &str, requested_at_ms: u64) -> String {
        // Multiple publications can start in the same millisecond when a meeting opens.
        let stem = format!("{}-{requested_at_ms}", segment(speaker));
        let count = self.file_counts.entry(stem.clone()).or_default();
        *count += 1;
        if *count == 1 { format!("{}/{stem}.ogg", self.folder) } else { format!("{}/{stem}_{count}.ogg", self.folder) }
    }

    fn subscribe(&mut self, mic: &Microphone) -> Option<oneshot::Receiver<()>> {
        let track_sid = &mic.publication.track_sid;
        if self.active.get(&mic.identity).is_some_and(|a| a.track_sid == *track_sid && !a.stop.is_closed()) {
            return None;
        }
        let (stop, receiver) = oneshot::channel();
        self.active.insert(mic.identity.clone(), Active { track_sid: track_sid.clone(), stop });
        Some(receiver)
    }

    fn record(
        &mut self,
        mic: &Microphone,
        room: &str,
        livekit: &Livekit,
        upload: &livekit_protocol::S3Upload,
        guard: watch::Receiver<bool>,
    ) {
        let Some(stop) = self.subscribe(mic) else { return };
        let requested_at_ms = now_ms();
        let file = self.recording_file(&mic.speaker, requested_at_ms);
        let (mic, room, livekit, upload) = (mic.clone(), room.to_owned(), livekit.clone(), upload.clone());
        self.recordings.push(tokio::spawn(async move {
            let egress_id =
                match livekit.start_track_egress(&room, &mic.identity, &mic.publication.track_sid, &file, upload).await
                {
                    Ok(id) => id,
                    Err(error) => {
                        tracing::warn!(%error, "Could not start microphone recording");
                        return None;
                    }
                };
            // Stopping is independent of collecting metadata. Even a start that completes
            // after the manifest deadline still needs to stop its egress.
            let recording = Recording { file, mic, requested_at_ms, egress_id: egress_id.clone() };
            let stop = crate::spawn_recording_task(guard, async move {
                let _ = stop.await;
                if let Err(error) = livekit.stop_egress(&egress_id).await {
                    tracing::debug!(%error, "Microphone egress may have ended with the track");
                }
            });
            Some(StartedTrack { recording, stop })
        }));
    }

    fn close(self, world: String, livekit: Livekit, bucket: Bucket, mut shutdown: watch::Receiver<bool>) {
        drop(self.active);
        if self.recordings.is_empty() {
            return;
        }
        let ended_at_ms = now_ms();
        tokio::spawn(async move {
            // Normal closes allow LiveKit time to report timings. Shutdown has a shorter shared deadline.
            let _ = tokio::time::timeout(Duration::from_secs(30), shutdown.wait_for(|closing| *closing)).await;
            let lookup = |task: JoinHandle<Option<StartedTrack>>| async {
                // A timeout detaches the task so a late start can still be stopped.
                let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
                let Ok(result) = tokio::time::timeout_at(deadline, task).await else {
                    tracing::warn!("Microphone recording did not finish before the manifest deadline");
                    return None;
                };
                let StartedTrack { recording, stop } = match result {
                    Ok(recording) => recording?,
                    Err(error) => {
                        tracing::warn!(%error, "Microphone recording task failed");
                        return None;
                    }
                };
                // On shutdown give LiveKit a moment to finalize the file. A slow stop
                // continues in the background and cannot erase an acknowledged track.
                let stop_deadline = deadline.min(tokio::time::Instant::now() + Duration::from_secs(1));
                if tokio::time::timeout_at(stop_deadline, stop).await.is_err() {
                    tracing::warn!(egress_id = %recording.egress_id, "Microphone stop still pending at manifest lookup");
                }
                let output = recording.output(&livekit, shutdown.clone());
                let timing = match tokio::time::timeout(Duration::from_secs(10), output).await {
                    Ok(Ok(MicrophoneOutput::Failed)) => {
                        tracing::warn!(egress_id = %recording.egress_id, "Microphone egress failed without a file");
                        return None;
                    }
                    Ok(Ok(MicrophoneOutput::Finished(timing))) => timing,
                    _ => {
                        tracing::warn!(egress_id = %recording.egress_id, "Could not confirm microphone file timing");
                        None
                    }
                };
                Some(recording.track(self.session.opened_at_ms, timing))
            };
            let tracks: Vec<_> =
                join_all(self.recordings.into_iter().map(lookup)).await.into_iter().flatten().collect();
            if tracks.is_empty() {
                return;
            }
            let manifest = json!({
                "meetingId": self.session.event_id, "world": world, "room": self.session.room_id,
                "kind": self.session.kind, "startedAt": iso_at(self.session.opened_at_ms),
                "endedAt": iso_at(ended_at_ms), "tracks": tracks,
            });
            if let Err(error) = bucket.write_manifest(&format!("{}/manifest.json", self.folder), &manifest).await {
                tracing::warn!(%error, "Could not write microphone recording manifest");
            }
        });
    }
}

impl Recording {
    async fn output(&self, livekit: &Livekit, mut shutdown: watch::Receiver<bool>) -> Result<MicrophoneOutput, String> {
        // A short bubble can close before the worker finds the microphone. Its
        // track lookup timeout can coincide with our 30-second manifest delay.
        loop {
            let output = livekit.microphone_output(&self.egress_id).await?;
            if output != MicrophoneOutput::Pending {
                return Ok(output);
            }
            tokio::select! {
                _ = shutdown.wait_for(|closing| *closing) => return Ok(output),
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
        }
    }

    fn track(&self, opened_at_ms: u64, timing: Option<EgressFile>) -> Value {
        let started = timing.as_ref().map_or(self.requested_at_ms, |f| f.started_at_ms.max(0) as u64);
        let publication = &self.mic.publication;
        json!({
            "file":self.file, "speaker":self.mic.speaker, "egressId":self.egress_id, "trackSid":publication.track_sid,
            "codec":"opus", "language":publication.language, "noiseSuppression":publication.noise_suppression,
            "startedAt":iso_at(started), "offsetSeconds":(started as f64 - opened_at_ms as f64) / 1000.0,
            "durationSeconds":timing.as_ref().map(|f| f.duration_ms as f64 / 1000.0), "timesFromEgress":timing.is_some(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> OpenedSession {
        OpenedSession {
            event_id: "event".into(),
            room_id: "https://play.example/@/org/world/office/?view=desk".into(),
            kind: "area".into(),
            opened_at_ms: 1_000,
        }
    }

    fn microphone(sid: &str) -> Microphone {
        Microphone {
            identity: "user".into(),
            speaker: "uuid-a".into(),
            publication: MicrophoneTrackPublishedMessage {
                track_sid: sid.into(),
                language: "fr-FR".into(),
                noise_suppression: "none".into(),
            },
        }
    }

    #[test]
    fn meeting_folder_uses_the_world_room_date_and_analytics_id() {
        let mut s = session();
        assert_eq!(folder("org//world", &s), "auto-recordings/org_world/office/1970-01-01/event");
        s.room_id = "invalid".into();
        assert_eq!(folder("", &s), "auto-recordings/_/_/1970-01-01/event");
        assert_eq!(segment(&"a".repeat(150)).len(), 100);
        assert_eq!(segment(".."), "_");
    }

    #[test]
    fn simultaneous_microphones_never_share_a_recording_file() {
        let mut meeting = Meeting::new("world", &session());
        let folder = meeting.folder.clone();
        assert_eq!(meeting.recording_file("org/name", 1200), format!("{folder}/org_name-1200.ogg"));
        assert_eq!(meeting.recording_file("org name", 1200), format!("{folder}/org_name-1200_2.ogg"));
        assert_eq!(meeting.recording_file("org/name", 1200), format!("{folder}/org_name-1200_3.ogg"));
        assert_eq!(meeting.recording_file("org/name", 1201), format!("{folder}/org_name-1201.ogg"));
    }

    #[tokio::test]
    async fn reconnect_stops_the_previous_publication_even_before_start_returns() {
        let mut meeting = Meeting::new("world", &session());
        let first = meeting.subscribe(&microphone("TR_a")).unwrap();
        assert!(meeting.subscribe(&microphone("TR_a")).is_none());
        let second = meeting.subscribe(&microphone("TR_b")).unwrap();
        assert!(first.await.is_err());
        // A failed start drops the receiver, so the same publication can be retried.
        drop(second);
        let retry = meeting.subscribe(&microphone("TR_b")).unwrap();
        drop(meeting);
        assert!(retry.await.is_err());
    }

    #[tokio::test]
    async fn a_late_microphone_start_keeps_shutdown_open_through_the_stop_response() {
        use axum::{Router, body::Bytes, routing::post};
        use livekit_protocol::{EgressInfo, ParticipantInfo, StopEgressRequest, TrackInfo, TrackSource};
        use prost::Message;

        let (requests, mut received) = tokio::sync::mpsc::channel(2);
        let api = Router::new()
            .route(
                "/twirp/livekit.RoomService/GetParticipant",
                post(|| async {
                    let mic =
                        TrackInfo { sid: "TR_a".into(), source: TrackSource::Microphone as i32, ..Default::default() };
                    ParticipantInfo { tracks: vec![mic], ..Default::default() }.encode_to_vec()
                }),
            )
            .route(
                "/twirp/livekit.Egress/{method}",
                post(move |axum::extract::Path(method): axum::extract::Path<String>, body: Bytes| {
                    let requests = requests.clone();
                    async move {
                        let (reply, wait) = oneshot::channel();
                        requests.send((method, body, reply)).await.unwrap();
                        wait.await.unwrap();
                        EgressInfo { egress_id: "EG_late".into(), ..Default::default() }.encode_to_vec()
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        let livekit = Livekit { host, key: "devkey".into(), secret: "test-secret".into() };
        let (shutdown, guard) = watch::channel(false);
        let mut meeting = Meeting::new("world", &session());
        meeting.record(&microphone("TR_a"), "room", &livekit, &Default::default(), guard);

        tokio::time::timeout(Duration::from_secs(5), async {
            let (method, _, start) = received.recv().await.unwrap();
            assert_eq!(method, "StartTrackEgress");
            // The manifest deadline has elapsed and the start task is now detached.
            drop(meeting);
            shutdown.send(true).unwrap();
            start.send(()).unwrap();
            let (method, body, stop) = received.recv().await.unwrap();
            assert_eq!(method, "StopEgress");
            assert_eq!(StopEgressRequest::decode(body).unwrap().egress_id, "EG_late");
            assert!(futures_util::FutureExt::now_or_never(shutdown.closed()).is_none());
            stop.send(()).unwrap();
            shutdown.closed().await;
        })
        .await
        .unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn shutdown_keeps_tracks_with_slow_stops_and_waits_for_manifest_uploads() {
        use crate::config::{Config, Env};
        use axum::{Router, body::Bytes, routing::put};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let (uploads, mut received) = tokio::sync::mpsc::channel(2);
        let sink = Router::new().route(
            "/rec/{*key}",
            put(move |body: Bytes| {
                let uploads = uploads.clone();
                async move {
                    let (ack, wait) = oneshot::channel::<()>();
                    uploads.send((body, ack)).await.unwrap();
                    wait.await.unwrap();
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, sink).await.unwrap() });
        let settings = [
            ("SECRET_KEY", "test"),
            ("LIVEKIT_RECORDING_S3_ENDPOINT", host.as_str()),
            ("LIVEKIT_RECORDING_S3_BUCKET", "rec"),
            ("LIVEKIT_RECORDING_S3_ACCESS_KEY", "example"),
            ("LIVEKIT_RECORDING_S3_SECRET_KEY", "example"),
        ];
        let config =
            Config::load(Env::new(settings.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect())).unwrap();
        let app = AppState::new(config);
        let bucket = Bucket::for_manifest(&app.config).await.unwrap();
        let livekit = Livekit { host, key: "test".into(), secret: "fixture".into() };
        let recording = |id: &str, stop: JoinHandle<()>| {
            let mut recorder = AutoRecorder::new(&app, "world".into(), "room".into(), livekit.clone(), bucket.clone());
            recorder.session_changed(Some(&OpenedSession { event_id: id.to_owned(), ..session() }));
            recorder.meeting.as_mut().unwrap().recordings.push(tokio::spawn(async move {
                Some(StartedTrack {
                    stop,
                    recording: Recording {
                        file: "a.ogg".into(),
                        mic: microphone("TR_a"),
                        requested_at_ms: 1200,
                        egress_id: "EG_a".into(),
                    },
                })
            }));
            recorder
        };
        let (finish_stop, pending_stop) = oneshot::channel();
        let mut active = Some(recording("active", tokio::spawn(async {})));
        let delayed_stop = crate::spawn_recording_task(app.recording_shutdown.subscribe(), async move {
            pending_stop.await.unwrap();
        });
        recording("previous", delayed_stop).session_changed(None);
        let mut drain = std::pin::pin!(app.drain_recordings());
        tokio::time::timeout(Duration::from_secs(5), async {
            for id in ["previous", "active"] {
                let (body, ack) = tokio::select! {
                    () = &mut drain => panic!("shutdown returned before {id} reached storage"),
                    request = received.recv() => request.unwrap(),
                };
                let text = String::from_utf8(body.to_vec()).unwrap();
                assert!(text.contains(&format!(r#""meetingId": "{id}""#)));
                let manifest: Value = serde_json::from_str(&text).unwrap();
                let track = &manifest["tracks"][0];
                assert_eq!(track["file"], "a.ogg");
                assert_eq!(track["egressId"], "EG_a");
                assert_eq!(track["timesFromEgress"], false);
                if let Some(mut recorder) = active.take() {
                    recorder.session_changed(None);
                }
                // No space owns a recorder now. The uploads themselves must keep the drain open.
                assert!(futures_util::FutureExt::now_or_never(&mut drain).is_none());
                ack.send(()).unwrap();
            }
            assert!(futures_util::FutureExt::now_or_never(&mut drain).is_none());
            finish_stop.send(()).expect("slow stop should still be running");
            drain.await;
        })
        .await
        .expect("shutdown must skip the normal 30-second delay");
        server.abort();
    }

    #[tokio::test]
    async fn a_short_bubble_can_lose_its_microphone_while_egress_is_starting() {
        use axum::{Router, routing::post};
        use livekit_protocol::{EgressInfo, EgressStatus, ListEgressResponse};
        use prost::Message;
        use std::sync::atomic::{AtomicBool, Ordering};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let first = std::sync::Arc::new(AtomicBool::new(true));
        let api = Router::new().route(
            "/twirp/livekit.Egress/ListEgress",
            post(move || {
                let starting = first.swap(false, Ordering::Relaxed);
                async move {
                    let mut item = EgressInfo { egress_id: "EG_a".into(), ..Default::default() };
                    item.set_status(if starting { EgressStatus::EgressStarting } else { EgressStatus::EgressFailed });
                    ListEgressResponse { items: vec![item], ..Default::default() }.encode_to_vec()
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
        let livekit = Livekit { host, key: "test".into(), secret: "fixture".into() };
        let recording = Recording {
            file: "a.ogg".into(),
            mic: microphone("TR_a"),
            requested_at_ms: 1200,
            egress_id: "EG_a".into(),
        };
        let (_sender, shutdown) = watch::channel(false);
        let output = tokio::time::timeout(Duration::from_secs(5), recording.output(&livekit, shutdown)).await.unwrap();
        assert_eq!(output.unwrap(), MicrophoneOutput::Failed);
        server.abort();
    }

    #[test]
    fn track_timing_uses_actual_packets_or_falls_back_to_the_request_time() {
        let recording = Recording {
            file: "a.ogg".into(),
            mic: microphone("TR_a"),
            requested_at_ms: 1200,
            egress_id: "EG_a".into(),
        };
        let timing = EgressFile { started_at_ms: 2500, ended_at_ms: 61000, duration_ms: 58500 };
        assert_eq!(
            recording.track(1000, Some(timing)),
            json!({
                "file": "a.ogg", "speaker": "uuid-a", "egressId": "EG_a", "trackSid": "TR_a",
                "codec": "opus", "language": "fr-FR", "noiseSuppression": "none",
                "startedAt": "1970-01-01T00:00:02.500Z", "offsetSeconds": 1.5,
                "durationSeconds": 58.5, "timesFromEgress": true
            })
        );
        let fallback = recording.track(1000, None);
        assert_eq!(fallback["offsetSeconds"], 0.2);
        assert_eq!(fallback["timesFromEgress"], false);
        assert!(fallback["durationSeconds"].is_null());
    }
}
