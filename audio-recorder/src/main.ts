// audio-recorder: Redis Streams in, one Ogg Opus file per track out on S3.
//
// Every second: read new `started` / `ended` entries of audio:tracks (consumer group `recorders`) into our track
// hashes, heartbeat, take or renew leases on a fair share of the tracks, then for each owned track
//   - ended (or idle)            → finalize: segments + rest of the stream → .ogg + .json, then clean up;
//   - unflushed audio getting old → flush: copy the stream since the cursor to a segment on S3.
// All state lives in Redis (cursor, segment count, done flag) and S3, so any recorder can resume any track.
/* eslint-disable no-await-in-loop -- S3 and Redis calls for one track run in order, on purpose */
import { randomUUID } from "node:crypto";
import { DeleteObjectsCommand, GetObjectCommand, PutObjectCommand, S3Client } from "@aws-sdk/client-s3";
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
    acCommitSegment(lease: string, meta: string, id: string, cursor: string, nseg: number): Promise<number>;
    acMarkDone(lease: string, meta: string, id: string): Promise<number>;
    acEvent(meta: string, tracks: string, trk: string, ...fields: string[]): Promise<number>;
};
/** A pipeline with our scripts: each queued call returns the pipeline, not a promise. */
type ScriptPipeline = ChainableCommander & {
    acRenew(lease: string, id: string, ms: number): ScriptPipeline;
    acEvent(meta: string, tracks: string, trk: string, ...fields: string[]): ScriptPipeline;
};
const redis = new Redis(config.REDIS_URL) as Scripts;
redis.defineCommand("acRenew", {
    numberOfKeys: 1,
    lua: `${IF_LEASED} return redis.call('PEXPIRE', KEYS[1], ARGV[2])`,
});
redis.defineCommand("acCommitSegment", {
    numberOfKeys: 2,
    lua: `${IF_LEASED} redis.call('HSET', KEYS[2], 'cursor', ARGV[2], 'nseg', ARGV[3]) return 1`,
});
// Only for a track still known: a late `ended` must not resurrect the hash of a track already finalized.
redis.defineCommand("acEvent", {
    numberOfKeys: 2,
    lua: `if redis.call('EXISTS', KEYS[1]) == 0 then return 0 end
redis.call('HSET', KEYS[1], unpack(ARGV, 2))
if redis.call('HEXISTS', KEYS[1], 'startMs') == 1 then redis.call('SADD', KEYS[2], ARGV[1]) end
return 1`,
});
redis.defineCommand("acMarkDone", {
    numberOfKeys: 2,
    lua: `${IF_LEASED} redis.call('HSET', KEYS[2], 'done', 1) return 1`,
});

interface Meta extends TrackState {
    fld: string;
    sub: string;
    preSkip: string;
    startMs: string;
    seen: string;
    nseg?: string;
    /** Hello.encoder and End.stats (JSON), written by the gateway. */
    encoder?: string;
    stats?: string;
}

const owned = new Set<string>();
const busy = new Set<string>();
let stopping = false;

const segmentKey = (m: Meta, trk: string, n: number) => `${m.fld}/.segments/${trk}/${String(n).padStart(6, "0")}`;

async function put(key: string, body: Buffer | string, contentType: string): Promise<void> {
    await s3.send(
        new PutObjectCommand({
            Bucket: BUCKET,
            Key: key,
            Body: body,
            ContentType: contentType,
        }),
    );
    bytesWritten.inc(Buffer.byteLength(body));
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
    const n = Number(meta.nseg ?? 0);
    // Same name on retry: a segment PUT before a crash but never committed is overwritten, not duplicated.
    await put(segmentKey(meta, trk, n), encodeSegment(entries), "application/octet-stream");
    await redis.acCommitSegment(keys.lease(trk), keys.meta(trk), ID, ids.at(-1)!, n + 1);
}

async function finalize(trk: string, meta: Meta): Promise<void> {
    const nseg = Number(meta.nseg ?? 0);
    const segKeys = Array.from({ length: nseg }, (_, i) => segmentKey(meta, trk, i));
    const base = `${meta.fld}/${meta.sub}-${meta.startMs}`;
    if (!meta.done) {
        const entries: StreamEntry[] = [];
        for (const key of segKeys) {
            const object = await s3.send(new GetObjectCommand({ Bucket: BUCKET, Key: key }));
            entries.push(...decodeSegment(Buffer.from(await object.Body!.transformToByteArray())));
        }
        entries.push(...(await readStream(trk, meta.cursor)).entries);
        const { ogg, json } = buildTrack(
            {
                trackId: trk,
                speaker: meta.sub,
                startMs: Number(meta.startMs),
                preSkip: Number(meta.preSkip),
                encoder: meta.encoder ?? "unknown",
                stats: meta.stats ? (JSON.parse(meta.stats) as unknown) : null,
            },
            entries,
        );
        await put(`${base}.ogg`, ogg, "audio/ogg");
        await put(`${base}.json`, json, "application/json");
        // From here the segments are no longer needed: a crash during clean-up must not rebuild from a partial set.
        if ((await redis.acMarkDone(keys.lease(trk), keys.meta(trk), ID)) !== 1) return;
        filesWritten.inc();
        const cause = finalizeCause(meta);
        tracksFinalized.inc({ cause });
        finalizeLag.observe({ cause }, (Date.now() - Number(meta.seen)) / 1000);
        log("info", "track finalized", {
            trackId: trk,
            key: `${base}.ogg`,
            bytes: ogg.length,
            segments: nseg,
        });
    }
    for (let i = 0; i < segKeys.length; i += 1000) {
        const batch = segKeys.slice(i, i + 1000).map((Key) => ({ Key }));
        await s3.send(
            new DeleteObjectsCommand({
                Bucket: BUCKET,
                Delete: { Objects: batch, Quiet: true },
            }),
        );
    }
    // Other consumers (transcriber) may still read the track's stream: §5 allows deleting it 30 s after `ended` at the
    // earliest, so it expires in 60 s.
    await redis
        .multi()
        .del(keys.meta(trk))
        .pexpire(keys.stream(trk), 60_000)
        .srem(keys.tracks, trk)
        .del(keys.lease(trk))
        .exec();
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
 * `started` / `ended` entries of audio:tracks, through our consumer group. Applying one is idempotent, so entries a
 * dead recorder left pending are simply claimed and applied again.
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
        const f = Object.fromEntries(Object.entries(fieldsOf(flat)).map(([k, v]) => [k, v.toString()]));
        if (!f.trk) continue;
        if (f.type === "started") {
            apply.acEvent(
                keys.meta(f.trk),
                keys.tracks,
                f.trk,
                "sub",
                f.sub ?? "",
                "fld",
                f.fld ?? "",
                "preSkip",
                f.preSkip ?? "0",
                "startMs",
                f.startMs ?? "",
            );
        } else if (f.type === "ended") {
            apply.acEvent(keys.meta(f.trk), keys.tracks, f.trk, "ended", "1");
        }
    }
    apply.xack(keys.events, RECORDERS_GROUP, ...entries.map(([id]) => id));
    await apply.exec();
}

async function tick(): Promise<void> {
    const now = Date.now();
    await consumeEvents();
    await balance(now);
    const candidates = [...owned].filter((trk) => !busy.has(trk));
    const read = redis.pipeline();
    for (const trk of candidates) read.hgetall(keys.meta(trk));
    const metas = (await read.exec()) ?? [];
    let oldest = now;
    for (const [, meta] of metas) {
        const state = meta as Meta | undefined;
        if (state?.startMs && !state.done) oldest = Math.min(oldest, unflushedSince(state));
    }
    oldestUnflushed.set((now - oldest) / 1000);
    candidates.forEach((trk, i) => {
        const meta = metas[i]?.[1] as Meta | undefined;
        const name = meta && nextAction(meta, now, TIMING);
        if (!name || busy.size >= CONCURRENCY) return;
        busy.add(trk);
        ACTIONS[name](trk, meta)
            .catch((error: unknown) => {
                errors.inc({ op: name });
                log("error", `${name} failed`, { trackId: trk, error: String(error) });
            })
            .finally(() => busy.delete(trk));
    });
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
        await new Promise((resolve) => {
            setTimeout(resolve, 1000);
        });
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
