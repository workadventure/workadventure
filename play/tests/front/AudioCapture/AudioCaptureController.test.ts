import { beforeEach, describe, expect, it, vi } from "vitest";
import { Subject } from "rxjs";
import { readable } from "svelte/store";
import type { SpaceInterface } from "../../../src/front/Space/SpaceInterface";

vi.mock("../../../src/front/Stores/MediaStore", () => ({ localStreamStoreForPublishing: readable(undefined) }));
vi.mock("../../../src/front/Stores/NoiseSuppressionStore", () => ({
    effectiveNoiseSuppressionProviderStore: readable("none"),
    noiseSuppressionEnabledStore: readable(false),
}));

/** The sessions the controller made, each with whether it runs. */
const { sessions, gate } = vi.hoisted(() => ({
    sessions: [] as { trackId: string; token: string; running: boolean }[],
    gate: { chooseEncoder: Promise.resolve("webcodecs"), start: Promise.resolve() },
}));

vi.mock("../../../src/front/AudioCapture/AudioCaptureSession", () => ({
    AudioCaptureSession: class {
        static chooseEncoder = () => gate.chooseEncoder;
        private readonly state: (typeof sessions)[number];
        constructor(private readonly options: { trackId: string; token: string; onStopped: (reason: string) => void }) {
            this.state = { trackId: options.trackId, token: options.token, running: true };
            sessions.push(this.state);
        }
        start() {
            return gate.start;
        }
        setToken(token: string) {
            this.state.token = token;
        }
        stop() {
            if (this.state.running) {
                this.state.running = false;
                this.options.onStopped("ENDED");
            }
            return Promise.resolve();
        }
    },
}));

import { AudioCaptureController, failureOf } from "../../../src/front/AudioCapture/AudioCaptureController";

const settle = () =>
    new Promise<void>((resolve) => {
        setTimeout(resolve, 0);
    });

function setup() {
    const starts = new Subject<unknown>();
    const stops = new Subject<unknown>();
    const emitBackEvent = vi.fn();
    const controller = new AudioCaptureController({
        isStreamingAudioStore: readable(true),
        observePrivateEvent: (name: string) => (name === "audioCaptureStartMessage" ? starts : stops),
        emitBackEvent,
    } as unknown as SpaceInterface);
    return {
        controller,
        emitBackEvent,
        start: (trackId: string, token = "token") =>
            starts.next({ audioCaptureStartMessage: { gatewayUrl: "wss://gateway/audio", trackId, token } }),
        stop: (trackId: string) => stops.next({ audioCaptureStopMessage: { trackId } }),
    };
}

const running = () => sessions.filter((session) => session.running).map((session) => session.trackId);

it("tells the back that the encoder failed, a libopus worker that cannot start included", () => {
    expect(failureOf("encoder-error")).toBe("no_encoder");
    expect(failureOf("ENDED")).toBe("");
});

describe("AudioCaptureController", () => {
    beforeEach(() => {
        sessions.length = 0;
        gate.chooseEncoder = Promise.resolve("webcodecs");
        gate.start = Promise.resolve();
    });

    it("captures from Start to Stop, and gives a fresh token to the running capture", async () => {
        const { start, stop, emitBackEvent } = setup();
        start("a");
        await settle();
        expect(running()).toEqual(["a"]);
        expect(emitBackEvent).toHaveBeenCalledOnce();

        start("a", "token-2");
        await settle();
        expect(sessions).toEqual([{ trackId: "a", token: "token-2", running: true }]);

        stop("a");
        expect(running()).toEqual([]);
    });

    it("starts nothing when the Stop comes in the same tick as the Start", async () => {
        const { start, stop, emitBackEvent } = setup();
        start("a");
        stop("a");
        await settle();
        expect(sessions).toEqual([]);
        expect(emitBackEvent).not.toHaveBeenCalled();
    });

    it("starts nothing when the space is left in the same tick as the Start", async () => {
        const { controller, start } = setup();
        start("a");
        controller.destroy();
        await settle();
        expect(sessions).toEqual([]);
    });

    it("keeps only the last of two Starts, and a late Stop of the first leaves it alone", async () => {
        const { start, stop } = setup();
        start("a");
        start("b");
        stop("a");
        await settle();
        expect(running()).toEqual(["b"]);

        start("c");
        await settle();
        expect(running()).toEqual(["c"]);
    });

    it("starts nothing when the Stop comes while libopus WASM is loading", async () => {
        const { start, stop, emitBackEvent } = setup();
        let loaded = (_encoder: string) => {};
        gate.chooseEncoder = new Promise<string>((resolve) => {
            loaded = resolve;
        });
        start("a");
        await settle();
        stop("a");
        loaded("wasm");
        await settle();
        expect(sessions).toEqual([]);
        expect(emitBackEvent).not.toHaveBeenCalled();
    });

    it("does not tell the back it started when the Stop came while the capture was starting", async () => {
        const { start, stop, emitBackEvent } = setup();
        let started = () => {};
        gate.start = new Promise<void>((resolve) => {
            started = resolve;
        });
        start("a");
        await settle();
        stop("a");
        started();
        await settle();
        expect(running()).toEqual([]);
        expect(emitBackEvent).not.toHaveBeenCalled();
    });
});
