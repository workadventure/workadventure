import crypto from "crypto";
import { afterEach, describe, expect, it, vi } from "vitest";
import authenticator from "../../../src/room-api/authentication/LocalAuthenticator";

// Security repro (local only): a valid API key must not allow rooms outside FRONT_URL,
// unequal-length secrets must not throw RangeError, timingSafeEqual must run, and
// empty/missing/whitespace ROOM_API_SECRET_KEY must fail closed.
vi.mock("../../../src/pusher/enums/EnvironmentVariable", () => ({
    FRONT_URL: "https://play.example.com",
    ROOM_API_SECRET_KEY: "throwaway-room-api-key",
}));

const validKey = "throwaway-room-api-key";

describe("LocalAuthenticator FRONT_URL check (security repro)", () => {
    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("accepts a room that really lives under FRONT_URL (sanity)", async () => {
        await expect(
            authenticator(validKey, "https://play.example.com/_/global/maps.example.com/map.json"),
        ).resolves.toBeUndefined();
    });

    it.each([
        "https://play.example.com.evil.example/x",
        "https://play.example.comevil.example/x",
        "https://play.example.com@evil.example/x",
    ])("rejects %s with a valid key", async (room) => {
        const outcome = await authenticator(validKey, room).then(
            () => "ACCEPTED",
            (e: unknown) => `REJECTED(${(e as { details?: string }).details})`,
        );
        console.log(`[repro:C01-2] room=${room} -> ${outcome}`);
        expect(outcome).toMatch(/^REJECTED/);
    });

    it.each([
        ["shorter", "short"],
        ["longer", "x".repeat(500)],
        ["empty", ""],
    ])("rejects %s API key via fixed-length SHA-256 + timingSafeEqual without RangeError", async (_label, key) => {
        const timingSpy = vi.spyOn(crypto, "timingSafeEqual");
        const outcome = await authenticator(key, "https://play.example.com/_/global/maps.example.com/map.json").then(
            () => "ACCEPTED",
            (e: unknown) => `REJECTED(${(e as { details?: string }).details})`,
        );
        console.log(`[repro:C01-2 key=${_label}] timingSafeEqualCalls=${timingSpy.mock.calls.length} -> ${outcome}`);
        expect(timingSpy).toHaveBeenCalledTimes(1);
        expect(outcome).toBe("REJECTED(Wrong API key)");
    });

    it.each([
        ["undefined", undefined],
        ["empty", ""],
        ["whitespace-only", "   "],
    ])("fails closed when ROOM_API_SECRET_KEY is %s", async (_label, configuredKey) => {
        vi.resetModules();
        vi.doMock("../../../src/pusher/enums/EnvironmentVariable", () => ({
            FRONT_URL: "https://play.example.com",
            ROOM_API_SECRET_KEY: configuredKey,
        }));
        const { default: freshAuth } = await import("../../../src/room-api/authentication/LocalAuthenticator");
        const probeKey = typeof configuredKey === "string" ? configuredKey : "";
        const outcome = await freshAuth(probeKey, "https://play.example.com/_/global/maps.example.com/map.json").then(
            () => "ACCEPTED",
            (e: unknown) => `REJECTED(${(e as { details?: string }).details})`,
        );
        console.log(`[repro:C01-2 configured=${_label}] -> ${outcome}`);
        expect(outcome).toBe("REJECTED(Wrong API key)");
    });
});
