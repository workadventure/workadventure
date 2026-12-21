/* eslint-disable no-await-in-loop -- polling S3 until the recorder is done */
import { GetObjectCommand, ListObjectsV2Command, S3Client } from "@aws-sdk/client-s3";
import { parseOgg, SAMPLES_PER_PACKET, SILENCE_PACKET, sleep } from "./lib";
import type { TrackClient } from "./client";

export const s3 = new S3Client({
    endpoint: process.env.BENCH_S3_ENDPOINT ?? "http://localhost:18000",
    region: "eu-west-1",
    forcePathStyle: true,
    credentials: { accessKeyId: "rustfs-access-key", secretAccessKey: "rustfs-secret-access-key" },
});
const BUCKET = "recordings";

async function list(prefix: string): Promise<string[]> {
    const keys: string[] = [];
    let token: string | undefined;
    do {
        const page = await s3.send(
            new ListObjectsV2Command({ Bucket: BUCKET, Prefix: prefix, ContinuationToken: token }),
        );
        for (const object of page.Contents ?? []) if (object.Key) keys.push(object.Key);
        token = page.NextContinuationToken;
    } while (token);
    return keys;
}

async function get(key: string): Promise<Buffer> {
    const response = await s3.send(new GetObjectCommand({ Bucket: BUCKET, Key: key }));
    if (!response.Body) throw new Error(`${key} has no body`);
    return Buffer.from(await response.Body.transformToByteArray());
}

interface Sidecar {
    trackId?: string;
    speaker?: string;
    startMs?: number;
    sampleRate?: number;
    firstSampleIndex?: number;
    sampleCount?: number;
    lostSamples?: [number, number][];
    clock?: { a: number; b: number } | null;
    encoder?: string;
    stats?: { resentBatches?: number } | null;
}

/** Waits for the track's .ogg and .json, then checks them against what the client produced. Returns the problems. */
export async function verifyTrack(client: TrackClient, timeoutMs = 60_000): Promise<string[]> {
    const prefix = `${client.fld}/${client.sub}-`;
    const deadline = Date.now() + timeoutMs;
    let keys: string[] = [];
    while (Date.now() < deadline) {
        keys = (await list(prefix)).filter((key) => !key.includes("/.segments/"));
        if (keys.some((k) => k.endsWith(".ogg")) && keys.some((k) => k.endsWith(".json"))) break;
        await sleep(1000);
    }
    const oggKeys = keys.filter((k) => k.endsWith(".ogg"));
    const jsonKeys = keys.filter((k) => k.endsWith(".json"));
    const [oggKey] = oggKeys;
    const [jsonKey] = jsonKeys;
    if (oggKeys.length !== 1 || jsonKeys.length !== 1 || !oggKey || !jsonKey) {
        return [`${client.trk}: expected 1 .ogg and 1 .json under ${prefix}, found ${JSON.stringify(keys)}`];
    }

    const problems: string[] = [];
    const fail = (message: string) => problems.push(`${client.trk}: ${message}`);
    const sidecar = JSON.parse((await get(jsonKey)).toString("utf8")) as Sidecar;
    const { pages, packets } = parseOgg(await get(oggKey));

    // Expected timeline, slot by slot (null = lost).
    const firstBatch = client.batches[0];
    const lastBatch = client.batches.at(-1);
    if (!firstBatch || !lastBatch) return [`${client.trk}: the client sent nothing`];
    const origin = firstBatch.first;
    const totalSlots = (lastBatch.first + lastBatch.count * SAMPLES_PER_PACKET - origin) / SAMPLES_PER_PACKET;
    const expected = new Array<Buffer | null>(totalSlots).fill(null);
    for (const batch of client.batches) {
        const slot0 = (batch.first - origin) / SAMPLES_PER_PACKET;
        for (let i = 0; i < batch.count; i++) {
            expected[slot0 + i] = batch.silence
                ? SILENCE_PACKET
                : (client.fixture.packets[((batch.fixtureStart ?? 0) + i) % client.fixture.packets.length] ?? null);
        }
    }
    const lost: [number, number][] = [];
    expected.forEach((packet, slot) => {
        if (packet !== null) return;
        const from = slot * SAMPLES_PER_PACKET;
        const previous = lost.at(-1);
        if (previous && previous[1] === from) previous[1] += SAMPLES_PER_PACKET;
        else lost.push([from, from + SAMPLES_PER_PACKET]);
    });

    // OpusHead / OpusTags.
    const head = packets[0];
    if (head?.toString("latin1", 0, 8) !== "OpusHead") fail("first packet is not OpusHead");
    else {
        if (head[8] !== 1) fail(`OpusHead version ${head[8]}`);
        if (head[9] !== 1) fail(`OpusHead channels ${head[9]}`);
        if (head.readUInt16LE(10) !== client.fixture.preSkip) fail(`OpusHead preSkip ${head.readUInt16LE(10)}`);
        if (head.readUInt32LE(12) !== 48000) fail(`OpusHead input rate ${head.readUInt32LE(12)}`);
    }
    if (packets[1]?.toString("latin1", 0, 8) !== "OpusTags") fail("second packet is not OpusTags");

    // Audio packets, slot by slot.
    const audio = packets.slice(2);
    if (audio.length !== totalSlots) fail(`${audio.length} audio packets, expected ${totalSlots}`);
    let mismatches = 0;
    for (let slot = 0; slot < Math.min(audio.length, totalSlots); slot++) {
        const want = expected[slot] ?? SILENCE_PACKET;
        if (!audio[slot]?.equals(want) && mismatches++ < 3) fail(`slot ${slot} holds the wrong packet`);
    }
    if (mismatches > 3) fail(`${mismatches} slots hold the wrong packet in total`);

    const lastPage = pages.at(-1);
    const wantGranule = BigInt(client.fixture.preSkip + totalSlots * SAMPLES_PER_PACKET);
    if (lastPage?.granule !== wantGranule) fail(`final granule ${lastPage?.granule}, expected ${wantGranule}`);
    if (!lastPage || !(lastPage.flags & 0x04)) fail("last page has no EOS flag");

    // Sidecar.
    const want: Partial<Sidecar> = {
        trackId: client.trk,
        speaker: client.sub,
        sampleRate: 48000,
        firstSampleIndex: origin,
        sampleCount: totalSlots * SAMPLES_PER_PACKET,
        encoder: client.encoder,
    };
    for (const [field, value] of Object.entries(want)) {
        const got = sidecar[field as keyof Sidecar];
        if (got !== value) fail(`json.${field} = ${JSON.stringify(got)}, expected ${JSON.stringify(value)}`);
    }
    if (JSON.stringify(sidecar.lostSamples) !== JSON.stringify(lost)) {
        fail(`json.lostSamples = ${JSON.stringify(sidecar.lostSamples)}, expected ${JSON.stringify(lost)}`);
    }
    if (typeof sidecar.stats?.resentBatches !== "number") fail(`json.stats = ${JSON.stringify(sidecar.stats)}`);
    if (!oggKey.endsWith(`-${sidecar.startMs}.ogg`)) fail(`file name does not end with startMs ${sidecar.startMs}`);
    if (client.expectClock) {
        const clock = sidecar.clock;
        if (!clock) fail("json.clock is null");
        else if (
            Math.abs(clock.a - 1) > 0.01 ||
            Math.abs(clock.b + (origin / 48) * clock.a - (sidecar.startMs ?? 0)) > 60_000
        ) {
            fail(`json.clock looks wrong: ${JSON.stringify(clock)}`);
        }
    }
    return problems;
}

/** Temporary segments must be gone once every track is final. */
export async function leftoverSegments(fld: string): Promise<number> {
    return (await list(`${fld}/.segments/`)).length;
}
