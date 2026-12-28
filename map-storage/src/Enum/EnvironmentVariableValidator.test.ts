import { describe, expect, it } from "vitest";
import { EnvironmentVariables } from "./EnvironmentVariableValidator";

describe.each([
    ["S3_MAX_PARALLEL_REQUESTS", 50],
    ["S3_UPLOAD_CONCURRENCY_LIMIT", 100],
    ["MAX_SIMULTANEOUS_FS_READS", 100],
] as const)("%s", (key, fallback) => {
    const limit = EnvironmentVariables.shape[key];

    it("uses the default only for missing and empty settings", () => {
        expect(limit.parse(undefined)).toBe(fallback);
        expect(limit.parse("")).toBe(fallback);
        expect(limit.parse("002")).toBe(2);
        expect(limit.parse(String(Number.MAX_SAFE_INTEGER))).toBe(Number.MAX_SAFE_INTEGER);
    });

    it.each(["0", "000", "-1", "1.5", "9007199254740992"])("rejects %s before creating a pool", (value) => {
        expect(limit.safeParse(value).success).toBe(false);
    });
});
