import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import protobuf from "protobufjs";
import { importPKCS8, SignJWT } from "jose";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));

export const SAMPLES_PER_PACKET = 960;
export const SILENCE_PACKET = Buffer.from([0xf8, 0xff, 0xfe]);

// ---------- protobuf ----------

const root = protobuf.loadSync(here("../proto/audio_ingest.proto"));
const ClientMessage = root.lookupType("workadventure.audio.AudioClientMessage");
const ServerMessage = root.lookupType("workadventure.audio.AudioServerMessage");
export const StopReason = root.lookupEnum("workadventure.audio.Stop.Reason").valuesById;

export function encodeClient(message) {
    return ClientMessage.encode(ClientMessage.fromObject(message)).finish();
}

export function decodeServer(bytes) {
    return ServerMessage.toObject(ServerMessage.decode(new Uint8Array(bytes)), { longs: Number, enums: String });
}

// ---------- JWT ----------

let privateKey;
export async function mintToken({ sub, trk, fld, ttlSeconds = 120 }) {
    privateKey ??= await importPKCS8(readFileSync(here("keys/TEST-ONLY-es256-private.pem"), "utf8"), "ES256");
    return new SignJWT({ trk, fld })
        .setProtectedHeader({ alg: "ES256" })
        .setSubject(sub)
        .setIssuedAt()
        .setExpirationTime(`${ttlSeconds}s`)
        .sign(privateKey);
}

// ---------- Ogg ----------

/** Splits an Ogg file into its pages and the packets of its (single) logical stream. */
export function parseOgg(buffer) {
    const pages = [];
    const packets = [];
    let pending = [];
    let offset = 0;
    while (offset < buffer.length) {
        if (buffer.toString("latin1", offset, offset + 4) !== "OggS") {
            throw new Error(`No Ogg capture pattern at offset ${offset}`);
        }
        const flags = buffer[offset + 5];
        const granule = buffer.readBigInt64LE(offset + 6);
        const segmentCount = buffer[offset + 26];
        const lacing = buffer.subarray(offset + 27, offset + 27 + segmentCount);
        let body = offset + 27 + segmentCount;
        pages.push({ flags, granule });
        for (const size of lacing) {
            pending.push(buffer.subarray(body, body + size));
            body += size;
            if (size < 255) {
                packets.push(Buffer.concat(pending));
                pending = [];
            }
        }
        offset = body;
    }
    if (pending.length > 0) throw new Error("Ogg ends inside a packet");
    return { pages, packets };
}

/** The 20 ms Opus packets of the fixture, used as the "microphone". */
export function loadFixture() {
    const { packets } = parseOgg(readFileSync(here("fixtures/tone-10s.ogg")));
    const preSkip = packets[0].readUInt16LE(10);
    return { preSkip, packets: packets.slice(2) };
}

// ---------- latency histogram (0.25 ms buckets up to 2 s) ----------

const BUCKET_MS = 0.25;
const BUCKETS = 8000;

export function newHistogram() {
    return { counts: new Array(BUCKETS + 1).fill(0), total: 0, max: 0 };
}

export function record(histogram, ms) {
    histogram.counts[Math.min(BUCKETS, Math.floor(ms / BUCKET_MS))]++;
    histogram.total++;
    histogram.max = Math.max(histogram.max, ms);
}

export function merge(target, source) {
    source.counts.forEach((count, i) => (target.counts[i] += count));
    target.total += source.total;
    target.max = Math.max(target.max, source.max);
    return target;
}

export function percentile(histogram, p) {
    if (histogram.total === 0) return NaN;
    const rank = Math.ceil(histogram.total * p);
    let seen = 0;
    for (let i = 0; i <= BUCKETS; i++) {
        seen += histogram.counts[i];
        if (seen >= rank) return i === BUCKETS ? histogram.max : (i + 1) * BUCKET_MS;
    }
    return histogram.max;
}
