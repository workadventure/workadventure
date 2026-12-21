import { describe, expect, test } from "vitest";
import { parseEnv } from "@workadventure/audio-capture-shared";
import { GatewayEnv } from "../src/env";

describe("gateway environment", () => {
    test("defaults everything but the key file", () => {
        expect(parseEnv(GatewayEnv, { AUDIO_JWT_PUBLIC_KEY_FILE: "/k.pem" })).toEqual({
            PORT: 8080,
            METRICS_PORT: 9090,
            REDIS_URL: "redis://localhost:6379",
            AUDIO_JWT_PUBLIC_KEY_FILE: "/k.pem",
            MAX_CONNECTIONS: 2000,
        });
    });

    test("reads numbers from strings", () => {
        const env = parseEnv(GatewayEnv, { AUDIO_JWT_PUBLIC_KEY_FILE: "/k.pem", MAX_CONNECTIONS: "500", PORT: "80" });
        expect(env.MAX_CONNECTIONS).toBe(500);
        expect(env.PORT).toBe(80);
    });

    test("stops at boot on a typo instead of running without a limit, listing every bad variable", () => {
        expect(() => parseEnv(GatewayEnv, { MAX_CONNECTIONS: "2k", PORT: "0" })).toThrow(
            /MAX_CONNECTIONS[\s\S]*PORT|PORT[\s\S]*MAX_CONNECTIONS/,
        );
        expect(() => parseEnv(GatewayEnv, { MAX_CONNECTIONS: "2k" })).toThrow(/AUDIO_JWT_PUBLIC_KEY_FILE/);
    });
});
