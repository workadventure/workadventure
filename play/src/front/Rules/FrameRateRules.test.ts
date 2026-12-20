import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Writable } from "svelte/store";

const stores: Record<string, Writable<unknown>> = vi.hoisted(() => ({}));

vi.mock("../Stores/StreamableCollectionStore", async () => {
    const { writable } = await import("svelte/store");
    stores.conversation = writable(false);
    return { isInActiveConversationStore: stores.conversation };
});
vi.mock("../Stores/MyMediaStore", async () => {
    const { writable } = await import("svelte/store");
    stores.externalService = writable(false);
    return { inExternalServiceStore: stores.externalService };
});
vi.mock("../Stores/CoWebsiteStore", async () => {
    const { writable } = await import("svelte/store");
    stores.fullScreenCowebsite = writable(false);
    return { fullScreenCowebsite: stores.fullScreenCowebsite };
});
vi.mock("../Stores/HighlightedEmbedScreenStore", async () => {
    const { writable } = await import("svelte/store");
    stores.highlighted = writable(undefined);
    return { highlightedEmbedScreen: stores.highlighted };
});
vi.mock("../Stores/ActionsCamStore", async () => {
    const { writable } = await import("svelte/store");
    stores.highlightFullScreen = writable(false);
    return { highlightFullScreen: stores.highlightFullScreen };
});

import {
    DEFAULT_STEPS_PER_SECOND,
    HIDDEN_MAP_STEPS_PER_SECOND,
    MEETING_STEPS_PER_SECOND,
    maxStepsPerSecond,
    startFrameRateRules,
} from "./FrameRateRules";

describe("maxStepsPerSecond", () => {
    it("runs the game at 60 steps per second by default, whatever the screen refresh rate", () => {
        expect(DEFAULT_STEPS_PER_SECOND).toBe(60);
        expect(maxStepsPerSecond({ inMeeting: false, mapHidden: false })).toBe(60);
    });

    it("halves it in a meeting: the videos take the attention and part of the screen", () => {
        expect(maxStepsPerSecond({ inMeeting: true, mapHidden: false })).toBe(MEETING_STEPS_PER_SECOND);
        expect(MEETING_STEPS_PER_SECOND).toBeLessThan(DEFAULT_STEPS_PER_SECOND);
    });

    it("barely runs it when nothing of the map is on screen", () => {
        expect(maxStepsPerSecond({ inMeeting: false, mapHidden: true })).toBe(HIDDEN_MAP_STEPS_PER_SECOND);
        expect(maxStepsPerSecond({ inMeeting: true, mapHidden: true })).toBe(HIDDEN_MAP_STEPS_PER_SECOND);
        expect(HIDDEN_MAP_STEPS_PER_SECOND).toBeGreaterThan(0);
    });
});

describe("startFrameRateRules", () => {
    let rates: number[];
    const game = { setMaxStepsPerSecond: (rate: number) => rates.push(rate) };

    beforeEach(() => {
        rates = [];
        stores.conversation.set(false);
        stores.externalService.set(false);
        stores.fullScreenCowebsite.set(false);
        stores.highlighted.set(undefined);
        stores.highlightFullScreen.set(false);
    });

    it("sets the default rate at start", () => {
        const stop = startFrameRateRules(game);
        expect(rates).toEqual([DEFAULT_STEPS_PER_SECOND]);
        stop();
    });

    it("lowers the rate during a conversation and restores it after", () => {
        const stop = startFrameRateRules(game);
        stores.conversation.set(true);
        stores.conversation.set(false);
        expect(rates).toEqual([DEFAULT_STEPS_PER_SECOND, MEETING_STEPS_PER_SECOND, DEFAULT_STEPS_PER_SECOND]);
        stop();
    });

    it("lowers the rate in a Jitsi or LiveKit area", () => {
        const stop = startFrameRateRules(game);
        stores.externalService.set(true);
        expect(rates.at(-1)).toBe(MEETING_STEPS_PER_SECOND);
        stop();
    });

    it("almost stops the game when a co-website or a video is full screen", () => {
        const stop = startFrameRateRules(game);
        stores.fullScreenCowebsite.set(true);
        expect(rates.at(-1)).toBe(HIDDEN_MAP_STEPS_PER_SECOND);
        stores.fullScreenCowebsite.set(false);

        stores.highlightFullScreen.set(true);
        // Full screen without a highlighted video shows nothing full screen.
        expect(rates.at(-1)).toBe(DEFAULT_STEPS_PER_SECOND);
        stores.highlighted.set({ id: "video" });
        expect(rates.at(-1)).toBe(HIDDEN_MAP_STEPS_PER_SECOND);
        stop();
    });

    it("only calls the game when the rate changes", () => {
        const stop = startFrameRateRules(game);
        stores.conversation.set(true);
        stores.externalService.set(true);
        expect(rates).toEqual([DEFAULT_STEPS_PER_SECOND, MEETING_STEPS_PER_SECOND]);
        stop();
    });

    it("stops following the stores once stopped", () => {
        const stop = startFrameRateRules(game);
        stop();
        stores.conversation.set(true);
        expect(rates).toEqual([DEFAULT_STEPS_PER_SECOND]);
    });
});
