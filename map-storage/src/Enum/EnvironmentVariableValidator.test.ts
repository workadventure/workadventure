import { describe, expect, it } from "vitest";
import { EnvironmentVariables, ValidatedEnvironmentVariables } from "./EnvironmentVariableValidator";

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

describe("WAM creation settings", () => {
    const base = { API_URL: "http://back.test", PUSHER_URL: "https://play.test", MAP_STORAGE_API_TOKEN: "fixture" };

    it("normalizes each collection and skips empty entries without changing the order", () => {
        const env = ValidatedEnvironmentVariables.parse({
            ...base,
            ENTITY_COLLECTION_URLS: ", https://MAPS.test:443/a.json, ,http://maps.test/b.json,",
        });
        expect(env.ENTITY_COLLECTION_URLS).toEqual(["https://maps.test/a.json", "http://maps.test/b.json"]);
    });

    it("identifies invalid entries without including their values in startup errors", () => {
        const result = ValidatedEnvironmentVariables.safeParse({
            ...base,
            ENTITY_COLLECTION_URLS: "https://maps.test/a.json,invalid,,ftp://maps.test/b.json",
        });
        if (result.success) throw new Error("Invalid collections accepted");
        expect(result.error.format().ENTITY_COLLECTION_URLS?._errors).toEqual([
            "Entry [1]: expected an HTTP or HTTPS URL",
            "Entry [3]: expected an HTTP or HTTPS URL",
        ]);
    });

    it("ignores unused collections when an HTTP template supplies the WAM", () => {
        const config = { ...base, ENTITY_COLLECTION_URLS: "invalid", WAM_TEMPLATE_URL: "https://maps.test/template" };
        expect(ValidatedEnvironmentVariables.parse(config).ENTITY_COLLECTION_URLS).toEqual([]);
        const invalid = ValidatedEnvironmentVariables.safeParse({ ...config, WAM_TEMPLATE_URL: "ftp://maps.test" });
        expect(invalid.success).toBe(false);
    });
});
