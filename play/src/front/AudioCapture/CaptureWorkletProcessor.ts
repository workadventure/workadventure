import { createOpusEncoder, FRAME_SAMPLES } from "./OpusWasm";

/**
 * Captures one mono track for the audio gateway. Never stops counting: `currentFrame` is the context's own sample
 * counter, so the timeline stays continuous when the microphone changes or goes away (its input is then empty and the
 * frames are silence). Posts 100 ms at a time (4 800 samples at 48 kHz): five 20 ms Opus packets, ten posts a second,
 * each saying whether a microphone was connected during it (`heard`): a batch nobody spoke in is sent as silence.
 *
 * With WebCodecs it posts the PCM, which the main thread encodes. In the WASM fallback (`processorOptions.encoder` is
 * "wasm") it waits for the compiled libopus module on its port (or posts `{ error }`), only then starts counting, and
 * posts the packets: each 20 ms frame of a heard batch is encoded as soon as it is full, and when a microphone comes in
 * the middle of a batch, the frames of the batch before it are encoded first.
 *
 * Each batch also carries the level of its five frames, from which the main thread tells speech from silence.
 */
const BATCH_SAMPLES = 4800;

export type WorkletBatch = {
    firstSampleIndex: number;
    samples: number;
    heard: boolean;
    /** WebCodecs: the batch to encode. */
    pcm?: Float32Array<ArrayBuffer>;
    /** WASM: the batch's packets when heard, and the time they took. */
    packets?: Uint8Array[];
    encodeMs?: number;
    /** The level of each 20 ms frame, in dBFS (-Infinity for digital silence), and the time measuring it took. */
    levels: number[];
    levelMs: number;
};
export type WorkletMessage = WorkletBatch | { error: string };

/** The worklet scope has no `performance` (Chromium, at least): `Date.now()` then, 1 ms steps summed over a second. */
const now = (): number => (typeof performance === "undefined" ? Date.now() : performance.now());

class CaptureWorkletProcessor extends AudioWorkletProcessor {
    private buffer = new Float32Array(BATCH_SAMPLES);
    private filled = 0;
    /** Where the next quantum starts, at the least. */
    private nextFrame = 0;
    private heard = false;
    private readonly wasm: boolean;
    private encode: ((frame: Float32Array) => Uint8Array) | undefined;
    private packets: Uint8Array[] = [];
    private encodeMs = 0;
    private levels: number[] = [];
    private levelMs = 0;

    constructor(options?: AudioWorkletNodeOptions) {
        super();
        this.wasm = (options?.processorOptions as { encoder?: string } | undefined)?.encoder === "wasm";
        this.port.onmessage = (event: MessageEvent<WebAssembly.Module>) => {
            createOpusEncoder(event.data).then(
                (encode) => {
                    this.encode = encode;
                },
                (error: unknown) => this.port.postMessage({ error: String(error) }),
            );
        };
    }

    process(inputs: Float32Array[][]): boolean {
        if (this.wasm && !this.encode) {
            return true; // Not counting yet: the track starts once the encoder is ready.
        }
        const channels = inputs[0] ?? [];
        const length = channels[0]?.length ?? 128;
        // Chromium updates `currentFrame` after each quantum, or not at all when it is busy: it can be late, never
        // early. In the first quantum it is still 0, however long the context ran while this module was loading.
        const frame = Math.max(this.nextFrame, currentFrame);
        this.nextFrame = frame + length;
        this.heard ||= channels.length > 0;
        for (let i = 0; i < length; i++) {
            // The node takes one channel (channelCountMode "explicit"): the browser mixes the microphone down.
            this.buffer[this.filled++] = channels[0]?.[i] ?? 0;
            if (this.filled % FRAME_SAMPLES === 0) {
                this.measureLevel(this.filled - FRAME_SAMPLES);
                if (this.encode && this.heard) {
                    this.encodeUpTo(this.filled / FRAME_SAMPLES);
                }
            }
            if (this.filled === BATCH_SAMPLES) {
                const batch = {
                    // Counted back from the batch's end: at its start, `currentFrame` may not be right yet.
                    firstSampleIndex: frame + i + 1 - BATCH_SAMPLES,
                    samples: BATCH_SAMPLES,
                    heard: this.heard,
                    levels: this.levels,
                    levelMs: this.levelMs,
                };
                this.levels = [];
                this.levelMs = 0;
                if (this.encode) {
                    this.port.postMessage({ ...batch, packets: this.packets, encodeMs: this.encodeMs });
                    this.packets = [];
                    this.encodeMs = 0;
                } else {
                    this.port.postMessage({ ...batch, pcm: this.buffer }, [this.buffer.buffer]);
                    this.buffer = new Float32Array(BATCH_SAMPLES);
                }
                this.filled = 0;
                this.heard = channels.length > 0 && i + 1 < length;
            }
        }
        return true;
    }

    /** The level of the frame starting there. Timed like the encoding: `Date.now()` steps average out over a second. */
    private measureLevel(start: number): void {
        const startedAt = now();
        let energy = 0;
        for (let i = start; i < start + FRAME_SAMPLES; i++) {
            energy += this.buffer[i] * this.buffer[i];
        }
        this.levels.push(10 * Math.log10(energy / FRAME_SAMPLES));
        this.levelMs += now() - startedAt;
    }

    /** Encodes the batch's frames, in order, up to `frames` (the first ones may be done already). */
    private encodeUpTo(frames: number): void {
        for (let frame = this.packets.length; frame < frames && this.encode; frame++) {
            const startedAt = now();
            const start = frame * FRAME_SAMPLES;
            this.packets.push(this.encode(this.buffer.subarray(start, start + FRAME_SAMPLES)));
            this.encodeMs += now() - startedAt;
        }
    }
}

registerProcessor("audio-capture-worklet-processor", CaptureWorkletProcessor);
