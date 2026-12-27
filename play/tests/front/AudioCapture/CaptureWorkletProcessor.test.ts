import { beforeAll, describe, expect, it, vi } from "vitest";

type Batch = { firstSampleIndex: number; pcm: Float32Array; heard: boolean; levels: number[] };
type Processor = { process(inputs: Float32Array[][]): boolean; port: { postMessage: (batch: Batch) => void } };

/** The worklet's globals: its base class, the registry, and the context's sample counter. */
const scope = { currentFrame: 0, processor: undefined as (new () => Processor) | undefined };

beforeAll(async () => {
    vi.stubGlobal(
        "AudioWorkletProcessor",
        class {
            port = { postMessage: vi.fn() };
        },
    );
    vi.stubGlobal("registerProcessor", (_name: string, ctor: new () => Processor) => {
        scope.processor = ctor;
    });
    Object.defineProperty(globalThis, "currentFrame", { get: () => scope.currentFrame, configurable: true });
    await import("../../../src/front/AudioCapture/CaptureWorkletProcessor");
});

/** Runs render quanta of 128 frames, the context counting on whether a microphone is plugged or not. */
function run(processor: Processor, quanta: number, input: () => Float32Array[][]) {
    for (let i = 0; i < quanta; i++) {
        processor.process(input());
        scope.currentFrame += 128;
    }
}

describe("CaptureWorkletProcessor", () => {
    it("keeps its sample counter continuous when the microphone goes away and comes back", () => {
        if (!scope.processor) throw new Error("not registered");
        const processor = new scope.processor();
        const batches: Batch[] = [];
        processor.port.postMessage = (batch) => batches.push(batch);
        scope.currentFrame = 1000;

        const microphone = () => [[new Float32Array(128).fill(0.5)]];
        const unplugged = () => [[]];
        const otherDevice = () => [[new Float32Array(128).fill(0.75)]];
        run(processor, 50, microphone);
        run(processor, 50, unplugged);
        run(processor, 50, otherDevice);

        expect(batches.length).toBe(4); // 150 × 128 = 19 200 samples, 4 800 per batch.
        expect(batches.map((b) => b.firstSampleIndex)).toEqual([1000, 5800, 10600, 15400]);
        expect(batches.every((b) => b.pcm.length === 4800)).toBe(true);
        expect(batches[0].pcm[0]).toBe(0.5);
        expect(batches[1].pcm[4799]).toBe(0); // Unplugged: silence, counted.
        expect(batches[3].pcm[4799]).toBe(0.75); // Another microphone.
        expect(batches.map((b) => b.heard)).toEqual([true, true, true, true]);
        // The level of each 20 ms frame, for the voice activity detection: 0.5 is -6 dBFS, nothing is -Infinity.
        expect(batches[0].levels).toHaveLength(5);
        expect(batches[0].levels[0]).toBeCloseTo(-6.02);
        expect(batches[2].levels[0]).toBe(-Infinity);
    });

    it("leaves no hole when currentFrame is still 0 in the first quantum, or late in a later one", () => {
        if (!scope.processor) throw new Error("not registered");
        const processor = new scope.processor();
        const batches: Batch[] = [];
        processor.port.postMessage = (batch) => batches.push(batch);
        const microphone = () => [[new Float32Array(128).fill(0.5)]];

        // The context ran for 1 024 samples while the module was loading.
        scope.currentFrame = 0;
        processor.process(microphone());
        scope.currentFrame = 1024 + 128;
        run(processor, 74, microphone);
        scope.currentFrame -= 128; // Not updated after the last quantum.
        processor.process(microphone());
        scope.currentFrame += 256;
        run(processor, 74, microphone);

        expect(batches.map((b) => b.firstSampleIndex)).toEqual([1024, 5824, 10624, 15424]);
    });

    it("says which batches no microphone was connected for, so they go as silence", () => {
        if (!scope.processor) throw new Error("not registered");
        const processor = new scope.processor();
        const batches: Batch[] = [];
        processor.port.postMessage = (batch) => batches.push(batch);
        scope.currentFrame = 0;

        run(processor, 50, () => [[new Float32Array(128).fill(0.5)]]); // 6 400 samples on air.
        run(processor, 100, () => [[]]); // 12 800 off air.
        run(processor, 38, () => [[new Float32Array(128).fill(0.5)]]); // Back on air.

        // [0, 4800) on air; [4800, 9600) partly; [9600, 14400) and [14400, 19200) off; [19200, 24000) partly.
        expect(batches.map((b) => b.heard)).toEqual([true, true, false, false, true]);
    });
});
