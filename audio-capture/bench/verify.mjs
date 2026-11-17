import { GetObjectCommand, ListObjectsV2Command, S3Client } from "@aws-sdk/client-s3";
import { parseOgg, SAMPLES_PER_PACKET, SILENCE_PACKET } from "./lib.mjs";

export const s3 = new S3Client({
    endpoint: process.env.BENCH_S3_ENDPOINT ?? "http://localhost:19000",
    region: "eu-west-1",
    forcePathStyle: true,
    credentials: { accessKeyId: "rustfs-access-key", secretAccessKey: "rustfs-secret-access-key" },
});
const BUCKET = "recordings";

async function list(prefix) {
    const keys = [];
    let token;
    do {
        const page = await s3.send(new ListObjectsV2Command({ Bucket: BUCKET, Prefix: prefix, ContinuationToken: token }));
        for (const object of page.Contents ?? []) keys.push(object.Key);
        token = page.NextContinuationToken;
    } while (token);
    return keys;
}

async function get(key) {
    const response = await s3.send(new GetObjectCommand({ Bucket: BUCKET, Key: key }));
    return Buffer.from(await response.Body.transformToByteArray());
}

/** Waits for the track's .ogg and .json, then checks them against what the client produced. Returns a list of problems. */
export async function verifyTrack(client, { timeoutMs = 60_000 } = {}) {
    const prefix = `${client.fld}/${client.sub}-`;
    const deadline = Date.now() + timeoutMs;
    let keys = [];
    while (Date.now() < deadline) {
        keys = (await list(prefix)).filter((key) => !key.includes("/.segments/"));
        if (keys.some((k) => k.endsWith(".ogg")) && keys.some((k) => k.endsWith(".json"))) break;
        await new Promise((r) => setTimeout(r, 1000));
    }
    const oggKeys = keys.filter((k) => k.endsWith(".ogg"));
    const jsonKeys = keys.filter((k) => k.endsWith(".json"));
    if (oggKeys.length !== 1 || jsonKeys.length !== 1) {
        return [`${client.trk}: expected 1 .ogg and 1 .json under ${prefix}, found ${JSON.stringify(keys)}`];
    }

    const problems = [];
    const fail = (message) => problems.push(`${client.trk}: ${message}`);
    const sidecar = JSON.parse((await get(jsonKeys[0])).toString("utf8"));
    const { pages, packets } = parseOgg(await get(oggKeys[0]));

    // Expected timeline, slot by slot.
    const origin = client.batches[0].first;
    const last = client.batches.at(-1);
    const totalSlots = (last.first + last.count * SAMPLES_PER_PACKET - origin) / SAMPLES_PER_PACKET;
    const expected = new Array(totalSlots).fill(null); // null = lost
    for (const batch of client.batches) {
        const slot0 = (batch.first - origin) / SAMPLES_PER_PACKET;
        for (let i = 0; i < batch.count; i++) {
            expected[slot0 + i] = batch.silence
                ? SILENCE_PACKET
                : client.fixture.packets[(batch.fixtureStart + i) % client.fixture.packets.length];
        }
    }
    const lost = [];
    expected.forEach((packet, slot) => {
        if (packet !== null) return;
        const from = slot * SAMPLES_PER_PACKET;
        if (lost.length && lost.at(-1)[1] === from) lost.at(-1)[1] += SAMPLES_PER_PACKET;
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
        if (!audio[slot].equals(want) && mismatches++ < 3) fail(`slot ${slot} holds the wrong packet`);
    }
    if (mismatches > 3) fail(`${mismatches} slots hold the wrong packet in total`);

    const lastPage = pages.at(-1);
    const wantGranule = BigInt(client.fixture.preSkip + totalSlots * SAMPLES_PER_PACKET);
    if (lastPage.granule !== wantGranule) fail(`final granule ${lastPage.granule}, expected ${wantGranule}`);
    if (!(lastPage.flags & 0x04)) fail("last page has no EOS flag");

    // Sidecar.
    const want = { trackId: client.trk, speaker: client.sub, sampleRate: 48000, firstSampleIndex: origin, sampleCount: totalSlots * SAMPLES_PER_PACKET };
    for (const [field, value] of Object.entries(want)) {
        if (sidecar[field] !== value) fail(`json.${field} = ${JSON.stringify(sidecar[field])}, expected ${JSON.stringify(value)}`);
    }
    if (JSON.stringify(sidecar.lostSamples) !== JSON.stringify(lost)) {
        fail(`json.lostSamples = ${JSON.stringify(sidecar.lostSamples)}, expected ${JSON.stringify(lost)}`);
    }
    if (!oggKeys[0].endsWith(`-${sidecar.startMs}.ogg`)) fail(`file name does not end with startMs ${sidecar.startMs}`);
    if (client.expectClock) {
        const clock = sidecar.clock;
        if (!clock) fail("json.clock is null");
        else if (Math.abs(clock.a - 1) > 0.01 || Math.abs(clock.b + (origin / 48) * clock.a - sidecar.startMs) > 60_000) {
            fail(`json.clock looks wrong: ${JSON.stringify(clock)}`);
        }
    }
    return problems;
}

/** Temporary segments must be gone once every track is final. */
export async function leftoverSegments(fld) {
    return (await list(`${fld}/.segments/`)).length;
}
