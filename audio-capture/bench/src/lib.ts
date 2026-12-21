import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { importPKCS8, SignJWT } from "jose";
import { AudioClientMessage, AudioServerMessage } from "@workadventure/messages/src/ts-proto-generated/audio_ingest";

/** A path relative to the bench directory. */
export const here = (p: string) => fileURLToPath(new URL(`../${p}`, import.meta.url));

export const SAMPLES_PER_PACKET = 960;
export const SILENCE_PACKET = Buffer.from([0xf8, 0xff, 0xfe]);

// ---------- protobuf ----------

type ClientPayload = NonNullable<AudioClientMessage["message"]>;
export type ServerPayload = AudioServerMessage["message"];

/** Encodes one client message; omitted fields take their protobuf default. */
export function encodeClient(message: ClientPayload): Uint8Array {
    return AudioClientMessage.encode(AudioClientMessage.fromPartial({ message })).finish();
}

export function decodeServer(bytes: Uint8Array): ServerPayload {
    return AudioServerMessage.decode(bytes).message;
}

// ---------- JWT ----------

let privateKey: Promise<CryptoKey> | undefined;
export async function mintToken(claims: {
    sub: string;
    trk: string;
    fld: string;
    ttlSeconds?: number;
}): Promise<string> {
    privateKey ??= importPKCS8(readFileSync(here("keys/TEST-ONLY-es256-private.pem"), "utf8"), "ES256");
    return new SignJWT({ trk: claims.trk, fld: claims.fld })
        .setProtectedHeader({ alg: "ES256" })
        .setSubject(claims.sub)
        .setIssuedAt()
        .setExpirationTime(`${claims.ttlSeconds ?? 120}s`)
        .sign(await privateKey);
}

// ---------- Ogg ----------

export interface OggPage {
    flags: number;
    granule: bigint;
}

/** Splits an Ogg file into its pages and the packets of its (single) logical stream. */
export function parseOgg(buffer: Buffer): { pages: OggPage[]; packets: Buffer[] } {
    const pages: OggPage[] = [];
    const packets: Buffer[] = [];
    let pending: Buffer[] = [];
    let offset = 0;
    while (offset < buffer.length) {
        if (buffer.toString("latin1", offset, offset + 4) !== "OggS") {
            throw new Error(`No Ogg capture pattern at offset ${offset}`);
        }
        const segmentCount = buffer.readUInt8(offset + 26);
        const lacing = buffer.subarray(offset + 27, offset + 27 + segmentCount);
        let body = offset + 27 + segmentCount;
        pages.push({ flags: buffer.readUInt8(offset + 5), granule: buffer.readBigInt64LE(offset + 6) });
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

export interface Fixture {
    preSkip: number;
    packets: Buffer[];
}

/** The 20 ms Opus packets of the fixture, used as the "microphone". */
export function loadFixture(): Fixture {
    const { packets } = parseOgg(readFileSync(here("fixtures/tone-10s.ogg")));
    const head = packets[0];
    if (!head) throw new Error("empty fixture");
    return { preSkip: head.readUInt16LE(10), packets: packets.slice(2) };
}

// ---------- latency histogram (0.25 ms buckets up to 2 s) ----------

const BUCKET_MS = 0.25;
const BUCKETS = 8000;

export interface Histogram {
    counts: number[];
    total: number;
    max: number;
}

export function newHistogram(): Histogram {
    return { counts: new Array<number>(BUCKETS + 1).fill(0), total: 0, max: 0 };
}

export function record(histogram: Histogram, ms: number): void {
    const i = Math.min(BUCKETS, Math.floor(ms / BUCKET_MS));
    histogram.counts[i] = (histogram.counts[i] ?? 0) + 1;
    histogram.total++;
    histogram.max = Math.max(histogram.max, ms);
}

export function merge(target: Histogram, source: Histogram): Histogram {
    source.counts.forEach((count, i) => {
        target.counts[i] = (target.counts[i] ?? 0) + count;
    });
    target.total += source.total;
    target.max = Math.max(target.max, source.max);
    return target;
}

export function percentile(histogram: Histogram, p: number): number {
    if (histogram.total === 0) return NaN;
    const rank = Math.ceil(histogram.total * p);
    let seen = 0;
    for (let i = 0; i <= BUCKETS; i++) {
        seen += histogram.counts[i] ?? 0;
        if (seen >= rank) return i === BUCKETS ? histogram.max : (i + 1) * BUCKET_MS;
    }
    return histogram.max;
}

export const sleep = (ms: number) =>
    new Promise<void>((resolve) => {
        setTimeout(resolve, ms);
    });
