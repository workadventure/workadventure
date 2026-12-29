//! A user's recordings in the bucket (RecordingService): the folder `<uuid>/` holds `recording-<stamp>.mp4` and
//! its thumbnails `thumbnail-<stamp>_<n>.jpg`. A user only ever reaches its own folder.

use std::collections::BTreeMap;

use futures_util::StreamExt;
use wa_proto::messages as pb;

use crate::config::Config;
use crate::s3::{Bucket, Object};

// Match the complete owner-relative names emitted by LiveKit. Auxiliary files
// (including image manifests) can share a prefix with a recording or frame.
const TIME_LEN: usize = 19;

fn recording_stamp(value: &str) -> Option<&str> {
    // Existing recordings have only the UTC time. New files also carry the session UUID.
    let (time, suffix) = value.split_at_checked(TIME_LEN)?;
    if !suffix.is_empty() {
        let id = suffix.strip_prefix('-')?;
        if id.len() != 36 || uuid::Uuid::parse_str(id).is_err() {
            return None;
        }
    }
    time.bytes()
        .enumerate()
        .all(|(j, b)| match j {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            _ => b.is_ascii_digit(),
        })
        .then_some(value)
}

fn base_stamp(base: &str) -> Option<&str> {
    recording_stamp(base.strip_prefix("recording-")?)
}

fn video_stamp(name: &str) -> Option<&str> {
    base_stamp(name.strip_suffix(".mp4")?)
}

fn thumbnail(name: &str) -> Option<(&str, u64)> {
    let (stamp, file) = name.strip_prefix("thumbnail-")?.split_once('_')?;
    let number = file.strip_suffix(".jpg").or_else(|| file.strip_suffix(".jpeg"))?;
    if !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((recording_stamp(stamp)?, number.parse().ok()?))
}

fn by_sequence(mut frames: Vec<(u64, &Object)>) -> Vec<&Object> {
    frames.sort_by_key(|(number, _)| *number);
    frames.into_iter().map(|(_, frame)| frame).collect()
}

#[derive(Default)]
struct RecordingFiles<'a> {
    video: Option<&'a Object>,
    frames: Vec<(u64, &'a Object)>,
}

/// getRecordingsQuery: newest first, each with the second thumbnail as its poster (the first is often black).
pub async fn list(config: &Config, uuid: &str) -> Result<Vec<pb::Recording>, String> {
    let Some(bucket) = Bucket::from_config(config) else { return Ok(vec![]) };
    let prefix = format!("{uuid}/");
    let objects = bucket.list(&prefix).await?;
    tracing::debug!(%prefix, objects = objects.len(), "recordings listed");
    let mut sessions = BTreeMap::<&str, RecordingFiles>::new();
    for object in &objects {
        let Some(name) = object.key.strip_prefix(&prefix) else { continue };
        if let Some(stamp) = video_stamp(name) {
            sessions.entry(stamp).or_default().video = Some(object);
        } else if let Some((stamp, number)) = thumbnail(name) {
            sessions.entry(stamp).or_default().frames.push((number, object));
        }
    }
    let mut out = Vec::new();
    for (stamp, files) in sessions.into_iter().rev() {
        let Some(video) = files.video else { continue };
        let thumbs = by_sequence(files.frames);
        let poster = match thumbs.get(1).or(thumbs.first()) {
            Some(t) => bucket.presigned_get(&t.key, 3600, None).await?,
            None => String::new(),
        };
        out.push(pb::Recording {
            base_filename: format!("recording-{stamp}"),
            timestamp: stamp[..TIME_LEN].to_owned(),
            video_file: Some(pb::VideoFile {
                filename: video.key.strip_prefix(&prefix).unwrap_or(&video.key).to_owned(),
                key: video.key.clone(),
                size: video.size,
            }),
            poster_url: poster,
        });
    }
    Ok(out)
}

/// getRecordingThumbnailsQuery: at most 15, evenly spaced, the first one left out when there are others.
pub async fn thumbnails(config: &Config, uuid: &str, base: &str) -> Result<Vec<String>, String> {
    let stamp = base_stamp(base).ok_or("Invalid recording name")?;
    let Some(bucket) = Bucket::from_config(config) else { return Ok(vec![]) };
    let objects = bucket.list(&format!("{uuid}/thumbnail-{stamp}_")).await?;
    let prefix = format!("{uuid}/");
    let frames = objects.iter().filter_map(|object| {
        let (time, number) = thumbnail(object.key.strip_prefix(&prefix)?)?;
        (time == stamp).then_some((number, object))
    });
    let picked = preview_frames(by_sequence(frames.collect()));
    futures_util::future::try_join_all(picked.into_iter().map(|t| bucket.presigned_get(&t.key, 3600, None))).await
}

fn preview_frames(mut frames: Vec<&Object>) -> Vec<&Object> {
    if frames.len() > 1 {
        frames.remove(0);
    }
    if frames.len() <= 15 {
        return frames;
    }
    // Round to the nearest frame while retaining both endpoints.
    (0..15).map(|i| frames[(i * (frames.len() - 1) + 7) / 14]).collect()
}

/// deleteRecordingQuery: the video and its thumbnails; false when there was nothing or something failed.
pub async fn delete(config: &Config, uuid: &str, recording_id: &str) -> bool {
    let Some(bucket) = Bucket::from_config(config) else { return false };
    let Some(stamp) = video_stamp(recording_id) else { return false };
    let prefix = format!("{uuid}/");
    let Ok(objects) = bucket.list(&prefix).await else { return false };
    let video = format!("{prefix}{recording_id}");
    let has_video = objects.iter().any(|object| object.key == video);
    let frames = objects.into_iter().filter_map(|object| {
        let (time, _) = thumbnail(object.key.strip_prefix(&prefix)?)?;
        let storage = &bucket;
        (time == stamp).then_some(async move { storage.delete(&object.key).await })
    });
    // Keep the video visible for retry until all of its previews are gone.
    let mut pending = futures_util::stream::iter(frames).buffer_unordered(8);
    let mut removed_frame = false;
    while let Some(result) = pending.next().await {
        if result.is_err() {
            return false;
        }
        removed_frame = true;
    }
    if has_video { bucket.delete(&video).await.is_ok() } else { removed_frame }
}

/// getSignedUrlQuery: a download link to one of the user's own files, for two hours.
pub async fn signed_url(config: &Config, uuid: &str, key: &str) -> Result<String, String> {
    if key.strip_prefix(&format!("{uuid}/")).and_then(video_stamp).is_none() {
        return Err("Unauthorized access to recording".into());
    }
    let bucket = Bucket::for_download(config).ok_or("Recording storage is not configured")?;
    let name = key.rsplit('/').next().unwrap_or(key);
    bucket.presigned_get(key, 7200, Some(name)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_skip_preroll_and_round_to_the_nearest_frame() {
        let frames: Vec<_> =
            (0..17).map(|i| Object { key: format!("thumbnail-2026-10-17T09:15:11_{i}.jpg"), size: None }).collect();
        let selected = preview_frames(frames.iter().collect());
        assert_eq!(
            selected.iter().map(|o| thumbnail(&o.key).unwrap().1).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 15, 16]
        );
        assert_eq!(preview_frames(vec![&frames[0]]), [&frames[0]]);
    }

    #[test]
    fn recordings_and_thumbnails_are_told_apart_by_their_names() {
        let stamp = "2026-10-17T09:15:11";
        assert_eq!(video_stamp("recording-2026-10-17T09:15:11.mp4"), Some(stamp));
        assert_eq!(thumbnail("thumbnail-2026-10-17T09:15:11_003.jpeg"), Some((stamp, 3)));
        assert_eq!(thumbnail("thumbnail-2026-10-17T09:15:11_12.jpg"), Some((stamp, 12)));
        assert_eq!(video_stamp("recording-2026-10-17.mp4"), None);
        assert_eq!(video_stamp("archive/recording-2026-10-17T09:15:11.mp4"), None);
        assert_eq!(thumbnail("thumbnail-2026-10-17T09:15:11_3.jpg.json"), None);
    }
}
