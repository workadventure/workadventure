// Turns the stored client messages of one track into the final .ogg and .json (CONTRACT.md §4). Pure.
import { AudioFrames, SyncPoint } from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import { isWithinLimits, MAX_PRE_SKIP } from "@workadventure/audio-capture-shared";
import { fitClock, type SyncSample } from "./clock";
import { writeOggOpus } from "./ogg";

export const SAMPLES_PER_PACKET = 960;
export const SILENCE_PACKET = new Uint8Array([0xf8, 0xff, 0xfe]);

export interface TrackInfo {
    trackId: string;
    speaker: string;
    startMs: number;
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

/** Frames come in seq order with no duplicates: the gateway guarantees it. */
export function buildTrack(info: TrackInfo, entries: StreamEntry[]): { ogg: Buffer; json: string } {
    const packets: Uint8Array[] = [];
    const lostSamples: [number, number][] = [];
    const syncs: SyncSample[] = [];
    let origin: number | undefined;

    for (const { type, msg } of entries) {
        if (type === "sync") {
            syncs.push(SyncPoint.decode(msg));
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
    };
}
