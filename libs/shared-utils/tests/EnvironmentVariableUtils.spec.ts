import { describe, expect, it } from "vitest";
import { PublicMapStorageUrl, SentryTracesSampleRate } from "../src/EnvironmentVariables/EnvironmentVariableUtils";

describe("Sentry trace sampling", () => {
    it.each([
        [undefined, 0.1],
        ["", 0.1],
        [" 0.25 ", 0.25],
        ["1e-2", 0.01],
        ["0x1", 1],
        ["   ", 0],
        ["invalid", 0],
        ["NaN", 0],
        ["Infinity", 0],
        ["-1", 0],
        ["2", 0],
    ])("uses a bounded rate for %s", (value, rate) => {
        expect(SentryTracesSampleRate.parse(value)).toBe(rate);
    });
});

describe("Public map storage URL", () => {
    it("keeps the public path and port without forwarding a query or fragment", () => {
        expect(PublicMapStorageUrl.parse("https://maps.test:8443/my maps/?v=1#room")).toBe(
            "https://maps.test:8443/my%20maps/",
        );
    });

    it("treats empty and missing values as unset", () => {
        expect(PublicMapStorageUrl.parse("")).toBeUndefined();
        expect(PublicMapStorageUrl.parse(undefined)).toBeUndefined();
    });

    it.each(["/maps", "ftp://maps.test", "https://user@maps.test"])("rejects %s", (value) => {
        expect(PublicMapStorageUrl.safeParse(value).success).toBe(false);
    });
});
