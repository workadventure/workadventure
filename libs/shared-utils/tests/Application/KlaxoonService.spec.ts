import { describe, expect, it } from "vitest";
import { getKlaxoonEmbedUrl } from "../../src/Application/KlaxoonService";

describe("getKlaxoonEmbedUrl", () => {
    it("falls back to embedded when klaxoonId is omitted or empty", () => {
        const base = "https://app.klaxoon.com/join/KXEWMSE3NF2M";
        expect(getKlaxoonEmbedUrl(new URL(base))).toBe(`${base}?from=embedded`);
        expect(getKlaxoonEmbedUrl(new URL(base), "")).toBe(`${base}?from=embedded`);
    });

    it("uses a non-empty klaxoonId and preserves an existing from parameter", () => {
        const base = "https://app.klaxoon.com/join/KXEWMSE3NF2M";
        expect(getKlaxoonEmbedUrl(new URL(base), "client-123")).toBe(`${base}?from=client-123`);
        expect(getKlaxoonEmbedUrl(new URL(`${base}?from=custom`), "client-123")).toBe(`${base}?from=custom`);
    });
});
