import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { NoiseSuppressionTransformer } from "./NoiseSuppressionTransformer";

vi.mock("@workadventure/noise-suppression/deepfilternet", () => ({
    DEEPFILTERNET_SAMPLE_RATE: 48000,
    createDeepFilterNetAudioWorklet: () =>
        Promise.resolve({
            node: { connect: vi.fn(), disconnect: vi.fn(), addEventListener: vi.fn(), removeEventListener: vi.fn() },
            ready: Promise.resolve(),
            dispose: vi.fn(),
        }),
}));
vi.mock("@workadventure/noise-suppression/audio-worklet", () => ({
    createNoiseSuppressionAudioWorklet: vi.fn(),
    observeNoiseSuppressionAudioWorkletMessages: vi.fn(),
}));

class FakeAudioContext extends EventTarget {
    static last: FakeAudioContext;
    state: AudioContextState = "running";
    resume = vi.fn(() => Promise.resolve());
    readonly audioWorklet = {};

    constructor() {
        super();
        FakeAudioContext.last = this;
    }

    setState(state: AudioContextState): void {
        this.state = state;
        this.dispatchEvent(new Event("statechange"));
    }

    close(): Promise<void> {
        this.state = "closed";
        return Promise.resolve();
    }

    createMediaStreamSource() {
        return { connect: vi.fn(), disconnect: vi.fn() };
    }

    createMediaStreamDestination() {
        return { stream: { getAudioTracks: () => [{ stop: vi.fn() }] } };
    }
}

describe("NoiseSuppressionTransformer", () => {
    let statuses: string[];
    let transformer: NoiseSuppressionTransformer;

    beforeEach(async () => {
        vi.useFakeTimers();
        vi.stubGlobal("AudioContext", FakeAudioContext);
        vi.stubGlobal("MediaStream", class {});
        statuses = [];
        transformer = new NoiseSuppressionTransformer({
            engine: "deepfilternet",
            onStatusChange: (message) => statuses.push(message.status),
        });
        await transformer.transform({} as MediaStreamTrack);
    });

    afterEach(async () => {
        await transformer.closeAndDestroy();
        vi.unstubAllGlobals();
        vi.useRealTimers();
    });

    it("falls back when a suspended context never resumes", async () => {
        const context = FakeAudioContext.last;
        context.resume = vi.fn(() => new Promise<void>(() => {})); // e.g. waiting for a user gesture
        context.setState("suspended");

        await vi.advanceTimersByTimeAsync(999);
        expect(statuses).not.toContain("error");
        await vi.advanceTimersByTimeAsync(1);
        expect(statuses).toContain("error");
    });

    it("keeps running through a short suspension, and times a later one from its own start", async () => {
        const context = FakeAudioContext.last;
        context.resume = vi.fn(() => new Promise<void>(() => {}));
        context.setState("suspended");
        await vi.advanceTimersByTimeAsync(500);
        context.setState("running");
        await vi.advanceTimersByTimeAsync(400);
        context.setState("suspended");

        await vi.advanceTimersByTimeAsync(999);
        expect(statuses).not.toContain("error");
        await vi.advanceTimersByTimeAsync(1);
        expect(statuses).toContain("error");
    });
});
