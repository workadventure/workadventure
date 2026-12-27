// Turns the stored client messages of one track into the final .ogg and .json (CONTRACT.md §4). Pure.
import { AudioFrames, SyncPoint } from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import { isWithinLimits, MAX_PRE_SKIP, MAX_TRACK_SAMPLES } from "@workadventure/audio-capture-shared";
import { fitClock, type SyncSample } from "./clock";
import { writeOggOpus } from "./ogg";

export const SAMPLES_PER_PACKET = 960;
export const SILENCE_PACKET = new Uint8Array([0xf8, 0xff, 0xfe]);

export interface TrackInfo {
    trackId: string;
    speaker: string;
    startMs: number;
    /** When its last batch became durable, same clock as startMs. */
    endMs: number;
    preSkip: number;
    /** How the browser encoded ("webcodecs", "wasm", "unknown"). */
    encoder: string;
    /** CaptureStats the browser sent with End, null if it never ended cleanly. */
    stats: unknown;
}

/** One entry of `audio:track:<trk>` (CONTRACT.md §5): msg is the AudioFrames or SyncPoint protobuf. */
export interface StreamEntry {
    type: "frames" | "sync";
    msg: Uint8Array;
}

/** Segments on S3 are the stream entries in order: type (0 = frames, 1 = sync, 1 byte), length (u32 LE), msg. */
export function encodeSegment(entries: StreamEntry[]): Buffer {
    const parts: Buffer[] = [];
    for (const { type, msg } of entries) {
        const header = Buffer.alloc(5);
        header[0] = type === "frames" ? 0 : 1;
        header.writeUInt32LE(msg.byteLength, 1);
        parts.push(header, Buffer.from(msg.buffer, msg.byteOffset, msg.byteLength));
    }
    return Buffer.concat(parts);
}

export function decodeSegment(bytes: Buffer): StreamEntry[] {
    const out: StreamEntry[] = [];
    for (let offset = 0; offset < bytes.length; ) {
        const len = bytes.readUInt32LE(offset + 1);
        out.push({
            type: bytes[offset] === 0 ? "frames" : "sync",
            msg: bytes.subarray(offset + 5, offset + 5 + len),
        });
        offset += 5 + len;
    }
    return out;
}

/** Below this, the time beyond the audio is RTT noise (a point is off by up to rtt / 2). */
const REALIGN_TOLERANCE_MS = 60;

/** How far a track may reach beyond startMs..endMs: the first batch waits for the connection, clocks differ. */
const WALL_CLOCK_MARGIN_MS = 60_000;

/**
 * Each value or, inside the series, the median of it and its two neighbours: a point off alone (RTT spike, late
 * timer) is ignored, a drift or a jump that stays goes through. The last one needs the point before to agree.
 */
function steady(values: number[]): number[] {
    return values.map((value, i) => {
        const before = values[i - 1];
        const after = values[i + 1];
        if (before === undefined) return value;
        if (after === undefined) return Math.min(before, value);
        return [before, value, after].sort((a, b) => a - b)[1]!;
    });
}

/**
 * Puts back the time the browser did not capture. A browser that misses audio render deadlines (busy machine) sends
 * contiguous sample indexes for less audio than time passed; glued together, the file gets shorter than the meeting
 * and drifts from the other tracks. The wall-clock time beyond the audio time, since the first sync point or the last
 * insertion, is inserted as silence where the point that takes it past the tolerance stands, and reported in
 * lostSamples: a slow drift (a sync point a second, a few ms lost each) adds up. Sync points come from the browser:
 * whatever they say, no more than `maxInserted` packets are added. Mutates `packets` and `lostSamples`.
 */
export function realign(
    packets: Uint8Array[],
    lostSamples: [number, number][],
    syncs: SyncSample[],
    origin: number,
    maxInserted: number,
): void {
    const points = syncs
        .filter((p) => p.sampleIndex >= origin)
        .sort((a, b) => a.sampleIndex - b.sampleIndex)
        .map((p) => ({
            slot: Math.floor((p.sampleIndex - origin) / SAMPLES_PER_PACKET),
            wallMs: p.clientPerfNowMs + p.serverOffsetMs,
            audioMs: p.sampleIndex / 48,
        }))
        .filter((p) => p.slot <= packets.length);
    // How far the wall clock is ahead of the audio at each point, against the first one: it grows as audio is lost.
    const aheadMs = steady(points.map((p) => p.wallMs - p.audioMs));
    const inserts: { slot: number; count: number }[] = [];
    let room = maxInserted;
    let baseMs = aheadMs[0] ?? 0;
    for (let i = 1; i < points.length; i++) {
        const lostMs = aheadMs[i]! - baseMs;
        if (lostMs > REALIGN_TOLERANCE_MS) {
            const count = Math.min(Math.round(lostMs / 20), room);
            if (count <= 0) break;
            room -= count;
            inserts.push({ slot: points[i]!.slot, count });
            baseMs += count * 20;
        }
        // A context running a little fast must not bank credit against the losses that come later.
        baseMs = Math.min(baseMs, aheadMs[i]! + REALIGN_TOLERANCE_MS);
    }
    // From the end, each packet and each range moved once: a long track may have thousands of insertions.
    let from = packets.length;
    let to = from + inserts.reduce((sum, { count }) => sum + count, 0);
    let range = lostSamples.length - 1;
    packets.length = to;
    for (const { slot, count } of inserts.reverse()) {
        const shift = (to - from) * SAMPLES_PER_PACKET;
        for (; range >= 0 && lostSamples[range]![0] >= slot * SAMPLES_PER_PACKET; range--) {
            lostSamples[range]![0] += shift;
            lostSamples[range]![1] += shift;
        }
        while (from > slot) packets[--to] = packets[--from]!;
        for (let i = 0; i < count; i++) packets[--to] = SILENCE_PACKET;
        lostSamples.push([to * SAMPLES_PER_PACKET, (to + count) * SAMPLES_PER_PACKET]);
    }
    lostSamples.sort((a, b) => a[0] - b[0]);
}

export interface BuiltTrack {
    ogg: Buffer;
    json: string;
    seconds: number;
    lostSeconds: number;
    /** Wall-clock ms per audio ms (CONTRACT.md §4), null without two sync points. Above 1, the browser lost audio. */
    clockSlope: number | null;
}

/** Frames come in seq order with no duplicates: the gateway guarantees it. */
export function buildTrack(info: TrackInfo, entries: StreamEntry[]): BuiltTrack {
    const packets: Uint8Array[] = [];
    const lostSamples: [number, number][] = [];
    const syncs: SyncSample[] = [];
    let origin: number | undefined;

    for (const { type, msg } of entries) {
        if (type === "sync") {
            const p = SyncPoint.decode(msg);
            // Unchecked input: a time the server did not see, or not a number, says nothing about this track.
            const wallMs = p.clientPerfNowMs + p.serverOffsetMs;
            const plausible =
                wallMs >= info.startMs - WALL_CLOCK_MARGIN_MS && wallMs <= info.endMs + WALL_CLOCK_MARGIN_MS;
            if (plausible && Number.isFinite(p.rttMs)) syncs.push(p);
            continue;
        }
        const f = AudioFrames.decode(msg);
        if (!isWithinLimits(f)) continue; // The gateway refuses these: one must not make the whole track unwritable.
        origin ??= f.firstSampleIndex;
        const slot = Math.floor((f.firstSampleIndex - origin) / SAMPLES_PER_PACKET);
        if (slot > packets.length) {
            // Nobody sent this audio: fill with silence and report it.
            lostSamples.push([packets.length * SAMPLES_PER_PACKET, slot * SAMPLES_PER_PACKET]);
            while (packets.length < slot) packets.push(SILENCE_PACKET);
        }
        const batch = f.silence
            ? new Array<Uint8Array>(Math.floor(f.sampleCount / SAMPLES_PER_PACKET)).fill(SILENCE_PACKET)
            : f.opus;
        // Overlap is a client bug (the contract excludes it): keep what is already there.
        packets.push(...batch.slice(packets.length - slot));
    }

    if (origin !== undefined) {
        // Time is lost while the server sees the track live. The file may hold more than that: the audio kept through
        // an outage opens it, all at once. The track limit still holds, as the file is built in memory.
        const livePackets = Math.floor((info.endMs - info.startMs + WALL_CLOCK_MARGIN_MS) / 20);
        const room = MAX_TRACK_SAMPLES / SAMPLES_PER_PACKET - packets.length;
        realign(packets, lostSamples, syncs, origin, Math.max(0, Math.min(livePackets, room)));
    }

    const sidecar = {
        trackId: info.trackId,
        speaker: info.speaker,
        startMs: info.startMs,
        sampleRate: 48000,
        firstSampleIndex: origin ?? 0,
        sampleCount: packets.length * SAMPLES_PER_PACKET,
        lostSamples,
        clock: fitClock(syncs),
        encoder: info.encoder,
        stats: info.stats,
    };
    return {
        ogg: writeOggOpus(packets, Math.min(info.preSkip, MAX_PRE_SKIP)),
        json: JSON.stringify(sidecar, null, 2),
        seconds: sidecar.sampleCount / 48000,
        lostSeconds: lostSamples.reduce((sum, [from, to]) => sum + to - from, 0) / 48000,
        clockSlope: sidecar.clock?.a ?? null,
    };
}
