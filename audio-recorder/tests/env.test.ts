import { describe, expect, test } from "vitest";
import { parseEnv } from "@workadventure/audio-capture-shared";
import { RecorderEnv } from "../src/env";

const s3 = {
    S3_ENDPOINT: "http://rustfs:9000",
    S3_ACCESS_KEY_ID: "id",
    S3_SECRET_ACCESS_KEY: "secret",
    S3_BUCKET: "recordings",
};

describe("recorder environment", () => {
    test("defaults the timings, the region and Redis", () => {
        const env = parseEnv(RecorderEnv, s3);
        expect(env.SEGMENT_SECONDS).toBe(60);
        expect(env.TRACK_IDLE_TIMEOUT_SECONDS).toBe(120);
        expect(env.S3_REGION).toBe("us-east-1");
        expect(env.REDIS_URL).toBe("redis://localhost:6379");
    });

    test("a malformed timing stops the service, instead of a NaN that never flushes", () => {
        expect(() => parseEnv(RecorderEnv, { ...s3, SEGMENT_SECONDS: "1m" })).toThrow(/SEGMENT_SECONDS/);
        expect(() => parseEnv(RecorderEnv, { ...s3, TRACK_IDLE_TIMEOUT_SECONDS: "-5" })).toThrow(
            /TRACK_IDLE_TIMEOUT_SECONDS/,
        );
    });

    test("S3 settings are required", () => {
        expect(() => parseEnv(RecorderEnv, {})).toThrow(/S3_ENDPOINT[\s\S]*S3_BUCKET/);
    });
});
