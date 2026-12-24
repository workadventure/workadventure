# Audio capture — frozen contract

Browser-side audio capture replaces the LiveKit egress used by the auto-record (`back/src/Model/AutoRecorder.ts`).
Each speaker's browser encodes its own microphone in Opus and streams it over a WebSocket to `audio-gateway`,
which stores it in Redis Streams; `audio-recorder` reads Redis and writes one Ogg Opus file per track to S3.

The services are the `audio-gateway/` and `audio-recorder/` workspaces (shared code in `libs/audio-capture-shared/`, protocol in
`messages/protos/audio_ingest.proto`). The shared bench (`audio-capture/bench/`) builds and checks them; CI runs its
`correctness` scenario. **Only what is described here is frozen.** Everything else (internal Redis keys and formats,
code layout, libraries) is the implementation's choice.

## 1. Configuration

### Environment variables

Each service checks its variables at startup with a zod schema (`src/env.ts`). A missing or malformed value stops it, with every bad variable listed, so a typo never runs as `NaN`.

| Variable | Service | Meaning |
|---|---|---|
| `PORT` | gateway | WebSocket port, default `8080`. Path: `/audio`. Other paths answer 404. |
| `METRICS_PORT` | both | `GET /metrics` (Prometheus text) and `GET /healthz` (200 when ready). Default `9090`. |
| `REDIS_URL` | both | e.g. `redis://redis:6379`. |
| `AUDIO_JWT_PUBLIC_KEY_FILE` | gateway | Path to the PEM (SPKI) ES256 public key. |
| `MAX_CONNECTIONS` | gateway | Open WebSockets above which an instance answers `503` to new upgrades, so the browser retries elsewhere. Default `2000`. |
| `S3_ENDPOINT`, `S3_REGION`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY`, `S3_BUCKET` | recorder | Path-style S3 (RustFS in the bench). |
| `SEGMENT_SECONDS` | recorder | Max audio duration a recorder keeps unwritten to S3. Default `60`. |
| `TRACK_IDLE_TIMEOUT_SECONDS` | recorder | A track with no new batch, no `End` and no live connection for this long is finalized as if ended; a client that comes back later resumes in a new file. Default `120`. |

Both services stop gracefully on `SIGTERM` (finish in-flight writes, at most 10 s) and log JSON lines to stdout.

### Required metrics

| Name                                           | Type      | Service                                                                                                                                                     |
| ---------------------------------------------- | --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `audio_gateway_connections`                    | gauge     | gateway                                                                                                                                                     |
| `audio_gateway_batches_total`                  | counter   | gateway: batches made durable                                                                                                                               |
| `audio_gateway_ack_latency_seconds`            | histogram | gateway: batch received → its ack sent                                                                                                                      |
| `audio_gateway_samples_total{kind}`            | counter   | gateway: samples of the batches made durable, `kind` = `audio` (Opus packets) or `silence` (muted, or no speech for the browser's voice activity detection) |
| `audio_gateway_rejections_total{reason}`       | counter   | gateway: one per `Stop` sent, `reason` = enum name in lower case, plus `overloaded` for upgrades refused by `MAX_CONNECTIONS`                               |
| `audio_gateway_tracks_opened_total{encoder}`   | counter   | gateway: accepted `Hello`s, `encoder` = `webcodecs`, `wasm` or `unknown`                                                                                    |
| `audio_recorder_tracks_active`                 | gauge     | recorder                                                                                                                                                    |
| `audio_recorder_files_written_total`           | counter   | recorder: final `.ogg` files                                                                                                                                |
| `audio_recorder_bytes_written_total`           | counter   | recorder: bytes PUT to S3, segments included                                                                                                                |
| `audio_gateway_sink_errors_total{op}`          | counter   | gateway: Redis writes that failed, `op` = `hello`, `append`, `sync`, `end` or `touch`. The socket is closed without `Stop` and the client resends.          |
| `audio_recorder_tracks_total`                  | gauge     | recorder: tracks known in Redis, owned or not. Same value on every recorder: `max()` minus `sum(audio_recorder_tracks_active)` = tracks no recorder holds.  |
| `audio_recorder_oldest_unflushed_seconds`      | gauge     | recorder: age of the oldest audio it holds only in Redis. Above `SEGMENT_SECONDS`, a crash would lose audio.                                                |
| `audio_recorder_tracks_finalized_total{cause}` | counter   | recorder: final files, `cause` = `ended` (`End` received) or `idle` (inactivity timeout, e.g. a closed tab)                                                 |
| `audio_recorder_finalize_lag_seconds{cause}`   | histogram | recorder: last batch received → final file written                                                                                                          |
| `audio_recorder_errors_total{op}`              | counter   | recorder: failed `flush`, `finalize` or `tick` (S3 or Redis). Retried on the next tick.                                                                     |
| `audio_recorder_recorded_seconds_total`        | counter   | recorder: audio written to final files, in seconds.                                                                                                         |
| `audio_recorder_lost_seconds_total`            | counter   | recorder: of which filled with silence (`lostSamples`).                                                                                                     |
| `audio_recorder_clock_slope`                   | histogram | recorder: per finalized track, the clock fit's `a`. 1 is healthy; above, the browser captured less audio than time passed.                                  |

The back, which asks the browsers to capture, counts what the gateway cannot see (a refused microphone, a browser without an encoder, a WebSocket that never connects). Not required of a candidate:

| Name                                            | Type    | Service                                                                                                                                      |
| ----------------------------------------------- | ------- | -------------------------------------------------------------------------------------------------------------------------------------------- |
| `auto_recording_capture_expected_total`         | counter | back: `AudioCaptureStartMessage` sent, token renewals excluded                                                                               |
| `auto_recording_capture_started_total{encoder}` | counter | back: first `AudioCaptureStartedMessage` of a track, `encoder` = `webcodecs`, `wasm`, `none` (cannot capture) or `unknown`                   |
| `auto_recording_capture_failed_total{reason}`   | counter | back: `AudioCaptureStartedMessage` with a `failure`, `reason` = `permission_denied`, `no_encoder`, `gateway_unreachable`, `token` or `other` |
| `auto_recording_manifests_written_total{mode}`  | counter | back: meeting manifests, `mode` = `egress` or `browser` (a meeting recorded in both writes one of each)                                      |

Both services also expose the default Node.js process metrics of prom-client (`process_cpu_*`, `process_resident_memory_bytes`, `nodejs_eventloop_lag_*`, `nodejs_gc_*`). Redis memory comes from `redis_exporter`, deployed with the chart.

A Grafana dashboard for all of these is in `audio-capture/grafana/audio-capture.json`: import it by hand (Dashboards → New → Import) and pick the Prometheus data source. It expects the labels of our pod scrape config (`prometheus.io/*` annotations): `kubernetes_namespace` for the namespace filter, and `kubernetes_pod_name` matching `audio-redis-.*` for the Redis row. That row needs `redis_exporter` on the audio Redis, with `--check-streams='audio:*'` for the stream lengths.

## 2. Authentication

The back signs an **ES256** JWT. Claims:

| Claim        | Meaning                                                                                                                |
| ------------ | ---------------------------------------------------------------------------------------------------------------------- |
| `sub`        | Speaker id. Used in the file name. `[A-Za-z0-9_-]{1,128}`.                                                             |
| `trk`        | Track id. Must equal `Hello.trackId`. `[A-Za-z0-9_-]{8,64}`.                                                           |
| `fld`        | S3 folder of the meeting, e.g. `auto-recordings/<world>/<room>/<date>/<meeting>`. No leading or trailing `/`, no `..`. |
| `iat`, `exp` | Seconds. Tokens live about 2 minutes. 5 s of clock skew is accepted.                                                   |

The token is checked **only in `Hello`**. A connection that started with a valid token stays valid after `exp`.
Any other algorithm, a bad signature, an expired token or a claim mismatch → `Stop{TOKEN_INVALID}` and close.

## 3. WebSocket protocol

Binary messages only, each one exactly one `AudioClientMessage` / `AudioServerMessage`
(`audio_ingest.proto`). One connection per track; a track can span several connections (reconnections),
possibly on different gateway instances.

1. The first client message must be `Hello`, within 5 s of the upgrade. Otherwise close.
2. After a valid `Hello` the server sends `Ack{seq: L}` where `L` is the highest durable `seq` for this
   `trackId` (`0` if none), **whatever gateway instance stored it**. The client then sends batches from `L + 1`.
3. `AudioFrames`:
   - `seq` starts at 1 and is contiguous. A batch with `seq <= L` (already durable) is ignored but still acknowledged.
     A batch with `seq > L + 1` (a hole) → `Stop{PROTOCOL_ERROR}`.
   - Every Opus packet is 20 ms (960 samples). `firstSampleIndex` of batch `n + 1` is
     `firstSampleIndex(n) + 960 × packets(n)`, or `+ sampleCount(n)` when `silence` is true.
     The client never sends overlapping batches; it may leave a gap (a later `firstSampleIndex`): that is lost audio.
   - A batch is **durable** once it is in Redis (the bench runs Redis with AOF `everysec`).
4. `Ack{seq}` is cumulative: every batch `<= seq` is durable. The server may coalesce acks but must send one
   within 50 ms of a batch becoming durable. Never ack before durable.
5. `Ping` → `Pong` immediately, without waiting for Redis. `serverTimeMs` = Unix epoch ms.
6. `SyncPoint` is stored with the track (durable with the same guarantee as batches, not acknowledged on its own).
   The client sends none while its sample counter stands still (a suspended audio context).
7. `End{lastSeq}`: once every batch `<= lastSeq` is durable, the server sends `Ack{lastSeq}`, then
   `Stop{ENDED}`, and closes. The track is then finalized by a recorder.
8. Two live connections for the same `trackId` must never store a batch twice or out of order, whichever
   instances they are on. A newer `Hello` makes the older connection receive `Stop{REPLACED}` at least when both are
   on the same instance.
9. Limits, per connection:
   - messages larger than 16 KiB → `Stop{PROTOCOL_ERROR}`;
   - token bucket on received bytes: 12.5 KB/s sustained, 2 MiB burst → `Stop{RATE_LIMITED}`. The burst holds a catch-up of
     5 minutes (3000 batches), the most a client may keep: past it, it drops new audio and leaves a gap;
   - `Hello.preSkip` above 65535, a batch of more than 50 packets or with an empty one, a silence batch of more than
     60 s, or a batch that ends past 24 h of samples → `Stop{PROTOCOL_ERROR}`;
   - malformed protobuf, unknown message, `Hello` twice → `Stop{PROTOCOL_ERROR}`.
     Every `Stop` is followed by a close.

## 4. Recorder output

For every track, one file:

```
s3://<S3_BUCKET>/<fld>/<sub>-<startMs>.ogg
s3://<S3_BUCKET>/<fld>/<sub>-<startMs>.json
```

`startMs` is the Unix epoch ms at which the gateway made the track's first batch durable.

A client away for longer than `TRACK_IDLE_TIMEOUT_SECONDS` comes back to a track already final. For 24 h, `Hello` still
answers with its last durable `seq`, and the batches that follow go to **another file** with the same `trackId`, a new
`startMs` and its own `firstSampleIndex`. Together, the files hold every batch once.

### The `.ogg`

- One logical Ogg Opus stream (RFC 7845): `OpusHead` (version 1, 1 channel, `preSkip` from `Hello`, input sample
  rate 48000, mapping family 0), `OpusTags`, then audio pages.
- The timeline is continuous from the first batch's `firstSampleIndex` to the end of the last batch. Every 20 ms slot
  holds exactly one packet: the received packet, or the 3-byte Opus silence packet `F8 FF FE` for muted batches and
  for audio never received.
- The final page's granule position is `preSkip + total samples`; it has the EOS flag.

### The `.json`

```json
{
  "trackId": "…",
  "speaker": "…",
  "startMs": 1763390000000,
  "sampleRate": 48000,
  "firstSampleIndex": 0,
  "sampleCount": 2880000,
  "lostSamples": [[480000, 489600]],
  "clock": { "a": 1.000041, "b": 1763390000123.4, "uncertaintyMs": 12.5 },
  "encoder": "webcodecs",
  "stats": {
    "encodeMsPerSecondP50": 2.1,
    "encodeMsPerSecondP95": 6.4,
    "resentBatches": 3,
    "droppedSamples": 0,
    "vad": true,
    "heardSamples": 2400000,
    "voicedSamples": 840000,
    "vadMsPerSecond": 0.06
  }
}
```

- `lostSamples`: half-open ranges (track-relative sample indices) filled with silence because no batch covered them,
  or because the wall clock ran ahead of the audio by more than 60 ms since the first `SyncPoint` or the last insertion
  (a browser missing audio deadlines on a busy machine): that time is inserted at the point that takes it past 60 ms, so
  the file keeps the meeting's length. A `SyncPoint` off alone among its neighbours is ignored.
  `SyncPoint`s are the browser's word: one whose server time is more than 60 s outside the track's life (first to last
  durable batch), or not a number, is ignored. The insertions add at most that life plus 60 s, within the 24 h of §3.9.
  Muted batches are not lost.
- `clock`: fit of `serverTimeMs = a × (sampleIndex / 48) + b` over the track's `SyncPoint`s
  (`serverTimeMs = clientPerfNowMs + serverOffsetMs`), weighting low-RTT points more. `null` with fewer than 2 points.
- `encoder`: `Hello.encoder` (`webcodecs`, `wasm`, or `unknown` for any other value).
- `stats`: `End.stats` as sent by the browser, `null` when the track ended without a clean `End` (idle timeout).
  With the voice activity detection (`vad`), the browser sends the moments without speech as silence batches:
  `voicedSamples / heardSamples` is the share of the unmuted time that went as audio.

### Durability and timing

- No acknowledged audio is lost when **any single** gateway or recorder process is killed (`SIGKILL`) at any moment,
  as long as a replacement runs within 5 minutes. Audio older than `SEGMENT_SECONDS` must be on S3 already.
- Temporary objects (segments) must live under `<fld>/.segments/` and be deleted once the final file is written. The recorder lists them,
  so its S3 credentials need `ListBucket` on top of get, put and delete.
- The final `.ogg` and `.json` appear within 30 s of `Stop{ENDED}` (or of the idle timeout).

## 5. Redis streams (frozen for other consumers)

Other consumers (the live captions' transcriber) read the audio from Redis through these streams only. The gateway
writes exactly this; the recorder reads it. Other keys (ownership, locks, offsets…) are internal, under the
`audio:x:` prefix.

**`audio:tracks`**, one stream for all tracks, `MAXLEN ~ 100000`. Field values are strings.

| `type` | Other fields | When |
|---|---|---|
| `started` | `trk`, `sub`, `fld`, `preSkip`, `startMs` | The first batch of a file became durable: once per track, not per connection, and once more each time a track already final resumes (§4). |
| `ended` | `trk`, `lastSeq` | `End` was handled (after `Ack{lastSeq}`). Not written on an idle timeout. |

**`audio:track:<trk>`**, one stream per track, `MAXLEN ~ 4000` (about 6 minutes of batches and sync points).

| `type`   | Other fields                  |                                                                        |
| -------- | ----------------------------- | ---------------------------------------------------------------------- |
| `frames` | `seq` (decimal string), `msg` | `msg` = the `AudioFrames` message, protobuf bytes exactly as received. |
| `sync`   | `msg`                         | `msg` = the `SyncPoint` message, protobuf bytes exactly as received.   |

Entries appear in `seq` order, each `seq` once. The recorder may delete `audio:track:<trk>` once the track is final (unless it resumes),
not earlier than 30 s after its `ended` entry. Each consumer of `audio:tracks` uses its own consumer group
(`recorders` is the recorder's; the transcriber uses `transcribers`).
