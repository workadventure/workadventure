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

describe("BODY_PARSER_JSON_SIZE_LIMIT", () => {
    const limit = EnvironmentVariables.shape.BODY_PARSER_JSON_SIZE_LIMIT;

    it.each([
        [undefined, 100 * 1024 ** 2],
        ["", 100 * 1024 ** 2],
        ["0", 0],
        ["250", 250],
        ["250B", 250],
        [" 1.5 KB ", 1536],
        ["1.1kb", 1126],
        [".5mb", 524288],
        ["+2gb", 2 * 1024 ** 3],
        ["1TB", 1024 ** 4],
        ["1pb", 1024 ** 5],
    ] as const)("parses %s into %d bytes", (input, expected) => {
        expect(limit.parse(input)).toBe(expected);
    });

    it.each([" ", "-1mb", "1mbx", "1.2.3kb", "1e3", "mb", "8pb", "9007199254740992"])(
        "rejects invalid or unsafe size %s",
        (input) => {
            expect(limit.safeParse(input).success).toBe(false);
        },
    );
});
