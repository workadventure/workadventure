import { describe, expect, it } from "vitest";
import { EnvironmentVariables, ValidatedEnvironmentVariables } from "../src/Enum/EnvironmentVariableValidator";

describe("EnvironmentVariable", () => {
    it("should validate properly URLs", () => {
        let result = EnvironmentVariables.safeParse({
            PLAY_URL: "https://example.com",
        });
        expect(result.success).toBe(true);

        result = EnvironmentVariables.safeParse({
            PLAY_URL: "https://12.12.12.12",
        });
        expect(result.success).toBe(true);

        result = EnvironmentVariables.safeParse({
            PLAY_URL: "https://12.12.12.12",
            ADMIN_API_URL: "",
        });
        expect(result.success).toBe(true);
    });

    it("records with the egress by default, and needs the gateway and its key to record in the browsers", () => {
        const base = { PLAY_URL: "https://example.com" };
        const egress = ValidatedEnvironmentVariables.safeParse(base);
        expect(egress.success && egress.data.AUTO_RECORDING_CAPTURE).toBe("egress");

        const missing = ValidatedEnvironmentVariables.safeParse({ ...base, AUTO_RECORDING_CAPTURE: "both" });
        expect(missing.success).toBe(false);
        expect(missing.error?.issues.map((issue) => issue.path[0]).sort()).toEqual([
            "AUDIO_CAPTURE_GATEWAY_URL",
            "AUDIO_CAPTURE_PRIVATE_KEY",
        ]);

        const browser = ValidatedEnvironmentVariables.safeParse({
            ...base,
            AUTO_RECORDING_CAPTURE: "browser",
            AUDIO_CAPTURE_GATEWAY_URL: "wss://audio.example.com/audio",
            AUDIO_CAPTURE_PRIVATE_KEY: "-----BEGIN PRIVATE KEY-----",
        });
        expect(browser.success).toBe(true);
        expect(ValidatedEnvironmentVariables.safeParse({ ...base, AUTO_RECORDING_CAPTURE: "livekit" }).success).toBe(
            false,
        );
    });
});
