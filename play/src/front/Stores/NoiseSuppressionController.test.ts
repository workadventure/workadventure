// @vitest-environment jsdom
import { get } from "svelte/store";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { trackAdminEvent, FakeTransformer } = vi.hoisted(() => {
    type StatusMessage = { status: "initializing" | "ready" | "error"; message?: string };
    type Options = {
        engine: string;
        onStatusChange?: (message: StatusMessage) => void;
        onLoadReport?: (report: Record<string, number>) => void;
    };

    class FakeTransformer {
        static instances: FakeTransformer[] = [];
        static supported = true;
        /** What a transform does; by default the model loads and reports ready. */
        static onTransform: (transformer: FakeTransformer) => void = (transformer) => transformer.emit("ready");

        readonly engine: string;
        readonly closeAndDestroy = vi.fn(() => Promise.resolve());
        readonly stop = vi.fn();

        constructor(private readonly options: Options) {
            this.engine = options.engine;
            FakeTransformer.instances.push(this);
        }

        static getSupport() {
            return FakeTransformer.supported ? { supported: true } : { supported: false, message: "no worklet" };
        }

        reportLoad(report: Record<string, number>): void {
            this.options.onLoadReport?.(report);
        }

        emit(status: StatusMessage["status"], message?: string): void {
            this.options.onStatusChange?.({ status, message });
        }

        transform(track: MediaStreamTrack): Promise<MediaStreamTrack> {
            FakeTransformer.onTransform(this);
            return Promise.resolve({ id: `processed-${track.id}` } as MediaStreamTrack);
        }
    }

    return {
        trackAdminEvent: vi.fn(),
        FakeTransformer,
    };
});

vi.mock("../Administration/AnalyticsClient", () => ({ analyticsClient: { trackAdminEvent } }));
// The real module reaches the environment variables through the PWA helpers
vi.mock("../Utils/AppClient", () => ({ appClient: () => "desktop" }));
// The real store module reads localStorage when it loads
vi.mock("./NoiseSuppressionStore", async () => {
    const { writable } = await import("svelte/store");
    return { noiseSuppressionStateStore: writable({ status: "disabled" }) };
});
vi.mock("../WebRtc/NoiseSuppression/NoiseSuppressionTransformer", () => ({
    NoiseSuppressionTransformer: FakeTransformer,
}));

const { NoiseSuppressionController } = await import("./NoiseSuppressionController");
const { noiseSuppressionStateStore } = await import("./NoiseSuppressionStore");

const microphone = { id: "mic" } as MediaStreamTrack;

const WINDOWS_EDGE =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36 Edg/141.0.0.0";
const platform = { browser: "edge", os: "windows", client: "desktop" };
const inForeground = { hidden: false, focused: true };

function eventsNamed(name: string): unknown[] {
    return trackAdminEvent.mock.calls.filter(([eventName]) => eventName === name).map(([, properties]) => properties);
}

describe("NoiseSuppressionController", () => {
    beforeEach(() => {
        trackAdminEvent.mockClear();
        FakeTransformer.instances = [];
        FakeTransformer.supported = true;
        FakeTransformer.onTransform = (transformer) => transformer.emit("ready");
        noiseSuppressionStateStore.set({ status: "pendingInitialization" });
        vi.restoreAllMocks();
        vi.spyOn(navigator, "userAgent", "get").mockReturnValue(WINDOWS_EDGE);
        vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
        vi.spyOn(document, "hasFocus").mockReturnValue(true);
    });

    it("returns the processed track and counts one start per initialization", async () => {
        const controller = new NoiseSuppressionController();

        const track = await controller.transform(microphone, true, "deepfilternet");
        await controller.transform({ id: "other-mic" } as MediaStreamTrack, true, "deepfilternet");

        expect(track?.id).toBe("processed-mic");
        expect(get(noiseSuppressionStateStore).status).toBe("ready");
        expect(FakeTransformer.instances).toHaveLength(1);
        expect(eventsNamed("media.noise_suppression.started")).toEqual([
            {
                engine: "deepfilternet",
                initMs: expect.any(Number),
                hardwareConcurrency: expect.any(Number),
                ...platform,
            },
        ]);
    });

    it("rebuilds the pipeline when the engine changes", async () => {
        const controller = new NoiseSuppressionController();
        await controller.transform(microphone, true, "deepfilternet");

        await controller.transform(microphone, true, "dtln");

        expect(FakeTransformer.instances.map((transformer) => transformer.engine)).toEqual(["deepfilternet", "dtln"]);
        expect(FakeTransformer.instances[0].closeAndDestroy).toHaveBeenCalledOnce();
    });

    it("counts a failure reported twice (processorerror, then the rejected ready) once", async () => {
        FakeTransformer.onTransform = (transformer) => {
            transformer.emit("error", "The noise suppression AudioWorklet processor failed.");
            transformer.emit("error", "The DeepFilterNet3 AudioWorklet processor failed.");
        };
        const controller = new NoiseSuppressionController();

        await controller.transform(microphone, true, "deepfilternet");

        // The latest message is shown; only the transition to error is an analytics event
        expect(get(noiseSuppressionStateStore)).toEqual({
            status: "error",
            message: "The DeepFilterNet3 AudioWorklet processor failed.",
        });
        expect(eventsNamed("media.noise_suppression.failed")).toEqual([
            {
                engine: "deepfilternet",
                status: "error",
                reason: "The noise suppression AudioWorklet processor failed.",
                ...platform,
                ...inForeground,
            },
        ]);
        expect(eventsNamed("media.noise_suppression.started")).toEqual([]);
    });

    it("falls back to the raw microphone when the pipeline throws", async () => {
        FakeTransformer.onTransform = () => {
            throw new Error("wasm compile failed");
        };
        const controller = new NoiseSuppressionController();

        const track = await controller.transform(microphone, true, "deepfilternet");

        expect(track).toBe(microphone);
        expect(get(noiseSuppressionStateStore).status).toBe("error");
        expect(FakeTransformer.instances[0].closeAndDestroy).toHaveBeenCalledOnce();
        expect(eventsNamed("media.noise_suppression.failed")).toHaveLength(1);
    });

    it("reports an unsupported browser once and keeps the raw microphone", async () => {
        FakeTransformer.supported = false;
        const controller = new NoiseSuppressionController();

        const first = await controller.transform(microphone, true, "dtln");
        await controller.transform(microphone, true, "dtln");

        expect(first).toBe(microphone);
        expect(get(noiseSuppressionStateStore)).toEqual({ status: "unsupported", message: "no worklet" });
        expect(eventsNamed("media.noise_suppression.failed")).toEqual([
            { engine: "dtln", status: "unsupported", reason: "no worklet", ...platform, ...inForeground },
        ]);
        expect(FakeTransformer.instances).toHaveLength(0);
    });

    it("turns the worklet's load report into one analytics event", async () => {
        const controller = new NoiseSuppressionController();
        await controller.transform(microphone, true, "deepfilternet");
        const report = { windows: 30, medianLoad: 0.04, p95Load: 0.06, maxLoad: 0.1, slowFrames: 2, frames: 6000 };

        FakeTransformer.instances[0].reportLoad(report);

        expect(eventsNamed("media.noise_suppression.load")).toEqual([
            {
                engine: "deepfilternet",
                ...report,
                hardwareConcurrency: expect.any(Number),
                ...platform,
                ...inForeground,
            },
        ]);
    });

    it("says when an overload hit a window in the background", async () => {
        FakeTransformer.onTransform = (transformer) => {
            transformer.emit("ready");
            transformer.emit("error", "DeepFilterNet3 overloaded (load 0.82)");
        };
        vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
        vi.spyOn(document, "hasFocus").mockReturnValue(false);
        const controller = new NoiseSuppressionController();

        await controller.transform(microphone, true, "deepfilternet");

        expect(eventsNamed("media.noise_suppression.failed")).toEqual([
            expect.objectContaining({ os: "windows", client: "desktop", hidden: true, focused: false }),
        ]);
    });

    it("passes the microphone through untouched when noise suppression is off", async () => {
        const controller = new NoiseSuppressionController();

        expect(await controller.transform(microphone, false, "deepfilternet")).toBe(microphone);
        expect(FakeTransformer.instances).toHaveLength(0);
        expect(trackAdminEvent).not.toHaveBeenCalled();
    });
});
