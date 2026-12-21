import { GetObjectCommand, ListObjectsV2Command, S3Client } from "@aws-sdk/client-s3";
import { importPKCS8, SignJWT } from "jose";
import { z } from "zod";
import {
    AUDIO_CAPTURE_GATEWAY_URL,
    AUDIO_CAPTURE_PRIVATE_KEY,
    LIVEKIT_RECORDING_S3_ACCESS_KEY,
    LIVEKIT_RECORDING_S3_BUCKET,
    LIVEKIT_RECORDING_S3_ENDPOINT,
    LIVEKIT_RECORDING_S3_REGION,
    LIVEKIT_RECORDING_S3_SECRET_KEY,
} from "../Enum/EnvironmentVariable";

/** What the audio recorder writes next to each track's .ogg (audio-capture/CONTRACT.md, section 4). */
export const CapturedTrackSidecar = z.object({
    trackId: z.string(),
    speaker: z.string(),
    startMs: z.number(),
    sampleRate: z.number(),
    firstSampleIndex: z.number(),
    sampleCount: z.number(),
    lostSamples: z.array(z.tuple([z.number(), z.number()])),
    clock: z.object({ a: z.number(), b: z.number(), uncertaintyMs: z.number() }).nullable(),
    encoder: z.string(),
    stats: z
        .object({
            encodeMsPerSecondP50: z.number(),
            encodeMsPerSecondP95: z.number(),
            resentBatches: z.number(),
            droppedSamples: z.number(),
        })
        .nullable(),
});
export type CapturedTrack = z.infer<typeof CapturedTrackSidecar> & { file: string };

/**
 * The automatic recording when each browser captures its own microphone and streams it to the audio gateway, instead
 * of a LiveKit egress: it works in P2P too. The back only signs the gateway tokens and reads back what the recorder wrote.
 */
export interface BrowserAudioCapture {
    readonly gatewayUrl: string;
    /** A token for one Hello on the gateway (about 2 minutes). */
    sign(claims: { speaker: string; trackId: string; folder: string }): Promise<string>;
    /** The tracks the recorder finished in a meeting folder. */
    readTracks(folder: string): Promise<CapturedTrack[]>;
}

const TOKEN_TTL_SECONDS = 120;

let s3: S3Client | undefined;
export function recordingsS3(): S3Client {
    s3 ??= new S3Client({
        endpoint: LIVEKIT_RECORDING_S3_ENDPOINT,
        region: LIVEKIT_RECORDING_S3_REGION || "us-east-1",
        forcePathStyle: true,
        credentials:
            LIVEKIT_RECORDING_S3_ACCESS_KEY && LIVEKIT_RECORDING_S3_SECRET_KEY
                ? { accessKeyId: LIVEKIT_RECORDING_S3_ACCESS_KEY, secretAccessKey: LIVEKIT_RECORDING_S3_SECRET_KEY }
                : undefined,
    });
    return s3;
}

/** Signs the gateway tokens (audio-capture/CONTRACT.md, section 2) with this PKCS#8 ES256 key. */
export function tokenSigner(privateKeyPem: string): BrowserAudioCapture["sign"] {
    let key: ReturnType<typeof importPKCS8> | undefined;
    return async ({ speaker, trackId, folder }) => {
        key ??= importPKCS8(privateKeyPem, "ES256");
        return new SignJWT({ trk: trackId, fld: folder })
            .setProtectedHeader({ alg: "ES256" })
            .setSubject(speaker)
            .setIssuedAt()
            .setExpirationTime(`${TOKEN_TTL_SECONDS}s`)
            .sign(await key);
    };
}

/** The capture configured by the environment, or undefined: the automatic recording then uses the LiveKit egress. */
export function browserAudioCaptureFromEnv(): BrowserAudioCapture | undefined {
    const gatewayUrl = AUDIO_CAPTURE_GATEWAY_URL;
    const privateKeyPem = AUDIO_CAPTURE_PRIVATE_KEY;
    const bucket = LIVEKIT_RECORDING_S3_BUCKET;
    if (!gatewayUrl || !privateKeyPem || !bucket) {
        return undefined;
    }
    return {
        gatewayUrl,
        sign: tokenSigner(privateKeyPem),
        async readTracks(folder) {
            const client = recordingsS3();
            const keys: string[] = [];
            let continuationToken: string | undefined;
            do {
                // Pages come one after the other: each gives the token of the next.
                // eslint-disable-next-line no-await-in-loop
                const page = await client.send(
                    new ListObjectsV2Command({
                        Bucket: bucket,
                        Prefix: `${folder}/`,
                        ContinuationToken: continuationToken,
                    }),
                );
                for (const object of page.Contents ?? []) {
                    if (
                        object.Key?.endsWith(".json") &&
                        !object.Key.includes("/.segments/") &&
                        !object.Key.endsWith("/manifest.json")
                    ) {
                        keys.push(object.Key);
                    }
                }
                continuationToken = page.NextContinuationToken;
            } while (continuationToken);

            const tracks = await Promise.all(
                keys.map(async (key): Promise<CapturedTrack | undefined> => {
                    try {
                        const object = await client.send(new GetObjectCommand({ Bucket: bucket, Key: key }));
                        const sidecar = CapturedTrackSidecar.parse(
                            JSON.parse((await object.Body?.transformToString()) ?? ""),
                        );
                        return { ...sidecar, file: key.replace(/\.json$/, ".ogg") };
                    } catch (error) {
                        console.warn(`Could not read the captured track ${key}:`, error);
                        return undefined;
                    }
                }),
            );
            return tracks.filter((track): track is CapturedTrack => track !== undefined);
        },
    };
}

/** When the track's first sample was captured, in server time: the clock fit when there is one. */
export function capturedStartMs(track: CapturedTrack): number {
    return track.clock
        ? track.clock.a * ((track.firstSampleIndex * 1000) / track.sampleRate) + track.clock.b
        : track.startMs;
}
