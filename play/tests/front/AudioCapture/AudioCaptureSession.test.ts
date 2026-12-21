import { afterEach, describe, expect, it, vi } from "vitest";
import { AudioCaptureSession, EncodeTimes } from "../../../src/front/AudioCapture/AudioCaptureSession";

describe("AudioCaptureSession.chooseEncoder", () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it("takes WebCodecs when it encodes Opus", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockResolvedValue({ supported: true }) });
        expect(await AudioCaptureSession.chooseEncoder()).toBe("webcodecs");
    });

    it("has none when WebCodecs does not encode Opus", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockResolvedValue({ supported: false }) });
        expect(await AudioCaptureSession.chooseEncoder()).toBe("none");
    });

    it("has none when asking throws", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockRejectedValue(new TypeError("opus?")) });
        expect(await AudioCaptureSession.chooseEncoder()).toBe("none");
    });

    it("has none without WebCodecs", async () => {
        vi.stubGlobal("AudioEncoder", undefined);
        expect(await AudioCaptureSession.chooseEncoder()).toBe("none");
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

    /**
     * An encoder that outputs a batch's five packets a little later, as WebCodecs does, and drains them on flush, plus
     * one packet past the last batch: Chromium's flush pads the encoder's lookahead into one more 20 ms packet.
     */
    class LateEncoder {
        state = "unconfigured";
        private pending: ReturnType<typeof setTimeout>[] = [];
        private outputs: (() => void)[] = [];
        constructor(
            private readonly init: {
                output: (chunk: { timestamp: number; byteLength: number; copyTo: () => void }) => void;
            },
        ) {}
        configure() {
            this.state = "configured";
        }
        private end: number | undefined;
        encode(data: { timestamp: number }) {
            this.end = data.timestamp + 100_000;
            const output = () => {
                for (let i = 0; i < 5; i++) {
                    this.init.output({
                        timestamp: data.timestamp + i * 20_000,
                        byteLength: 1,
                        copyTo: () => undefined,
                    });
                }
            };
            this.outputs.push(output);
            this.pending.push(setTimeout(() => this.drain(), 5));
        }
        flush() {
            this.drain();
            if (this.end !== undefined) {
                this.init.output({ timestamp: this.end, byteLength: 1, copyTo: () => undefined });
                this.end = undefined;
            }
            return Promise.resolve();
        }
        close() {
            this.state = "closed";
        }
        private drain() {
            this.pending.forEach(clearTimeout);
            this.pending = [];
            const outputs = this.outputs;
            this.outputs = [];
            outputs.forEach((output) => output());
        }
    }

    it("sends the speech's packets before the silence that follows, and silence without packets", async () => {
        vi.stubGlobal("AudioContext", class {});
        vi.stubGlobal("AudioEncoder", LateEncoder);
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
            handleBatch(batch: { firstSampleIndex: number; pcm: Float32Array; heard: boolean }): Promise<void>;
        };
        internals.uplink = uplink;
        const batch = (firstSampleIndex: number, heard: boolean) => ({
            firstSampleIndex,
            pcm: new Float32Array(4800),
            heard,
        });

        await internals.handleBatch(batch(0, true));
        await internals.handleBatch(batch(4800, false));
        await internals.handleBatch(batch(9600, false));

        expect(sent).toEqual(["audio 0 ×5", "silence 4800 4800", "silence 9600 4800"]);
    });
});
