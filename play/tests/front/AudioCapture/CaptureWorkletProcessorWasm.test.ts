import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { WorkletBatch, WorkletMessage } from "../../../src/front/AudioCapture/CaptureWorkletProcessor";

const SAMPLE_RATE = 48000;
const QUANTUM = 128;

/** The AudioWorkletGlobalScope the processor runs in, enough to drive it from a test. */
class FakePort {
    public onmessage: ((event: MessageEvent) => void) | null = null;
    public readonly posted: WorkletMessage[] = [];
    postMessage(message: WorkletMessage): void {
        this.posted.push(message);
    }
}

type Processor = { port: FakePort; process(inputs: Float32Array[][]): boolean };
let Processor: new (options?: AudioWorkletNodeOptions) => Processor;

const opusBytes = readFileSync(createRequire(import.meta.url).resolve("@evan/opus/wasm/opus.wasm"));

function sine(start: number, length: number): Float32Array {
    return Float32Array.from({ length }, (_, i) => 0.5 * Math.sin((2 * Math.PI * 440 * (start + i)) / SAMPLE_RATE));
}

/** A processor in WASM mode, once libopus, handed over through its port, is ready in it. */
async function readyProcessor(): Promise<Processor> {
    const processor = new Processor({ processorOptions: { encoder: "wasm" } });
    // Before the module comes through the port, nothing is counted.
    processor.process([[sine(0, QUANTUM)]]);
    expect(processor.port.posted).toEqual([]);
    processor.port.onmessage?.(new MessageEvent("message", { data: await WebAssembly.compile(opusBytes) }));
    await vi.waitFor(() => expect(Reflect.get(processor, "encode")).toBeDefined());
    return processor;
}

describe("CaptureWorkletProcessor with the libopus WASM fallback", () => {
    beforeAll(async () => {
        vi.stubGlobal(
            "AudioWorkletProcessor",
            class {
                port = new FakePort();
            },
        );
        vi.stubGlobal("currentFrame", 0);
        vi.stubGlobal("registerProcessor", (_name: string, processor: typeof Processor) => {
            Processor = processor;
        });
        await import("../../../src/front/AudioCapture/CaptureWorkletProcessor");
    });

    afterAll(() => {
        vi.unstubAllGlobals();
    });

    it("encodes 50 Opus packets a second, in batches of five on the context's sample counter", async () => {
        const processor = await readyProcessor();
        for (let frame = 0; frame < SAMPLE_RATE; frame += QUANTUM) {
            vi.stubGlobal("currentFrame", 1000 + frame);
            processor.process([[sine(frame, QUANTUM)]]);
        }
        const batches = processor.port.posted as WorkletBatch[];
        expect(batches.map((batch) => batch.firstSampleIndex)).toEqual(
            Array.from({ length: 10 }, (_, i) => 1000 + i * 4800),
        );
        expect(batches.flatMap((batch) => batch.packets ?? [])).toHaveLength(50);
        for (const batch of batches) {
            expect(batch).toMatchObject({ heard: true, samples: 4800 });
            expect(batch.packets?.every((packet) => packet.length > 0)).toBe(true);
        }
    });

    it("encodes only what is heard: silence costs nothing, and a microphone coming mid-batch gets the whole batch", async () => {
        const processor = await readyProcessor();
        let frame = 0;
        const run = (quanta: number, input: () => Float32Array[][]) => {
            for (let i = 0; i < quanta; i++, frame += QUANTUM) {
                vi.stubGlobal("currentFrame", frame);
                processor.process(input());
            }
        };
        // 37.5 quanta make a batch: 75 quanta are two batches with no microphone, then 20 without and 55 with.
        run(75, () => [[]]);
        run(20, () => [[]]);
        run(55, () => [[sine(frame, QUANTUM)]]);

        const batches = processor.port.posted as WorkletBatch[];
        expect(batches.map(({ heard, samples, packets }) => ({ heard, samples, packets: packets?.length }))).toEqual([
            { heard: false, samples: 4800, packets: 0 },
            { heard: false, samples: 4800, packets: 0 },
            { heard: true, samples: 4800, packets: 5 },
            { heard: true, samples: 4800, packets: 5 },
        ]);
        expect(batches[0].encodeMs).toBe(0);
    });

    it("says so when libopus cannot start", async () => {
        const processor = new Processor({ processorOptions: { encoder: "wasm" } });
        processor.port.onmessage?.(new MessageEvent("message", { data: "not a module" }));
        await vi.waitFor(() => expect(processor.port.posted).toEqual([{ error: expect.any(String) }]));
    });
});
