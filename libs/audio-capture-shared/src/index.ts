// Small pieces both services share: logging, env, Redis keys, the metrics/health HTTP server.
import { createServer } from "node:http";
import { BinaryReader, WireType } from "@bufbuild/protobuf/wire";
import { collectDefaultMetrics, register } from "prom-client";
import { z } from "zod";

export function log(level: "info" | "warn" | "error", msg: string, fields: Record<string, unknown> = {}): void {
    process.stdout.write(JSON.stringify({ time: new Date().toISOString(), level, msg, ...fields }) + "\n");
}

export const Port = z.coerce.number().int().min(1).max(65535);
export const PositiveInt = z.coerce.number().int().positive();
export const RedisUrl = z.string().url().default("redis://localhost:6379");

/** Parses the environment with a zod schema; a missing or malformed variable stops the service at boot, all listed. */
export function parseEnv<T extends z.ZodTypeAny>(schema: T, source: NodeJS.ProcessEnv = process.env): z.infer<T> {
    const result = schema.safeParse(source);
    if (!result.success) {
        const issues = result.error.issues.map((issue) => `  ${issue.path.join(".")}: ${issue.message}`);
        throw new Error(`Invalid environment:\n${issues.join("\n")}`);
    }
    return result.data as z.infer<T>;
}

/**
 * Redis layout. Frozen by CONTRACT.md §5 (read by other consumers):
 *   audio:tracks         stream of `started` (trk, sub, fld, preSkip, startMs) and `ended` (trk, lastSeq) entries
 *   audio:track:<trk>    stream of `frames` (seq, msg = AudioFrames bytes) and `sync` (msg = SyncPoint bytes) entries
 * Ours (audio:x:):
 *   audio:x:t:<trk>      hash: fld, sub, preSkip, last (highest durable seq), startMs, seen (last activity, ms), ended
 *                        (gateway); cursor (last stream id copied to S3), segs (names of the segments, in order), done
 *                        (recorder). Once the track is final only `last`, `cursor` and the Hello fields stay, so a
 *                        client back from a long outage resumes at `last` in a new file. Expires after META_TTL_MS.
 *   audio:x:tracks       set of tracks known to the recorders (from `started` entries)
 *   audio:x:lease:<trk>  recorder id owning the track
 *   audio:x:recorders    zset recorder id -> last heartbeat ms
 */
export const keys = {
    events: "audio:tracks",
    stream: (trk: string) => `audio:track:${trk}`,
    meta: (trk: string) => `audio:x:t:${trk}`,
    tracks: "audio:x:tracks",
    lease: (trk: string) => `audio:x:lease:${trk}`,
    recorders: "audio:x:recorders",
};
export const RECORDERS_GROUP = "recorders";
/** Refreshed by every Hello and while a connection is open: long enough for a recorder outage, and nothing leaks. */
export const META_TTL_MS = 24 * 3600 * 1000;

/** Limits of CONTRACT.md §3.9: the recorder fills the timeline in memory, so a client must not be able to stretch it. */
const SAMPLES_PER_PACKET = 960;
export const MAX_TRACK_SAMPLES = 24 * 3600 * 48_000;
const MAX_SILENCE_SAMPLES = 60 * 48_000;
const MAX_BATCH_PACKETS = 50;
export const MAX_PRE_SKIP = 0xffff; // 16 bits in the OpusHead

/** Whether an AudioFrames message respects the limits. The gateway refuses the others, the recorder skips them. */
export function isWithinLimits(frames: {
    firstSampleIndex: number;
    opus: Uint8Array[];
    silence: boolean;
    sampleCount: number;
}): boolean {
    const samples = frames.silence ? frames.sampleCount : frames.opus.length * SAMPLES_PER_PACKET;
    return (
        frames.firstSampleIndex >= 0 &&
        frames.firstSampleIndex + samples <= MAX_TRACK_SAMPLES &&
        (frames.silence
            ? samples <= MAX_SILENCE_SAMPLES
            : frames.opus.length <= MAX_BATCH_PACKETS && frames.opus.every((packet) => packet.byteLength > 0))
    );
}

/** Serves /metrics (with the process metrics: CPU, memory, event loop lag, GC) and /healthz. */
export function serveMetrics(port: number, isReady: () => boolean): void {
    collectDefaultMetrics();
    createServer((req, res) => {
        if (req.url === "/metrics") {
            register.metrics().then(
                (body) => res.writeHead(200, { "Content-Type": register.contentType }).end(body),
                (error: unknown) => res.writeHead(500).end(String(error)),
            );
        } else if (req.url === "/healthz") {
            res.writeHead(isReady() ? 200 : 503).end();
        } else {
            res.writeHead(404).end();
        }
    }).listen(port);
}

/**
 * The bytes of field `fieldNo` (2 = frames, 4 = sync) of an AudioClientMessage, exactly as received: the streams store
 * the inner AudioFrames / SyncPoint message (CONTRACT.md §5), and re-encoding the decoded one could change its bytes.
 * Last occurrence wins, like the decoder.
 */
export function innerMessage(raw: Uint8Array, fieldNo: number): Uint8Array {
    const reader = new BinaryReader(raw);
    let found: Uint8Array | undefined;
    while (reader.pos < reader.len) {
        const [no, wireType] = reader.tag();
        if (no === fieldNo && wireType === WireType.LengthDelimited) found = reader.bytes();
        else reader.skip(wireType);
    }
    if (!found) throw new Error(`field ${fieldNo} not found`);
    return found;
}
