// @vitest-environment jsdom
import { get } from "svelte/store";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@workadventure/messages", () => ({}));

vi.mock("../../../src/front/Stores/MediaStore", async () => {
    const { writable } = await import("svelte/store");
    return {
        inJitsiStore: writable(false),
        requestedCameraState: writable(true),
        requestedMicrophoneState: writable(true),
    };
});

vi.mock("../../../src/front/Stores/CoWebsiteAnalytics", () => ({
    openVisits: {
        open: vi.fn(),
        close: vi.fn(),
    },
}));

vi.mock("../../../src/front/Phaser/Game/GameManager", () => ({
    gameManager: {
        getCurrentGameScene: vi.fn(() => ({
            room: {
                key: "test-room",
            },
        })),
    },
}));

vi.mock("../../../src/front/WebRtc/JitsiMeetingAnalytics", () => ({
    jitsiMeetingEnded: vi.fn(),
}));

import { coWebsites } from "../../../src/front/Stores/CoWebsiteStore";
import { inJitsiStore } from "../../../src/front/Stores/MediaStore";
import { JitsiCoWebsite } from "../../../src/front/WebRtc/CoWebsite/JitsiCoWebsite";
import { SimpleCoWebsite } from "../../../src/front/WebRtc/CoWebsite/SimpleCoWebsite";

describe("coWebsites store Jitsi lifecycle", () => {
    beforeEach(() => {
        coWebsites.removeAll();
        inJitsiStore.set(false);
    });

    it("resets inJitsiStore when a JitsiCoWebsite is removed", () => {
        const jitsiCoWebsite = new JitsiCoWebsite(
            new URL("https://meet.jit.si"),
            50,
            true,
            "test-room",
            "Alice",
            undefined,
            undefined,
            undefined,
            null,
        );

        coWebsites.add(jitsiCoWebsite);
        inJitsiStore.set(true);

        coWebsites.remove(jitsiCoWebsite);

        expect(get(inJitsiStore)).toBe(false);
    });

    it("does not reset inJitsiStore when a non-Jitsi co-website is removed while Jitsi is open", () => {
        const jitsiCoWebsite = new JitsiCoWebsite(
            new URL("https://meet.jit.si"),
            50,
            true,
            "test-room",
            "Alice",
            undefined,
            undefined,
            undefined,
            null,
        );
        const otherCoWebsite = new SimpleCoWebsite(new URL("https://example.com"));

        coWebsites.add(jitsiCoWebsite);
        coWebsites.add(otherCoWebsite);
        inJitsiStore.set(true);

        coWebsites.remove(otherCoWebsite);

        expect(get(inJitsiStore)).toBe(true);
    });

    it("resets inJitsiStore when removeAll removes JitsiCoWebsite", () => {
        const jitsiCoWebsite = new JitsiCoWebsite(
            new URL("https://meet.jit.si"),
            50,
            true,
            "test-room",
            "Alice",
            undefined,
            undefined,
            undefined,
            null,
        );

        coWebsites.add(jitsiCoWebsite);
        inJitsiStore.set(true);

        coWebsites.removeAll();

        expect(get(inJitsiStore)).toBe(false);
    });
});
