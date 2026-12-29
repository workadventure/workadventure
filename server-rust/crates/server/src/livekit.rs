//! LiveKit, as the back's LiveKitService uses it, with LiveKit's Rust server SDK (`livekit-api`): participant
//! tokens, rooms, egress and webhooks. Credentials come from LIVEKIT_HOST, LIVEKIT_API_KEY and LIVEKIT_API_SECRET,
//! or from the admin (A24).
//!
//! One call does not go through the SDK's client: its `start_room_composite_egress` builds the request itself and
//! leaves out the egress's own webhook, which the back sets (it is how this server hears that a recording ended).
//! That request is the SDK's type, sent the same way (Twirp, protobuf, a token with `roomRecord`).

use std::time::Duration;

use livekit_api::access_token::{AccessToken, TokenVerifier, VideoGrants};
use livekit_api::services::egress::{EgressClient, EgressListFilter, EgressListOptions, TrackEgressOutput};
use livekit_api::services::room::{CreateRoomOptions, RoomClient};
use livekit_api::webhooks::{WebhookError, WebhookReceiver};
use livekit_protocol as proto;
use prost::Message;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::Config;

/// The SDK's default validity of a participant token, as the back's.
const TOKEN_TTL: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Debug)]
pub struct Livekit {
    pub host: String,
    pub key: String,
    pub secret: String,
}

/// Timing of a single microphone track, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EgressFile {
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
    pub duration_ms: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MicrophoneOutput {
    Pending,
    Failed,
    Finished(Option<EgressFile>),
}

// Older workers reported a single file in the result union.
#[allow(deprecated)]
fn microphone_files(info: &proto::EgressInfo) -> &[proto::FileInfo] {
    match (info.file_results.as_slice(), &info.result) {
        ([], Some(proto::egress_info::Result::File(file))) => std::slice::from_ref(file),
        (files, _) => files,
    }
}

impl MicrophoneOutput {
    fn from_info(info: &proto::EgressInfo) -> Self {
        use proto::EgressStatus::*;
        match info.status() {
            EgressStarting | EgressActive | EgressEnding => Self::Pending,
            EgressFailed | EgressAborted if !microphone_files(info).iter().any(|f| f.size > 0) => Self::Failed,
            _ => Self::Finished(EgressFile::from_info(info)),
        }
    }
}

impl EgressFile {
    fn from_info(info: &proto::EgressInfo) -> Option<Self> {
        // Track egress includes worker startup. Prefer the Ogg timeline when LiveKit
        // reports it, keeping the job clock as a fallback for older workers.
        if let [file] = microphone_files(info)
            && let Some(timing) = Self::from_nanos(file.started_at, file.ended_at)
        {
            return Some(timing);
        }
        Self::from_nanos(info.started_at, info.ended_at)
    }

    fn from_nanos(start: i64, end: i64) -> Option<Self> {
        if start <= 0 || end <= start {
            return None;
        }
        let started_at_ms = start / 1_000_000;
        let ended_at_ms = end / 1_000_000;
        Some(Self { started_at_ms, ended_at_ms, duration_ms: ended_at_ms - started_at_ms })
    }
}

fn microphone_output(
    participant: &proto::ParticipantInfo,
    track_sid: &str,
    filepath: &str,
    s3: proto::S3Upload,
) -> Result<proto::DirectFileOutput, String> {
    if !participant
        .tracks
        .iter()
        .any(|track| track.sid == track_sid && track.source() == proto::TrackSource::Microphone)
    {
        return Err("Track is not the participant's microphone".into());
    }
    Ok(proto::DirectFileOutput {
        filepath: filepath.to_owned(),
        disable_manifest: true,
        output: Some(proto::direct_file_output::Output::S3(s3)),
    })
}

impl Livekit {
    /// Room and egress RPCs use HTTP even when a deployment supplies the signaling URL.
    pub(crate) fn api_host(host: &str, key: &str, secret: &str) -> Option<String> {
        if key.trim().is_empty() || secret.trim().is_empty() {
            return None;
        }
        let mut url = reqwest::Url::parse(host).ok()?;
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
            return None;
        }
        match url.scheme() {
            "ws" => url.set_scheme("http").ok()?,
            "wss" => url.set_scheme("https").ok()?,
            "http" | "https" => {}
            _ => return None,
        }
        Some(url.as_str().trim_end_matches('/').to_owned())
    }

    pub fn from_config(config: &Config) -> Option<Self> {
        let key = config.raw.get("LIVEKIT_API_KEY")?;
        let secret = config.raw.get("LIVEKIT_API_SECRET")?;
        let host = Self::api_host(config.raw.get("LIVEKIT_HOST")?, key, secret)?;
        Some(Self { host, key: key.clone(), secret: secret.clone() })
    }

    /// What the client connects to: the host with `ws` for `http` (`wss` for `https`).
    pub fn server_url(&self) -> String {
        self.host.strip_prefix("http").map_or_else(|| self.host.clone(), |tail| format!("ws{tail}"))
    }

    /// LiveKitService.generateToken: join, publish (camera, microphone, screen and its sound), subscribe.
    pub fn participant_token(&self, room: &str, identity: &str, name: &str, uuid: &str) -> String {
        let grants = VideoGrants {
            room: room.to_owned(),
            room_join: true,
            can_publish: Some(true),
            can_subscribe: Some(true),
            can_publish_sources: ["camera", "microphone", "screen_share", "screen_share_audio"]
                .map(str::to_owned)
                .to_vec(),
            ..VideoGrants::default()
        };
        AccessToken::with_api_key(&self.key, &self.secret)
            .with_identity(identity)
            .with_name(name)
            .with_metadata(&json!({"userId": identity, "uuid": uuid}).to_string())
            .with_ttl(TOKEN_TTL)
            .with_grants(grants)
            .to_jwt()
            .unwrap_or_else(|e| {
                tracing::error!(error = %e, "could not sign a LiveKit token");
                String::new()
            })
    }

    fn rooms(&self) -> RoomClient {
        RoomClient::with_api_key(&self.host, &self.key, &self.secret)
    }

    /// createRoom: the room, unless it is already there (no options: the server's defaults apply).
    pub async fn create_room(&self, room: &str) -> Result<(), String> {
        let rooms = self.rooms();
        if !rooms.list_rooms(vec![room.to_owned()]).await.map_err(|e| e.to_string())?.is_empty() {
            return Ok(());
        }
        rooms.create_room(room, CreateRoomOptions::default()).await.map(drop).map_err(|e| e.to_string())
    }

    pub async fn delete_room(&self, room: &str) -> Result<(), String> {
        self.rooms().delete_room(room).await.map_err(|e| e.to_string())
    }

    /// Verify the client-supplied SID against LiveKit before copying the microphone's Opus packets.
    pub async fn start_track_egress(
        &self,
        room: &str,
        identity: &str,
        track_sid: &str,
        filepath: &str,
        s3: proto::S3Upload,
    ) -> Result<String, String> {
        let participant = self.rooms().get_participant(room, identity).await.map_err(|e| e.to_string())?;
        let output = microphone_output(&participant, track_sid, filepath, s3)?;
        let info = EgressClient::with_api_key(&self.host, &self.key, &self.secret)
            .start_track_egress(room, TrackEgressOutput::File(Box::new(output)), track_sid)
            .await
            .map_err(|e| e.to_string())?;
        if info.egress_id.is_empty() {
            return Err("no egress id".into());
        }
        Ok(info.egress_id)
    }

    pub(crate) async fn microphone_output(&self, egress_id: &str) -> Result<MicrophoneOutput, String> {
        let options =
            EgressListOptions { filter: EgressListFilter::Egress(egress_id.to_owned()), ..Default::default() };
        let items = EgressClient::with_api_key(&self.host, &self.key, &self.secret)
            .list_egress(options)
            .await
            .map_err(|e| e.to_string())?;
        items
            .iter()
            .find(|item| item.egress_id == egress_id)
            .map(MicrophoneOutput::from_info)
            .ok_or_else(|| "unknown microphone egress".into())
    }

    pub async fn stop_egress(&self, egress_id: &str) -> Result<(), String> {
        EgressClient::with_api_key(&self.host, &self.key, &self.secret)
            .stop_egress(egress_id)
            .await
            .map(drop)
            .map_err(|e| e.to_string())
    }

    /// Egress.StartRoomCompositeEgress with the request as the back builds it (webhook included): the egress id.
    pub async fn start_composite_egress(
        &self,
        http: &reqwest::Client,
        request: proto::RoomCompositeEgressRequest,
    ) -> Result<String, String> {
        let token = AccessToken::with_api_key(&self.key, &self.secret)
            .with_grants(VideoGrants { room_record: true, ..VideoGrants::default() })
            .with_ttl(Duration::from_secs(600))
            .to_jwt()
            .map_err(|e| e.to_string())?;
        let response = http
            .post(format!("{}/twirp/livekit.Egress/StartRoomCompositeEgress", self.host))
            .bearer_auth(token)
            .header(reqwest::header::CONTENT_TYPE, "application/protobuf")
            .body(request.encode_to_vec())
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = response.status();
        let body = response.bytes().await.map_err(|e| e.to_string())?;
        if !status.is_success() {
            let message: Value = serde_json::from_slice(&body).unwrap_or_default();
            return Err(format!("StartRoomCompositeEgress: {status} {}", message["msg"].as_str().unwrap_or_default()));
        }
        let info = proto::EgressInfo::decode(body).map_err(|e| e.to_string())?;
        Ok(info.egress_id).and_then(|id| if id.is_empty() { Err("no egress id".into()) } else { Ok(id) })
    }
}

/// LIVEKIT_RECORDING_S3_*: where the egress writes (path-style, as for rustfs or MinIO).
pub fn s3_upload(config: &Config) -> proto::S3Upload {
    let get = |k: &str| config.raw.get(&format!("LIVEKIT_RECORDING_S3_{k}")).cloned().unwrap_or_default();
    proto::S3Upload {
        access_key: get("ACCESS_KEY"),
        secret: get("SECRET_KEY"),
        region: crate::s3::recording_region(config).to_owned(),
        endpoint: get("ENDPOINT"),
        bucket: get("BUCKET"),
        force_path_style: true,
        ..proto::S3Upload::default()
    }
}

/// LiveKitService.startRecording: a grid of the room to `<uuid>/recording-<UTC time>-<session UUID>.mp4`, a thumbnail every
/// 10 s, and the egress events sent to PLAY_URL for this recording session.
pub fn composite_egress(
    room: &str,
    folder: &str,
    timestamp: &str,
    session_id: &str,
    webhook: &str,
    signing_key: &str,
    s3: proto::S3Upload,
) -> proto::RoomCompositeEgressRequest {
    proto::RoomCompositeEgressRequest {
        room_name: room.to_owned(),
        layout: "grid".to_owned(),
        file_outputs: vec![proto::EncodedFileOutput {
            file_type: proto::EncodedFileType::Mp4 as i32,
            filepath: format!("{folder}/recording-{timestamp}-{session_id}"),
            disable_manifest: true,
            output: Some(proto::encoded_file_output::Output::S3(s3.clone())),
        }],
        image_outputs: vec![proto::ImageOutput {
            capture_interval: 10,
            width: 320,
            height: 180,
            filename_prefix: format!("{folder}/thumbnail-{timestamp}-{session_id}"),
            output: Some(proto::image_output::Output::S3(s3)),
            ..proto::ImageOutput::default()
        }],
        webhooks: vec![proto::WebhookConfig {
            url: webhook.to_owned(),
            signing_key: signing_key.to_owned(),
            ..proto::WebhookConfig::default()
        }],
        ..proto::RoomCompositeEgressRequest::default()
    }
}

/// A field of a LiveKit JSON answer, in either of protojson's spellings.
pub fn field<'a>(v: &'a Value, camel: &str, snake: &str) -> &'a Value {
    if v.get(camel).is_some() { &v[camel] } else { &v[snake] }
}

/// WebhookReceiver.receive (the SDK's): a token of our key, signed with our secret, over the exact body. The
/// event as JSON (protojson: camelCase, 64-bit numbers as strings).
pub fn verify_webhook(lk: &Livekit, authorization: &str, body: &[u8]) -> Result<Value, WebhookError> {
    let token = authorization.trim_start_matches("Bearer ").trim();
    // LiveKit signs UTF-8 JSON, so other bytes cannot match a checksum of its own.
    let body = std::str::from_utf8(body).map_err(|_| WebhookError::InvalidSignature)?;
    let event = WebhookReceiver::new(TokenVerifier::with_api_key(&lk.key, &lk.secret)).receive(body, token)?;
    Ok(serde_json::to_value(event)?)
}

/// getLivekitRoomName: the space name, or its SHA-256 when it is longer than LiveKit allows.
pub fn room_name(space: &str) -> String {
    // LiveKit caps room names at 256 bytes. Within that limit match the TypeScript
    // server's threshold of 250 JavaScript (UTF-16) code units.
    if space.len() <= 256 && space.encode_utf16().count() <= 250 {
        space.to_owned()
    } else {
        Sha256::digest(space.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jwt;

    #[test]
    fn only_a_participants_own_microphone_can_be_written_to_the_meeting_folder() {
        let participant = proto::ParticipantInfo {
            tracks: vec![
                proto::TrackInfo {
                    sid: "mic".into(),
                    source: proto::TrackSource::Microphone as i32,
                    ..Default::default()
                },
                proto::TrackInfo {
                    sid: "screen".into(),
                    source: proto::TrackSource::ScreenShareAudio as i32,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let s3 = proto::S3Upload { bucket: "recordings".into(), ..Default::default() };
        let path = "auto-recordings/session/user.ogg";
        assert!(microphone_output(&participant, "screen", path, s3.clone()).is_err());
        assert!(microphone_output(&participant, "other-user-mic", path, s3.clone()).is_err());
        let output = microphone_output(&participant, "mic", path, s3.clone()).unwrap();
        assert_eq!(output.filepath, path);
        assert!(output.disable_manifest);
        assert_eq!(output.output, Some(proto::direct_file_output::Output::S3(s3)));
    }

    #[test]
    fn only_a_confirmed_failure_without_a_file_discards_a_microphone() {
        use proto::EgressStatus::*;
        let mut info = proto::EgressInfo::default();
        for status in [EgressStarting, EgressActive, EgressEnding] {
            info.set_status(status);
            assert_eq!(MicrophoneOutput::from_info(&info), MicrophoneOutput::Pending);
        }
        for status in [EgressComplete, EgressLimitReached] {
            info.set_status(status);
            assert_eq!(MicrophoneOutput::from_info(&info), MicrophoneOutput::Finished(None));
        }
        info.file_results.push(proto::FileInfo::default());
        for status in [EgressFailed, EgressAborted] {
            info.set_status(status);
            info.file_results[0].size = 0;
            assert_eq!(MicrophoneOutput::from_info(&info), MicrophoneOutput::Failed);
            info.file_results[0].size = 512;
            assert_eq!(MicrophoneOutput::from_info(&info), MicrophoneOutput::Finished(None));
        }
    }

    #[test]
    #[allow(deprecated)]
    fn an_aborted_legacy_job_can_still_have_a_recorded_file() {
        let file = proto::FileInfo { size: 512, started_at: 1_000_000, ended_at: 4_000_000, ..Default::default() };
        let mut info = proto::EgressInfo { result: Some(proto::egress_info::Result::File(file)), ..Default::default() };
        info.set_status(proto::EgressStatus::EgressAborted);
        let timing = EgressFile { started_at_ms: 1, ended_at_ms: 4, duration_ms: 3 };
        assert_eq!(MicrophoneOutput::from_info(&info), MicrophoneOutput::Finished(Some(timing)));
    }

    #[test]
    fn microphone_timing_excludes_worker_startup_and_never_mixes_clocks() {
        let mut info = proto::EgressInfo {
            started_at: 1_000_000_000,
            ended_at: 10_501_000_000,
            file_results: vec![proto::FileInfo {
                started_at: 1_560_000_000,
                ended_at: 10_720_000_000,
                ..Default::default()
            }],
            ..Default::default()
        };
        let file = EgressFile { started_at_ms: 1560, ended_at_ms: 10720, duration_ms: 9160 };
        assert_eq!(EgressFile::from_info(&info), Some(file));
        info.file_results[0].ended_at = 0;
        let job = EgressFile { started_at_ms: 1000, ended_at_ms: 10501, duration_ms: 9501 };
        assert_eq!(EgressFile::from_info(&info), Some(job));
        info.ended_at = 500_000_000;
        assert_eq!(EgressFile::from_info(&info), None);
    }

    #[test]
    fn timing_requires_both_egress_timestamps_and_truncates_each_to_milliseconds() {
        let mut info = proto::EgressInfo { started_at: 1_999_900, ..Default::default() };
        assert_eq!(EgressFile::from_info(&info), None);
        info.ended_at = 4_000_100;
        assert_eq!(EgressFile::from_info(&info), Some(EgressFile { started_at_ms: 1, ended_at_ms: 4, duration_ms: 3 }));
        info.started_at = 0;
        assert_eq!(EgressFile::from_info(&info), None);
    }

    #[test]
    fn a_participant_token_lets_one_user_into_one_room() {
        let lk = Livekit { host: "https://lk.example".into(), key: "devkey".into(), secret: "s".repeat(32) };
        assert_eq!(lk.server_url(), "wss://lk.example");
        let token = lk.participant_token("world.space", "room_7", "Alice", "u-1");
        let claims = jwt::open(&lk.secret, &token).unwrap();
        assert_eq!(claims["iss"], "devkey");
        assert_eq!(claims["sub"], "room_7");
        assert_eq!(claims["video"]["room"], "world.space");
        assert_eq!(claims["video"]["canPublishSources"][2], "screen_share");
        let metadata: Value = serde_json::from_str(claims["metadata"].as_str().unwrap()).unwrap();
        assert_eq!(metadata, json!({"userId": "room_7", "uuid": "u-1"}));
        assert_eq!(room_name("short"), "short");
        assert_eq!(room_name(&"🚀".repeat(64)), "🚀".repeat(64));
        assert_eq!(room_name(&"🚀".repeat(65)).len(), 64);
        assert_eq!(room_name(&"x".repeat(251)).len(), 64);
    }

    #[test]
    fn a_webhook_is_taken_only_signed_with_our_secret_over_the_exact_body() {
        use base64::Engine;
        let lk = Livekit { host: "https://lk.example".into(), key: "devkey".into(), secret: "s".repeat(32) };
        let body = br#"{"event":"egress_started","egressInfo":{"egressId":"EG_1","roomName":"world.space","startedAt":"1760000000000000000"}}"#;
        let sha = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(body));
        let sign = |secret: &str| {
            jwt::sign(
                secret,
                &json!({"iss": "devkey", "sha256": sha, "exp": jwt::now_secs() + 60, "nbf": jwt::now_secs()}),
            )
        };
        let event = verify_webhook(&lk, &sign(&lk.secret), body).unwrap();
        assert_eq!(field(&event, "egressInfo", "egress_info")["egressId"], "EG_1");
        assert!(verify_webhook(&lk, &sign(&lk.secret), b"{}").is_err());
        assert!(verify_webhook(&lk, &sign(&"o".repeat(32)), body).is_err());
    }

    #[test]
    fn a_recording_asks_for_a_grid_its_thumbnails_and_its_own_webhook() {
        let r = composite_egress(
            "room",
            "uuid",
            "2026-10-17T09:15:11",
            "07ac97fb-68cf-44fe-810d-c1ad5b274de9",
            "http://play/hook",
            "devkey",
            proto::S3Upload::default(),
        );
        assert_eq!(
            (r.layout.as_str(), r.file_outputs[0].filepath.as_str()),
            ("grid", "uuid/recording-2026-10-17T09:15:11-07ac97fb-68cf-44fe-810d-c1ad5b274de9")
        );
        assert_eq!(
            r.image_outputs[0].filename_prefix,
            "uuid/thumbnail-2026-10-17T09:15:11-07ac97fb-68cf-44fe-810d-c1ad5b274de9"
        );
        assert_eq!(r.image_outputs[0].capture_interval, 10);
        assert_eq!((r.webhooks[0].url.as_str(), r.webhooks[0].signing_key.as_str()), ("http://play/hook", "devkey"));
    }
}
