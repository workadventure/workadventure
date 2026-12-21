import { expect, test } from "vitest";
import { parseEnv } from "@workadventure/audio-capture-shared";
import { GatewayEnv } from "../src/env";

test("a bad environment stops the service at boot, listing every bad variable", () => {
    expect(() => parseEnv(GatewayEnv, { MAX_CONNECTIONS: "2k", PORT: "0" })).toThrow(
        /AUDIO_JWT_PUBLIC_KEY_FILE[\s\S]*MAX_CONNECTIONS|MAX_CONNECTIONS[\s\S]*AUDIO_JWT_PUBLIC_KEY_FILE/,
    );
});
