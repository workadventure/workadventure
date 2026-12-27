// audio-recorder: Redis Streams in, one Ogg Opus file per track out on S3.
//
// Every second: read new `started` / `ended` entries of audio:tracks (consumer group `recorders`) into our track
// hashes, heartbeat, take or renew leases on a fair share of the tracks, then for each owned track
//   - ended (or idle)            → finalize: segments + rest of the stream → .ogg + .json, then clean up;
//   - unflushed audio getting old → flush: copy the stream since the cursor to a segment on S3.
// All state lives in Redis (cursor, segment count, done flag) and S3, so any recorder can resume any track.
/* eslint-disable no-await-in-loop -- S3 and Redis calls for one track run in order, on purpose */
import { randomUUID } from "node:crypto";
import { setTimeout as sleep } from "node:timers/promises";
import type { Readable } from "node:stream";
import {
    DeleteObjectsCommand,
    GetObjectCommand,
    ListObjectsV2Command,
    PutObjectCommand,
    S3Client,
} from "@aws-sdk/client-s3";
import { Redis, type ChainableCommander } from "ioredis";
import { Counter, Gauge, Histogram } from "prom-client";
import { keys, log, parseEnv, RECORDERS_GROUP, serveMetrics } from "@workadventure/audio-capture-shared";
import { RecorderEnv } from "./env";
import { excessTracks, fairShare, finalizeCause, nextAction, unflushedSince, type TrackState } from "./policy";
import { buildTrack, decodeSegment, encodeSegment, type StreamEntry } from "./track";

const tracksActive = new Gauge({
    name: "audio_recorder_tracks_active",
    help: "Tracks leased by this recorder",
});
const filesWritten = new Counter({
    name: "audio_recorder_files_written_total",
    help: "Final .ogg files written",
});
const bytesWritten = new Counter({
    name: "audio_recorder_bytes_written_total",
    help: "Bytes PUT to S3",
});
const tracksTotal = new Gauge({
    name: "audio_recorder_tracks_total",
    help: "Tracks known in Redis, owned or not (same value on every recorder: max() it, minus sum(tracks_active) = unowned)",
});
const oldestUnflushed = new Gauge({
    name: "audio_recorder_oldest_unflushed_seconds",
    help: "Age of the oldest audio this recorder holds only in Redis; above SEGMENT_SECONDS, a crash would lose audio",
});
const tracksFinalized = new Counter({
    name: "audio_recorder_tracks_finalized_total",
    help: "Final files written, by cause: ended (End received) or idle (no End, e.g. a closed tab)",
    labelNames: ["cause"],
});
const finalizeLag = new Histogram({
    name: "audio_recorder_finalize_lag_seconds",
    help: "Last batch received to final file written, by cause",
    labelNames: ["cause"],
    buckets: [1, 2, 5, 10, 30, 60, 120, 180, 300, 600],
});
const recordedSeconds = new Counter({
    name: "audio_recorder_recorded_seconds_total",
    help: "Audio written to final files, in seconds (silence and filled gaps included)",
});
const lostSeconds = new Counter({
    name: "audio_recorder_lost_seconds_total",
    help: "Audio nobody sent, filled with silence in final files (lostSamples of the sidecar)",
});
const clockSlope = new Histogram({
    name: "audio_recorder_clock_slope",
    help: "Per finalized track, wall-clock ms per audio ms; 1 is healthy, above 1 the browser produced less audio than time passed",
    buckets: [0.98, 0.99, 1, 1.005, 1.01, 1.02, 1.05, 1.1, 1.2, 1.5],
});
const errors = new Counter({
    name: "audio_recorder_errors_total",
    help: "Failed flushes, finalizations and ticks (S3 or Redis errors); the work is retried on the next tick",
    labelNames: ["op"],
});

const config = parseEnv(RecorderEnv);
const ID = randomUUID();
const SEGMENT_MS = config.SEGMENT_SECONDS * 1000;
const IDLE_MS = config.TRACK_IDLE_TIMEOUT_SECONDS * 1000;
const LEASE_MS = 15_000;
// Flush early enough that, even if this recorder dies just before flushing, the next owner (after the lease expires)
// still writes the audio before it is SEGMENT_SECONDS old.
const FLUSH_MARGIN_MS = Math.min(LEASE_MS + 5_000, SEGMENT_MS / 2);
const HEARTBEAT_MS = 10_000;
const CONCURRENCY = 32;
/** For a whole S3 call, body included: one that hangs would keep its track busy, unflushed, forever. */
const S3_TIMEOUT_MS = 60_000;

const BUCKET = config.S3_BUCKET;
const s3 = new S3Client({
    endpoint: config.S3_ENDPOINT,
    region: config.S3_REGION,
    forcePathStyle: true,
    credentials: {
        accessKeyId: config.S3_ACCESS_KEY_ID,
        secretAccessKey: config.S3_SECRET_ACCESS_KEY,
    },
});

// Writes only while we still hold the lease: a recorder that stalled past its lease must not clobber the new owner.
const IF_LEASED = `if redis.call('GET', KEYS[1]) ~= ARGV[1] then return 0 end`;
type Scripts = Redis & {
    acRenew(lease: string, id: string, ms: number): Promise<number>;
    acCommitSegment(lease: string, meta: string, id: string, cursor: string, segs: string): Promise<number>;
    acMarkDone(lease: string, meta: string, id: string, cursor: string): Promise<number>;
    acFinish(lease: string, meta: string, stream: string, tracks: string, id: string, trk: string): Promise<number>;
    acForget(lease: string, meta: string, tracks: string, id: string, trk: string): Promise<number>;
};
/** A pipeline with our scripts: each queued call returns the pipeline, not a promise. */
type ScriptPipeline = ChainableCommander & {
    acRenew(lease: string, id: string, ms: number): ScriptPipeline;
    acStarted(meta: string, tracks: string, trk: string, startMs: string): ScriptPipeline;
};
const redis = new Redis(config.REDIS_URL) as Scripts;
redis.defineCommand("acRenew", {
    numberOfKeys: 1,
    lua: `${IF_LEASED} return redis.call('PEXPIRE', KEYS[1], ARGV[2])`,
});
redis.defineCommand("acCommitSegment", {
    numberOfKeys: 2,
    lua: `${IF_LEASED} redis.call('HSET', KEYS[2], 'cursor', ARGV[2], 'segs', ARGV[3]) return 1`,
});
// Only for the file this event started: an old one, applied again, must not bring back a track already final.
redis.defineCommand("acStarted", {
    numberOfKeys: 2,
    lua: `if redis.call('HGET', KEYS[1], 'startMs') ~= ARGV[2] then return 0 end
return redis.call('SADD', KEYS[2], ARGV[1])`,
});
redis.defineCommand("acMarkDone", {
    numberOfKeys: 2,
    lua: `${IF_LEASED} redis.call('HSET', KEYS[2], 'done', 1, 'cursor', ARGV[2]) return 1`,
});
// The file is written: forgets it, but keeps `last` and `cursor`, so a client that comes back resumes in a new file.
// Audio that arrived while we were writing (it was acknowledged) starts that new file right away.
redis.defineCommand("acFinish", {
    numberOfKeys: 4,
    lua: `${IF_LEASED}
redis.call('HDEL', KEYS[2], 'startMs', 'segs', 'done')
redis.call('DEL', KEYS[1])
for _, entry in ipairs(redis.call('XRANGE', KEYS[3], '(' .. redis.call('HGET', KEYS[2], 'cursor'), '+')) do
  if entry[2][2] == 'frames' then
    redis.call('HSET', KEYS[2], 'startMs', string.match(entry[1], '^%d+'))
    return 1
  end
end
redis.call('HDEL', KEYS[2], 'ended', 'stats')
redis.call('SREM', KEYS[4], ARGV[2])
redis.call('PEXPIRE', KEYS[3], 60000)
return 1`,
});
// A lease taken on a track another recorder was finishing: nothing to record, and it would count in our share forever.
redis.defineCommand("acForget", {
    numberOfKeys: 3,
    lua: `if redis.call('HEXISTS', KEYS[2], 'startMs') == 1 then return 0 end
redis.call('SREM', KEYS[3], ARGV[2])
${IF_LEASED} return redis.call('DEL', KEYS[1])`,
});

interface Meta extends TrackState {
    fld: string;
    sub: string;
    preSkip: string;
    startMs: string;
    seen: string;
    /** Names of the segments on S3, in order, separated by spaces. */
    segs?: string;
    /** Hello.encoder and End.stats (JSON), written by the gateway. */
    encoder?: string;
    stats?: string;
}

const owned = new Set<string>();
const busy = new Set<string>();
let stopping = false;

const segmentsPrefix = (m: Meta, trk: string) => `${m.fld}/.segments/${trk}/`;
const segmentsOf = (m: Meta) => m.segs?.split(" ") ?? [];
const s3Deadline = () => ({ abortSignal: AbortSignal.timeout(S3_TIMEOUT_MS) });

async function put(key: string, body: Buffer | string, contentType: string): Promise<void> {
    await s3.send(
        new PutObjectCommand({
            Bucket: BUCKET,
            Key: key,
            Body: body,
            ContentType: contentType,
        }),
        s3Deadline(),
    );
    bytesWritten.inc(Buffer.byteLength(body));
}

async function get(key: string): Promise<Buffer> {
    const { abortSignal } = s3Deadline();
    const object = await s3.send(new GetObjectCommand({ Bucket: BUCKET, Key: key }), { abortSignal });
    // The body may stall after the headers: the same deadline covers it.
    return Buffer.concat((await (object.Body as Readable).toArray({ signal: abortSignal })) as Buffer[]);
}

/** Field/value pairs of a stream entry, as an object. */
function fieldsOf(flat: (string | Buffer)[]): Record<string, string | Buffer> {
    const out: Record<string, string | Buffer> = {};
    for (let i = 0; i + 1 < flat.length; i += 2) out[flat[i]!.toString()] = flat[i + 1]!;
    return out;
}

async function readStream(trk: string, after: string | undefined): Promise<{ ids: string[]; entries: StreamEntry[] }> {
    const raw = await redis.xrangeBuffer(keys.stream(trk), after ? `(${after}` : "-", "+");
    const ids: string[] = [];
    const entries: StreamEntry[] = [];
    for (const [id, flat] of raw) {
        const f = fieldsOf(flat);
        const type = f.type?.toString();
        if ((type !== "frames" && type !== "sync") || !Buffer.isBuffer(f.msg)) continue;
        ids.push(id.toString());
        entries.push({ type, msg: f.msg });
    }
    return { ids, entries };
}

async function flush(trk: string, meta: Meta): Promise<void> {
    const { ids, entries } = await readStream(trk, meta.cursor);
    if (ids.length === 0) return;
    const last = ids.at(-1)!;
    // Named by what it holds: a recorder that stalled past its lease cannot overwrite what the next owner committed.
    const name = `${meta.cursor ?? "0"}_${last}`;
    await put(segmentsPrefix(meta, trk) + name, encodeSegment(entries), "application/octet-stream");
    const segs = [...segmentsOf(meta), name].join(" ");
    await redis.acCommitSegment(keys.lease(trk), keys.meta(trk), ID, last, segs);
}

async function finalize(trk: string, meta: Meta): Promise<void> {
    const segments = segmentsOf(meta);
    const base = `${meta.fld}/${meta.sub}-${meta.startMs}`;
    if (!meta.done) {
        const entries: StreamEntry[] = [];
        for (const name of segments) {
            for (const entry of decodeSegment(await get(segmentsPrefix(meta, trk) + name))) entries.push(entry);
        }
        const rest = await readStream(trk, meta.cursor);
        for (const entry of rest.entries) entries.push(entry);
        const built = buildTrack(
            {
                trackId: trk,
                speaker: meta.sub,
                startMs: Number(meta.startMs),
                endMs: Number(meta.seen),
                preSkip: Number(meta.preSkip),
                encoder: meta.encoder ?? "unknown",
                stats: meta.stats ? (JSON.parse(meta.stats) as unknown) : null,
            },
            entries,
        );
        // Another recorder owns the track since we stalled: its file may hold more than ours.
        if ((await redis.get(keys.lease(trk))) !== ID) return;
        const { ogg, json } = built;
        await put(`${base}.ogg`, ogg, "audio/ogg");
        await put(`${base}.json`, json, "application/json");
        // From here the segments are no longer needed: a crash during clean-up must not rebuild from a partial set.
        const cursor = rest.ids.at(-1) ?? meta.cursor ?? "0";
        if ((await redis.acMarkDone(keys.lease(trk), keys.meta(trk), ID, cursor)) !== 1) return;
        filesWritten.inc();
        recordedSeconds.inc(built.seconds);
        lostSeconds.inc(built.lostSeconds);
        if (built.clockSlope !== null) clockSlope.observe(built.clockSlope);
        const cause = finalizeCause(meta);
        tracksFinalized.inc({ cause });
        finalizeLag.observe({ cause }, (Date.now() - Number(meta.seen)) / 1000);
        log("info", "track finalized", {
            trackId: trk,
            key: `${base}.ogg`,
            bytes: ogg.length,
            segments: segments.length,
        });
    }
    // Listed rather than taken from `segs`: a recorder that died before its commit left a segment nobody knows.
    let ContinuationToken: string | undefined;
    do {
        const page = await s3.send(
            new ListObjectsV2Command({ Bucket: BUCKET, Prefix: segmentsPrefix(meta, trk), ContinuationToken }),
            s3Deadline(),
        );
        const Objects = (page.Contents ?? []).map(({ Key }) => ({ Key }));
        if (Objects.length > 0) {
            await s3.send(new DeleteObjectsCommand({ Bucket: BUCKET, Delete: { Objects, Quiet: true } }), s3Deadline());
        }
        ContinuationToken = page.NextContinuationToken;
    } while (ContinuationToken);
    // Other consumers (transcriber) may still read the track's stream: §5 allows deleting it 30 s after `ended` at the
    // earliest, so it expires in 60 s.
    await redis.acFinish(keys.lease(trk), keys.meta(trk), keys.stream(trk), keys.tracks, ID, trk);
    owned.delete(trk);
}

const TIMING = {
    segmentMs: SEGMENT_MS,
    idleMs: IDLE_MS,
    flushMarginMs: FLUSH_MARGIN_MS,
};
const ACTIONS = { flush, finalize };

/** Leases: keep ours, take free ones up to a fair share, give back the excess. */
async function balance(now: number): Promise<void> {
    await redis
        .multi()
        .zadd(keys.recorders, now, ID)
        .zremrangebyscore(keys.recorders, 0, now - LEASE_MS)
        .exec();
    const [recorders, tracks] = await Promise.all([redis.zcard(keys.recorders), redis.smembers(keys.tracks)]);
    tracksTotal.set(tracks.length);

    const renew = redis.pipeline() as ScriptPipeline;
    const mine = [...owned];
    for (const trk of mine) renew.acRenew(keys.lease(trk), ID, LEASE_MS);
    (await renew.exec())?.forEach(([error, result], i) => {
        if (error || result !== 1) owned.delete(mine[i]!);
    });

    const share = fairShare(tracks.length, recorders);
    const free = tracks.filter((trk) => !owned.has(trk)).sort(() => Math.random() - 0.5);
    for (let i = 0; i < free.length && owned.size < share; i += 100) {
        const claim = redis.pipeline();
        const candidates = free.slice(i, i + 100);
        for (const trk of candidates) claim.set(keys.lease(trk), ID, "PX", LEASE_MS, "NX");
        (await claim.exec())?.forEach(([, result], j) => {
            if (result === "OK") owned.add(candidates[j]!);
        });
    }
    for (const trk of excessTracks(owned, busy, share)) {
        owned.delete(trk);
        await redis.del(keys.lease(trk)); // another recorder picks it up with its state from Redis/S3
    }
    tracksActive.set(owned.size);
}

/**
 * `started` entries of audio:tracks, through our consumer group (`ended` is already in the track's hash). Applying one
 * is idempotent, so entries a dead recorder left pending are simply claimed and applied again.
 */
async function consumeEvents(): Promise<void> {
    type Entry = [Buffer, Buffer[]];
    const fresh = (await redis.xreadgroupBuffer(
        "GROUP",
        RECORDERS_GROUP,
        ID,
        "COUNT",
        1000,
        "STREAMS",
        keys.events,
        ">",
    )) as [Buffer, Entry[]][] | null;
    const [, claimed] = (await redis.callBuffer(
        "XAUTOCLAIM",
        keys.events,
        RECORDERS_GROUP,
        ID,
        30_000,
        "0-0",
        "COUNT",
        1000,
    )) as [Buffer, Entry[]];
    const entries = [...(fresh?.[0]?.[1] ?? []), ...claimed];
    if (entries.length === 0) return;
    const apply = redis.pipeline() as ScriptPipeline;
    for (const [, flat] of entries) {
        const { trk, startMs = "" } = fieldsOf(flat);
        apply.acStarted(keys.meta(String(trk)), keys.tracks, String(trk), String(startMs));
    }
    const results = (await apply.exec()) ?? [];
    // One that failed (Redis full…) stays pending: it is claimed again later.
    const applied = entries.filter((_, i) => results[i] && !results[i][0]).map(([id]) => id);
    if (applied.length > 0) await redis.xack(keys.events, RECORDERS_GROUP, ...applied);
}

async function tick(): Promise<void> {
    const now = Date.now();
    await consumeEvents();
    await balance(now);
    const candidates = [...owned];
    // Before the read: a write that ends during it makes the hash we get out of date.
    const writing = new Set(busy);
    const read = redis.pipeline();
    for (const trk of candidates) read.hgetall(keys.meta(trk));
    const metas = (await read.exec()) ?? [];
    let oldest = now;
    for (const [, meta] of metas) {
        const state = meta as Meta | undefined;
        if (state?.startMs && !state.done) oldest = Math.min(oldest, unflushedSince(state));
    }
    oldestUnflushed.set((now - oldest) / 1000);
    const forgotten: string[] = [];
    candidates.forEach((trk, i) => {
        const meta = metas[i]?.[1] as Meta | undefined;
        if (!meta || writing.has(trk)) return;
        if (!meta.startMs) forgotten.push(trk);
        const name = nextAction(meta, now, TIMING);
        if (!name || busy.size >= CONCURRENCY) return;
        busy.add(trk);
        ACTIONS[name](trk, meta)
            .catch((error: unknown) => {
                errors.inc({ op: name });
                log("error", `${name} failed`, { trackId: trk, error: String(error) });
            })
            .finally(() => busy.delete(trk));
    });
    for (const trk of forgotten) {
        owned.delete(trk);
        await redis.acForget(keys.lease(trk), keys.meta(trk), keys.tracks, ID, trk);
    }
}

serveMetrics(config.METRICS_PORT, () => redis.status === "ready");
await redis.xgroup("CREATE", keys.events, RECORDERS_GROUP, "0", "MKSTREAM").catch((error: unknown) => {
    if (!String(error).includes("BUSYGROUP")) throw error;
});
log("info", "recorder started", { id: ID });

let ticking = false;
async function loop(): Promise<void> {
    while (!stopping) {
        ticking = true;
        await tick().catch((error: unknown) => {
            errors.inc({ op: "tick" });
            log("error", "tick failed", { error: String(error) });
        });
        ticking = false;
        await sleep(1000);
    }
}
loop().catch((error: unknown) => log("error", "loop stopped", { error: String(error) }));

// Heartbeat between ticks too, so a long tick does not look like a dead recorder.
setInterval(() => {
    redis.zadd(keys.recorders, Date.now(), ID).catch(() => {});
}, HEARTBEAT_MS).unref();

async function release(): Promise<void> {
    const leases = [...owned].map((trk) => keys.lease(trk));
    if (leases.length) await redis.del(...leases).catch(() => {});
    await redis.zrem(keys.recorders, ID).catch(() => {});
    // Nothing pending here (every read is acked in the same tick): drop the consumer so the group stays small.
    await redis.xgroup("DELCONSUMER", keys.events, RECORDERS_GROUP, ID).catch(() => {});
}

process.on("SIGTERM", () => {
    stopping = true;
    log("info", "SIGTERM: finishing in-flight writes");
    const deadline = Date.now() + 9_000;
    const wait = setInterval(() => {
        if ((ticking || busy.size > 0) && Date.now() < deadline) return;
        clearInterval(wait);
        release()
            .catch(() => {})
            .finally(() => process.exit(0));
    }, 100);
});
