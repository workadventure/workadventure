// AudioSink on Redis, writing the streams of CONTRACT.md §5. Each operation is one Lua script, so the
// "seq = last + 1" check and the write are atomic whatever gateway instance runs them (§3.8).
// One connection: scripts run in call order.
import type { Redis } from "ioredis";
import { keys, META_TTL_MS } from "@workadventure/audio-capture-shared";
import type { CaptureStats } from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import type { AudioSink, Encoder } from "./session";
import type { Claims } from "./jwt";

const NOW_MS = `local t = redis.call('TIME') local now = t[1] * 1000 + math.floor(t[2] / 1000)`;

const HELLO = `${NOW_MS}
redis.call('HSET', KEYS[1], 'fld', ARGV[1], 'sub', ARGV[2], 'preSkip', ARGV[3], 'encoder', ARGV[4], 'seen', now)
redis.call('PEXPIRE', KEYS[1], ${META_TTL_MS})
return tonumber(redis.call('HGET', KEYS[1], 'last') or '0')`;

// KEYS: meta, track stream, audio:tracks. ARGV: seq, AudioFrames bytes, trackId.
// No startMs: the track's first batch, or its first one since a recorder made it final (a client back from an outage
// longer than the idle timeout). Either way a new file starts, and the stream must lose the expiry set at the end.
const APPEND = `
local last = tonumber(redis.call('HGET', KEYS[1], 'last') or '0')
local seq = tonumber(ARGV[1])
if seq <= last then return last end
if seq > last + 1 then return -1 end
${NOW_MS}
redis.call('XADD', KEYS[2], 'MAXLEN', '~', 4000, '*', 'type', 'frames', 'seq', ARGV[1], 'msg', ARGV[2])
redis.call('HSET', KEYS[1], 'last', seq, 'seen', now)
if redis.call('HSETNX', KEYS[1], 'startMs', now) == 1 then
  redis.call('HDEL', KEYS[1], 'ended', 'stats')
  redis.call('PERSIST', KEYS[2])
  local m = redis.call('HMGET', KEYS[1], 'sub', 'fld', 'preSkip')
  redis.call('XADD', KEYS[3], 'MAXLEN', '~', 100000, '*', 'type', 'started', 'trk', ARGV[3],
    'sub', m[1], 'fld', m[2], 'preSkip', m[3], 'startMs', tostring(now))
end
return seq`;

// A SyncPoint before the first batch has no track to attach to yet: dropped (the next Pong brings another).
const SYNC = `if redis.call('HEXISTS', KEYS[1], 'startMs') == 0 then return 0 end
redis.call('XADD', KEYS[2], 'MAXLEN', '~', 4000, '*', 'type', 'sync', 'msg', ARGV[1]) return 1`;

// KEYS: meta, audio:tracks. ARGV: lastSeq, trackId, stats (JSON, may be empty). The `ended` entry is written once,
// even if End is replayed.
const END = `
local last = tonumber(redis.call('HGET', KEYS[1], 'last') or '0')
if last < tonumber(ARGV[1]) then return 0 end
if ARGV[3] ~= '' then redis.call('HSET', KEYS[1], 'stats', ARGV[3]) end
if redis.call('HSETNX', KEYS[1], 'ended', 1) == 1 then
  redis.call('XADD', KEYS[2], 'MAXLEN', '~', 100000, '*', 'type', 'ended', 'trk', ARGV[2], 'lastSeq', ARGV[1])
end
return 1`;

type Scripts = Redis & {
    acHello(meta: string, fld: string, sub: string, preSkip: number, encoder: string): Promise<number>;
    acAppend(meta: string, stream: string, events: string, seq: number, msg: Buffer, trk: string): Promise<number>;
    acSync(meta: string, stream: string, raw: Buffer): Promise<number>;
    acEnd(meta: string, events: string, lastSeq: number, trk: string, stats: string): Promise<number>;
};

export class RedisSink implements AudioSink {
    private readonly redis: Scripts;

    constructor(redis: Redis) {
        redis.defineCommand("acHello", { numberOfKeys: 1, lua: HELLO });
        redis.defineCommand("acAppend", { numberOfKeys: 3, lua: APPEND });
        redis.defineCommand("acSync", { numberOfKeys: 2, lua: SYNC });
        redis.defineCommand("acEnd", { numberOfKeys: 2, lua: END });
        this.redis = redis as Scripts;
    }

    hello(claims: Claims, preSkip: number, encoder: Encoder): Promise<number> {
        return this.redis.acHello(keys.meta(claims.trk), claims.fld, claims.sub, preSkip, encoder);
    }

    append(trackId: string, seq: number, frames: Uint8Array): Promise<number> {
        return this.redis.acAppend(
            keys.meta(trackId),
            keys.stream(trackId),
            keys.events,
            seq,
            toBuffer(frames),
            trackId,
        );
    }

    async sync(trackId: string, syncPoint: Uint8Array): Promise<void> {
        await this.redis.acSync(keys.meta(trackId), keys.stream(trackId), toBuffer(syncPoint));
    }

    async end(trackId: string, lastSeq: number, stats: CaptureStats | undefined): Promise<boolean> {
        const json = stats ? JSON.stringify(stats) : "";
        return (await this.redis.acEnd(keys.meta(trackId), keys.events, lastSeq, trackId, json)) === 1;
    }

    /** Liveness of open connections, so the recorder's idle timeout only fires on abandoned tracks. */
    async touch(trackIds: string[]): Promise<void> {
        if (trackIds.length === 0) return;
        const pipeline = this.redis.pipeline();
        const now = Date.now();
        for (const trk of trackIds) pipeline.hset(keys.meta(trk), "seen", now).pexpire(keys.meta(trk), META_TTL_MS);
        await pipeline.exec();
    }
}

function toBuffer(raw: Uint8Array): Buffer {
    return Buffer.from(raw.buffer, raw.byteOffset, raw.byteLength);
}
