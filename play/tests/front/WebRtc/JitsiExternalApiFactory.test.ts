// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { jitsiExternalApiFactory } from "../../../src/front/WebRtc/JitsiExternalApiFactory";

describe("Jitsi external API", () => {
    it.each([
        ["meet.example.org", "https://meet.example.org/external_api.js"],
        ["https://meet.example.org:8443/", "https://meet.example.org:8443/external_api.js"],
        ["https://meet.example.org:8443/team", "https://meet.example.org:8443/team/external_api.js"],
        ["http://localhost:8000/meet/", "http://localhost:8000/meet/external_api.js"],
    ])("loads the external API under %s", (domain, expected) => {
        expect(jitsiExternalApiFactory.getJitsiApiUrl(domain)).toBe(expected);
    });

    it("shares concurrent loads and retries after a script error", async () => {
        const load = () => jitsiExternalApiFactory.loadJitsiScript("meet.example.org");
        const first = load();
        expect(load()).toBe(first);
        const script = document.head.querySelector("script")!;
        script.dispatchEvent(new Event("error"));
        await expect(first).rejects.toThrow("Unable to load Jitsi");
        expect(script.isConnected).toBe(false);

        const retry = load();
        const replacement = document.head.querySelector("script")!;
        replacement.dispatchEvent(new Event("load"));
        await retry;
        expect(load()).toBe(retry);
        replacement.remove();
    });
});
