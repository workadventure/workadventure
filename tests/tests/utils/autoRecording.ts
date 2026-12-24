import { execFileSync } from "child_process";
import { findContainer } from "./containers";

/**
 * The objects under this prefix of the recordings bucket whose key ends with `suffix`, read from inside the audio
 * recorder (it has the S3 keys).
 */
export async function readRecordings(prefix: string, suffix = ""): Promise<Record<string, Buffer>> {
    const recorder = await findContainer("audio-recorder");
    const script = `
        import { S3Client, ListObjectsV2Command, GetObjectCommand } from "@aws-sdk/client-s3";
        const s3 = new S3Client({
            endpoint: process.env.S3_ENDPOINT,
            region: process.env.S3_REGION,
            forcePathStyle: true,
            credentials: { accessKeyId: process.env.S3_ACCESS_KEY_ID, secretAccessKey: process.env.S3_SECRET_ACCESS_KEY },
        });
        const out = {};
        let ContinuationToken;
        do {
            const page = await s3.send(new ListObjectsV2Command({ Bucket: process.env.S3_BUCKET, Prefix: ${JSON.stringify(prefix)}, ContinuationToken }));
            for (const { Key } of page.Contents ?? []) {
                if (!Key.endsWith(${JSON.stringify(suffix)})) continue;
                const object = await s3.send(new GetObjectCommand({ Bucket: process.env.S3_BUCKET, Key }));
                out[Key] = Buffer.from(await object.Body.transformToByteArray()).toString("base64");
            }
            ContinuationToken = page.NextContinuationToken;
        } while (ContinuationToken);
        process.stdout.write(JSON.stringify(out));
    `;
    const output = execFileSync("docker", ["exec", "-i", recorder.Id, "node", "--input-type=module"], {
        input: script,
        maxBuffer: 256 * 1024 * 1024,
    });
    const objects = JSON.parse(output.toString()) as Record<string, string>;
    return Object.fromEntries(Object.entries(objects).map(([key, base64]) => [key, Buffer.from(base64, "base64")]));
}

export type ManifestTrack = {
    file: string | null;
    speaker: string;
    captureId: string;
    durationSeconds: number | null;
    timesFromCapture: boolean;
    encoder: string;
    browser: string | null;
    stats: {
        resentBatches: number;
        droppedSamples: number;
        vad?: boolean;
        heardSamples?: number;
        voicedSamples?: number;
    } | null;
};
export type Manifest = { meetingId: string; startedAt: string; endedAt: string; tracks: ManifestTrack[] };

/** The latest meeting of a room that started after this instant: its manifest, and the objects of its folder. */
export async function latestMeetingSince(
    roomSegment: string,
    sinceMs: number,
): Promise<{ manifest: Manifest; files: Record<string, Buffer> } | undefined> {
    const manifests = Object.entries(await readRecordings("auto-recordings/", "/manifest.json"))
        .filter(([key]) => key.includes(`/${roomSegment}/`))
        .map(([key, body]) => ({ key, manifest: JSON.parse(String(body)) as Manifest }))
        .filter(({ manifest }) => Date.parse(manifest.startedAt) >= sinceMs)
        .sort((a, b) => Date.parse(a.manifest.startedAt) - Date.parse(b.manifest.startedAt));
    const latest = manifests[manifests.length - 1];
    if (!latest) return undefined;
    const folder = latest.key.slice(0, -"manifest.json".length);
    return { manifest: latest.manifest, files: await readRecordings(folder) };
}

/**
 * What an Ogg Opus file says of itself (RFC 7845): the pre-skip of its OpusHead and, from the granule position of its
 * last page, how long it plays.
 */
export function oggOpusInfo(ogg: Buffer): { preSkip: number; durationSeconds: number } {
    let offset = 0;
    let pages = 0;
    let lastGranule = 0;
    let preSkip = -1;
    while (offset < ogg.length) {
        if (ogg.toString("latin1", offset, offset + 4) !== "OggS") {
            throw new Error(`No Ogg page at byte ${offset}`);
        }
        const granule = Number(ogg.readBigInt64LE(offset + 6));
        const segments = ogg[offset + 26];
        let size = 0;
        for (let i = 0; i < segments; i++) size += ogg[offset + 27 + i];
        const body = offset + 27 + segments;
        if (pages === 0) {
            if (ogg.toString("latin1", body, body + 8) !== "OpusHead") throw new Error("No OpusHead");
            preSkip = ogg.readUInt16LE(body + 10);
        }
        if (granule >= 0) lastGranule = granule;
        pages++;
        offset = body + size;
    }
    return { preSkip, durationSeconds: (lastGranule - preSkip) / 48000 };
}
