import { afterEach, describe, expect, it, vi } from "vitest";
import { AudioCaptureSession, EncodeTimes } from "../../../src/front/AudioCapture/AudioCaptureSession";
import type { WorkletBatch } from "../../../src/front/AudioCapture/CaptureWorkletProcessor";

describe("AudioCaptureSession.chooseEncoder", () => {
    const wasmLoads = () => Promise.resolve({} as WebAssembly.Module);
    const wasmFails = () => Promise.reject(new Error("404"));

    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it("takes WebCodecs when it encodes Opus, without loading the WASM", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockResolvedValue({ supported: true }) });
        const loadWasm = vi.fn(wasmLoads);
        expect(await AudioCaptureSession.chooseEncoder(loadWasm)).toBe("webcodecs");
        expect(loadWasm).not.toHaveBeenCalled();
    });

    it("falls back to WASM when WebCodecs does not encode Opus", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockResolvedValue({ supported: false }) });
        expect(await AudioCaptureSession.chooseEncoder(wasmLoads)).toBe("wasm");
    });

    it("falls back to WASM when asking WebCodecs throws", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockRejectedValue(new TypeError("opus?")) });
        expect(await AudioCaptureSession.chooseEncoder(wasmLoads)).toBe("wasm");
    });

    it("falls back to WASM without WebCodecs", async () => {
        vi.stubGlobal("AudioEncoder", undefined);
        expect(await AudioCaptureSession.chooseEncoder(wasmLoads)).toBe("wasm");
    });

    it("has none when the WASM does not load either", async () => {
        vi.stubGlobal("AudioEncoder", undefined);
        expect(await AudioCaptureSession.chooseEncoder(wasmFails)).toBe("none");
    });
});

describe("EncodeTimes", () => {
    it("gives the median and 95th percentile of the encoding time per second of audio", () => {
        const times = new EncodeTimes();
        expect(times.percentiles()).toEqual({ encodeMsPerSecondP50: 0, encodeMsPerSecondP95: 0 });
        // 20 seconds: 10 batches of 100 ms each; second n costs n ms in all.
        for (let second = 1; second <= 20; second++) {
            for (let batch = 0; batch < 10; batch++) {
                times.add(second / 10, 4800);
            }
        }
        const { encodeMsPerSecondP50, encodeMsPerSecondP95 } = times.percentiles();
        expect(encodeMsPerSecondP50).toBeCloseTo(11);
        expect(encodeMsPerSecondP95).toBeCloseTo(20);
    });
});

describe("AudioCaptureSession batches", () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    type Output = (chunk: { timestamp: number; byteLength: number; copyTo: () => void }) => void;
    const toUs = (samples: number) => (samples * 1e6) / 48000;

    /**
     * An encoder that outputs a batch's five packets a little later, as WebCodecs does, and drains them on flush.
     * Its timestamps count on from the first input since the last flush, whatever the next inputs say, and its flush
     * pads the lookahead into one more 20 ms packet: Chromium.
     */
    class ChromiumEncoder {
        state = "unconfigured";
        protected next: number | undefined;
        private pending: ReturnType<typeof setTimeout>[] = [];
        private queued = 0;
        constructor(private readonly init: { output: Output }) {}
        configure() {
            this.state = "configured";
        }
        encode(data: { timestamp: number }) {
            this.next ??= Math.round((data.timestamp * 48000) / 1e6);
            this.queued += 5;
            this.pending.push(setTimeout(() => this.drain(), 5));
        }
        flush() {
            this.drain();
            if (this.next !== undefined) {
                this.output();
            }
            this.afterFlush();
            return Promise.resolve();
        }
        close() {
            this.state = "closed";
        }
        protected afterFlush() {
            this.next = undefined;
        }
        protected timestamp(sampleIndex: number) {
            return toUs(sampleIndex);
        }
        private output() {
            const sampleIndex = this.next ?? 0;
            this.next = sampleIndex + 960;
            this.init.output({ timestamp: this.timestamp(sampleIndex), byteLength: 1, copyTo: () => undefined });
        }
        private drain() {
            this.pending.forEach(clearTimeout);
            this.pending = [];
            for (; this.queued > 0; this.queued--) {
                this.output();
            }
        }
    }

    /** Firefox: 312 samples early from the second packet on, and counting on from its last output after a flush. */
    class FirefoxEncoder extends ChromiumEncoder {
        private first = true;
        protected override afterFlush() {}
        protected override timestamp(sampleIndex: number) {
            const early = this.first ? 0 : 312;
            this.first = false;
            return toUs(sampleIndex - early);
        }
    }

    /** What a session sends for these batches, with this browser's encoder or packets encoded in the worklet. */
    async function sentFor(
        encoder: typeof ChromiumEncoder | "wasm",
        batches: [firstSampleIndex: number, heard: boolean][],
    ) {
        vi.stubGlobal("AudioContext", class {});
        vi.stubGlobal("AudioEncoder", encoder === "wasm" ? undefined : encoder);
        vi.stubGlobal(
            "AudioData",
            class {
                timestamp: number;
                constructor(init: { timestamp: number }) {
                    this.timestamp = init.timestamp;
                }
                close() {}
            },
        );
        const session = new AudioCaptureSession({
            gatewayUrl: "wss://gateway/audio",
            trackId: "track-1",
            encoder: encoder === "wasm" ? "wasm" : "webcodecs",
            token: "token-1",
            microphone: { subscribe: () => () => undefined },
            requestToken: () => undefined,
            onUnreachable: () => undefined,
            onStopped: () => undefined,
        });
        const sent: string[] = [];
        const uplink = {
            sendFrames: (first: number, opus: Uint8Array[]) => sent.push(`audio ${first} ×${opus.length}`),
            sendSilence: (first: number, count: number) => sent.push(`silence ${first} ${count}`),
        };
        const internals = session as unknown as {
            uplink: typeof uplink;
            handleBatch(batch: WorkletBatch): Promise<void>;
        };
        internals.uplink = uplink;
        const audio = (heard: boolean) =>
            encoder === "wasm"
                ? { packets: heard ? Array.from({ length: 5 }, () => new Uint8Array(1)) : [], encodeMs: 1 }
                : { pcm: new Float32Array(4800) };
        await batches.reduce(
            (previous, [firstSampleIndex, heard]) =>
                previous.then(() => internals.handleBatch({ firstSampleIndex, samples: 4800, heard, ...audio(heard) })),
            Promise.resolve(),
        );
        return sent;
    }

    it.each([
        ["Chromium", ChromiumEncoder],
        ["Firefox", FirefoxEncoder],
    ])("sends speech, silence, then speech again at the worklet's indexes (%s)", async (_browser, encoder) => {
        expect(
            await sentFor(encoder, [
                [0, true],
                [4800, false],
                [9600, false],
                [14400, true],
                [19200, true],
                [24000, false],
            ]),
        ).toEqual([
            "audio 0 ×5",
            "silence 4800 4800",
            "silence 9600 4800",
            "audio 14400 ×5",
            "audio 19200 ×5",
            "silence 24000 4800",
        ]);
    });

    it("drops the packet Chromium's flush adds, even when the context's counter skipped frames", async () => {
        expect(
            await sentFor(ChromiumEncoder, [
                [0, true],
                [5056, true], // 256 frames skipped.
                [9856, false],
            ]),
        ).toEqual(["audio 0 ×5", "audio 5056 ×5", "silence 9856 4800"]);
    });

    it("sends the worklet's WASM packets at their own indexes, a jump of the counter included", async () => {
        expect(
            await sentFor("wasm", [
                [0, true],
                [484800, true], // The context was suspended for 10 s.
                [489600, false],
            ]),
        ).toEqual(["audio 0 ×5", "audio 484800 ×5", "silence 489600 4800"]);
    });
});

describe("AudioCaptureSession when the browser suspends its context", () => {
    afterEach(() => {
        vi.unstubAllGlobals();
        vi.useRealTimers();
    });

    /** Like a browser's: resume() stays pending until it is allowed, and the state changes with an event. */
    class FakeContext extends EventTarget {
        state = "suspended";
        allowed = false;
        currentTime = 0;
        destination = {};
        audioWorklet = { addModule: () => Promise.resolve() };
        resume = vi.fn(() => {
            if (this.allowed) {
                this.become("running");
                return Promise.resolve();
            }
            return new Promise<void>(() => {});
        });
        close() {
            this.become("closed");
            return Promise.resolve();
        }
        createGain() {
            return { gain: { value: 1 }, connect: () => undefined };
        }
        getOutputTimestamp() {
            return { contextTime: this.currentTime, performanceTime: 0 };
        }
        become(state: string) {
            if (this.state !== state) {
                this.state = state;
                this.dispatchEvent(new Event("statechange"));
            }
        }
    }

    async function startedSession() {
        vi.useFakeTimers();
        const context = new FakeContext();
        const page = new EventTarget();
        const port: { onmessage?: (event: { data: object }) => void } = {};
        vi.stubGlobal("document", page);
        vi.stubGlobal(
            "AudioContext",
            // eslint-disable-next-line prefer-arrow-callback
            vi.fn(function () {
                return context;
            }),
        );
        vi.stubGlobal(
            "AudioWorkletNode",
            class {
                port = port;
                connect(node: object) {
                    return node;
                }
                disconnect() {}
            },
        );
        vi.stubGlobal(
            "AudioEncoder",
            class {
                state = "configured";
                configure() {}
                flush() {
                    return Promise.resolve();
                }
                close() {
                    this.state = "closed";
                }
            },
        );
        const session = new AudioCaptureSession({
            gatewayUrl: "wss://gateway/audio",
            trackId: "track-1",
            encoder: "webcodecs",
            token: "",
            microphone: { subscribe: () => () => undefined },
            requestToken: () => undefined,
            onUnreachable: () => undefined,
            onStopped: () => undefined,
        });
        const start = session.start();
        await vi.advanceTimersByTimeAsync(200);
        await start;
        const indexes: number[] = [];
        const internals = session as unknown as { uplink: object };
        internals.uplink = {
            sendSilence: (first: number) => indexes.push(first),
            end: () => undefined,
            stop: () => undefined,
        };
        /** 100 ms go by, then the worklet posts them. */
        const batch = async (firstSampleIndex: number) => {
            await vi.advanceTimersByTimeAsync(100);
            const data = { firstSampleIndex, samples: 4800, pcm: new Float32Array(4800), heard: false };
            port.onmessage?.({ data });
            await vi.advanceTimersByTimeAsync(0);
        };
        return { session, context, page, batch, indexes };
    }

    it("resumes on the first gesture when the page had none at the start", async () => {
        const { context, page, batch, indexes } = await startedSession();
        expect(context.state).toBe("suspended");
        await vi.advanceTimersByTimeAsync(30_000);

        context.allowed = true;
        page.dispatchEvent(new Event("pointerdown"));
        expect(context.state).toBe("running");
        await batch(0);
        expect(indexes).toEqual([0]); // The track starts here: the wait before it is not a pause.
    });

    it("counts no pause when the first batch comes before the state says running, and the second one late", async () => {
        const { context, batch, indexes } = await startedSession();
        expect(context.state).toBe("suspended");
        await batch(0);
        context.become("running");
        await vi.advanceTimersByTimeAsync(40);
        await batch(4800);
        expect(indexes).toEqual([0, 4800]);
    });

    it("resumes after an interruption, and leaves its length as a gap in the track", async () => {
        const { context, page, batch, indexes } = await startedSession();
        context.allowed = true;
        page.dispatchEvent(new Event("keydown"));
        await batch(0);
        await batch(4800);

        context.allowed = false;
        context.become("interrupted");
        await vi.advanceTimersByTimeAsync(10_000);
        context.allowed = true;
        page.dispatchEvent(new Event("visibilitychange"));
        expect(context.state).toBe("running");
        await batch(9600);
        await batch(14400);
        expect(indexes).toEqual([0, 4800, 9600 + 480_000, 14400 + 480_000]);
    });

    it("gives no clock point until the first batch after a pause, then one that includes it", async () => {
        const { session, context, page, batch } = await startedSession();
        const internals = session as unknown as {
            createUplink(preSkip: number): { options: { clockNow: () => { sampleIndex: number } | undefined } };
        };
        const { clockNow } = internals.createUplink(312).options;
        context.allowed = true;
        page.dispatchEvent(new Event("keydown"));
        await batch(0);
        context.currentTime = 0.1;
        expect(clockNow()?.sampleIndex).toBe(4800);

        context.allowed = false;
        context.become("interrupted");
        expect(clockNow()).toBeUndefined();
        await vi.advanceTimersByTimeAsync(10_000);
        context.allowed = true;
        page.dispatchEvent(new Event("pointerdown"));
        expect(context.state).toBe("running");
        expect(clockNow()).toBeUndefined();

        await batch(4800);
        context.currentTime = 0.2;
        expect(clockNow()?.sampleIndex).toBe(9600 + 480_000);
    });

    it("leaves the context alone once stopped", async () => {
        const { session, context, page } = await startedSession();
        await session.stop();
        const calls = context.resume.mock.calls.length;
        page.dispatchEvent(new Event("pointerdown"));
        context.dispatchEvent(new Event("statechange"));
        expect(context.resume.mock.calls.length).toBe(calls);
    });
});
