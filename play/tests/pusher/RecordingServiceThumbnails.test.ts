import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../src/pusher/enums/EnvironmentVariable", async () => ({
    ...(await import("./mocks/pusherEnvironmentVariableMock")),
    LIVEKIT_RECORDING_S3_ENDPOINT: "https://s3.example.com",
    LIVEKIT_RECORDING_S3_CDN_ENDPOINT: "https://cdn.example.com",
    LIVEKIT_RECORDING_S3_ACCESS_KEY: "access-key",
    LIVEKIT_RECORDING_S3_SECRET_KEY: "secret-key",
    LIVEKIT_RECORDING_S3_BUCKET: "recordings",
    LIVEKIT_RECORDING_S3_REGION: "eu-west-1",
}));

const listedKeys: string[] = [];
const listPrefixes: (string | undefined)[] = [];
const deleted: string[] = [];
let failedKey: string | undefined;
let pagination: "stalled" | "split" | undefined;

vi.mock("@aws-sdk/client-s3", () => ({
    S3Client: class {
        send(command: { input: { Prefix?: string; Key?: string; Marker?: string } }) {
            if (command.input.Key) {
                if (command.input.Key === failedKey) return Promise.reject(new Error("Delete failed"));
                deleted.push(command.input.Key);
                return Promise.resolve({});
            }
            listPrefixes.push(command.input.Prefix);
            if (pagination === "stalled" && listPrefixes.length <= 2) {
                return Promise.resolve({ Contents: [{ Key: listedKeys[0] }], IsTruncated: true });
            }
            if (pagination === "split") {
                const first = !command.input.Marker;
                const page = first ? listedKeys.slice(0, 1) : listedKeys.slice(1);
                return Promise.resolve({ Contents: page.map((Key) => ({ Key })), IsTruncated: first });
            }
            return Promise.resolve({
                Contents: listedKeys
                    .filter((key) => !command.input.Prefix || key.startsWith(command.input.Prefix))
                    .map((key) => ({ Key: key, Size: 10 })),
                IsTruncated: false,
            });
        }
    },
    ListObjectsCommand: class {
        constructor(public readonly input: Record<string, unknown>) {}
    },
    GetObjectCommand: class {
        constructor(public readonly input: { Key: string }) {}
    },
    DeleteObjectCommand: class {
        constructor(public readonly input: { Key: string }) {}
    },
}));

vi.mock("@aws-sdk/s3-request-presigner", () => ({
    getSignedUrl: (_client: unknown, command: { input: { Key: string } }) =>
        Promise.resolve(`signed:${command.input.Key}`),
}));

import RecordingService from "../../src/pusher/services/RecordingService";

const USER = "user-uuid";
const TIMESTAMP = "2026-09-11T10:00:00";

function thumbnailKey(sequence: number): string {
    return `${USER}/thumbnail-${TIMESTAMP}_${sequence}.jpg`;
}

function givenRecording(thumbnailCount: number): void {
    listedKeys.length = 0;
    listedKeys.push(`${USER}/recording-${TIMESTAMP}.mp4`);
    for (let sequence = 1; sequence <= thumbnailCount; sequence++) {
        listedKeys.push(thumbnailKey(sequence));
    }
}

describe("RecordingService thumbnails", () => {
    beforeEach(() => {
        listPrefixes.length = 0;
        deleted.length = 0;
        failedKey = undefined;
        pagination = undefined;
    });

    it("keeps two sessions in the same second separate from each other and legacy files", async () => {
        const first = `${TIMESTAMP}-07ac97fb-68cf-44fe-810d-c1ad5b274de9`;
        const second = `${TIMESTAMP}-6c9cc8e9-cbb0-4b29-a278-7d48b40f294a`;
        const ids = [TIMESTAMP, first, second];
        listedKeys.length = 0;
        for (const id of ids) {
            listedKeys.push(`${USER}/recording-${id}.mp4`, `${USER}/thumbnail-${id}_1.jpg`);
        }
        const records = await RecordingService.getRecords(USER);
        expect(records.map((record) => record.baseFilename)).toEqual([
            `recording-${second}`,
            `recording-${first}`,
            `recording-${TIMESTAMP}`,
        ]);
        for (const id of ids) {
            const base = `recording-${id}`;
            const poster = `signed:${USER}/thumbnail-${id}_1.jpg`;
            expect(records.find((record) => record.baseFilename === base)).toMatchObject({
                timestamp: TIMESTAMP,
                videoFile: { filename: `${base}.mp4` },
                posterUrl: poster,
            });
        }
        expect(await RecordingService.getThumbnailUrls(USER, `recording-${first}`)).toEqual([
            `signed:${USER}/thumbnail-${first}_1.jpg`,
        ]);
        expect(await RecordingService.deleteRecord(USER, `recording-${first}.mp4`)).toBe(true);
        expect(deleted).toEqual([`${USER}/thumbnail-${first}_1.jpg`, `${USER}/recording-${first}.mp4`]);
    });

    it("keeps manifests, partial uploads and nested files out of recordings and previews", async () => {
        givenRecording(2);
        const video = listedKeys[0];
        const frame = `${USER}/thumbnail-${TIMESTAMP}_10.jpeg`;
        listedKeys.push(
            frame,
            `${video}.json`,
            `${USER}/archive/recording-${TIMESTAMP}.mp4`,
            `${USER}/thumbnail-${TIMESTAMP}_3.json`,
            `${USER}/thumbnail-${TIMESTAMP}_poster.jpg`,
            `${USER}/recording-2026-09-12T10:00:00.mp4.partial`,
        );
        const records = await RecordingService.getRecords(USER);
        expect(records).toHaveLength(1);
        expect(records[0].videoFile?.key).toBe(video);
        expect(records[0].posterUrl).toBe(`signed:${thumbnailKey(2)}`);
        expect(await RecordingService.getThumbnailUrls(USER, `recording-${TIMESTAMP}`)).toEqual([
            `signed:${thumbnailKey(2)}`,
            `signed:${frame}`,
        ]);
        expect(await RecordingService.deleteRecord(USER, `recording-${TIMESTAMP}.mp4`)).toBe(true);
        expect(deleted).toEqual([thumbnailKey(1), thumbnailKey(2), frame, video]);
    });

    it("keeps the video available for retry when deleting a thumbnail fails", async () => {
        givenRecording(2);
        failedKey = thumbnailKey(2);
        expect(await RecordingService.deleteRecord(USER, `recording-${TIMESTAMP}.mp4`)).toBe(false);
        expect(deleted).not.toContain(listedKeys[0]);
    });

    it("stops before deletion if a truncated listing repeats its last key", async () => {
        givenRecording(2);
        pagination = "stalled";
        expect(await RecordingService.deleteRecord(USER, `recording-${TIMESTAMP}.mp4`)).toBe(false);
        expect(listPrefixes).toHaveLength(2);
        expect(deleted).toEqual([]);
    });

    it("continues from the last key when S3 omits the next marker", async () => {
        givenRecording(2);
        pagination = "split";
        const records = await RecordingService.getRecords(USER);
        expect(records[0].posterUrl).toBe(`signed:${thumbnailKey(2)}`);
        expect(listPrefixes).toHaveLength(2);
    });

    it("orders full-width frame numbers and skips numbers outside the archive format", async () => {
        givenRecording(1);
        const prefix = `${USER}/thumbnail-${TIMESTAMP}_`;
        const earlier = `${prefix}9007199254740992.jpg`;
        const later = `${prefix}9007199254740993.jpg`;
        listedKeys.push(later, earlier, `${prefix}18446744073709551616.jpg`);
        expect(await RecordingService.getThumbnailUrls(USER, `recording-${TIMESTAMP}`)).toEqual([
            `signed:${earlier}`,
            `signed:${later}`,
        ]);
    });

    it("puts a single poster in the recordings list, whatever the recording length", async () => {
        givenRecording(360);

        const recordings = await RecordingService.getRecords(USER);

        expect(recordings).toHaveLength(1);
        // The first thumbnail is captured before anything is rendered, so the poster is the second one.
        expect(recordings[0].posterUrl).toBe(`signed:${thumbnailKey(2)}`);
        expect(JSON.stringify(recordings[0])).not.toContain(thumbnailKey(3));
    });

    it("leaves the poster empty when the recording has no thumbnail", async () => {
        listedKeys.length = 0;
        listedKeys.push(`${USER}/recording-${TIMESTAMP}.mp4`);

        const recordings = await RecordingService.getRecords(USER);

        expect(recordings).toHaveLength(1);
        expect(recordings[0].posterUrl).toBe("");
    });

    it("caps the hover thumbnails and spreads them over the whole recording", async () => {
        givenRecording(360);

        const urls = await RecordingService.getThumbnailUrls(USER, `recording-${TIMESTAMP}`);

        expect(urls).toHaveLength(15);
        // Evenly spaced from the second thumbnail (the first is the pre-roll frame) to the last one.
        expect(urls[0]).toBe(`signed:${thumbnailKey(2)}`);
        expect(urls[urls.length - 1]).toBe(`signed:${thumbnailKey(360)}`);
        expect(new Set(urls).size).toBe(urls.length);
    });

    it("returns every thumbnail of a short recording, in capture order", async () => {
        givenRecording(4);

        const urls = await RecordingService.getThumbnailUrls(USER, `recording-${TIMESTAMP}`);

        expect(urls).toEqual([2, 3, 4].map((sequence) => `signed:${thumbnailKey(sequence)}`));
    });

    it("orders thumbnails numerically, not alphabetically", async () => {
        givenRecording(12);

        const urls = await RecordingService.getThumbnailUrls(USER, `recording-${TIMESTAMP}`);

        // Alphabetical order would put _10 right after _1.
        expect(urls).toEqual([2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((s) => `signed:${thumbnailKey(s)}`));
    });

    it("only ever lists the caller's own folder", async () => {
        givenRecording(4);

        await RecordingService.getThumbnailUrls(USER, `recording-${TIMESTAMP}`);

        expect(listPrefixes).toEqual([`${USER}/thumbnail-${TIMESTAMP}_`]);
    });

    it("rejects a recording name that is not one of ours", async () => {
        givenRecording(4);

        await expect(RecordingService.getThumbnailUrls(USER, "../other-user/thumbnail-")).rejects.toThrow(
            "Invalid recording name",
        );
        await expect(RecordingService.getThumbnailUrls(USER, "recording-2026-09-11T10:00:00 extra")).rejects.toThrow(
            "Invalid recording name",
        );
        expect(listPrefixes).toEqual([]);
    });
});
