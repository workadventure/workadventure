/**
 * Captures one mono track for the audio gateway. Never stops counting: `currentFrame` is the context's own sample
 * counter, so the timeline stays continuous when the microphone changes or goes away (its input is then empty and the
 * frames are silence). Posts 100 ms at a time (4 800 samples at 48 kHz): five 20 ms Opus packets, ten posts a second,
 * each saying whether a microphone was connected during it (`heard`): a batch nobody spoke in is sent as silence.
 *
 * It posts the PCM, encoded with WebCodecs or libopus once the main thread knows what is speech.
 *
 * Each batch also carries the level of its five frames, from which the main thread tells speech from silence.
 */
const BATCH_SAMPLES = 4800;
const FRAME_SAMPLES = 960;

export type WorkletBatch = {
    firstSampleIndex: number;
    samples: number;
    heard: boolean;
    pcm: Float32Array<ArrayBuffer>;
    /** The level of each 20 ms frame, in dBFS (-Infinity for digital silence), and the time measuring it took. */
    levels: number[];
    levelMs: number;
};

/** The worklet scope has no `performance` (Chromium, at least): `Date.now()` then, 1 ms steps summed over a second. */
const now = (): number => (typeof performance === "undefined" ? Date.now() : performance.now());

class CaptureWorkletProcessor extends AudioWorkletProcessor {
    private buffer = new Float32Array(BATCH_SAMPLES);
    private filled = 0;
    /** Where the next quantum starts, at the least. */
    private nextFrame = 0;
    private heard = false;
    private levels: number[] = [];
    private levelMs = 0;

    process(inputs: Float32Array[][]): boolean {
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
            }
            if (this.filled === BATCH_SAMPLES) {
                const batch: WorkletBatch = {
                    // Counted back from the batch's end: at its start, `currentFrame` may not be right yet.
                    firstSampleIndex: frame + i + 1 - BATCH_SAMPLES,
                    samples: BATCH_SAMPLES,
                    heard: this.heard,
                    pcm: this.buffer,
                    levels: this.levels,
                    levelMs: this.levelMs,
                };
                this.port.postMessage(batch, [this.buffer.buffer]);
                this.buffer = new Float32Array(BATCH_SAMPLES);
                this.levels = [];
                this.levelMs = 0;
                this.filled = 0;
                this.heard = channels.length > 0 && i + 1 < length;
            }
        }
        return true;
    }

    /** The level of the frame starting there. */
    private measureLevel(start: number): void {
        const startedAt = now();
        let energy = 0;
        for (let i = start; i < start + FRAME_SAMPLES; i++) {
            energy += this.buffer[i] * this.buffer[i];
        }
        this.levels.push(10 * Math.log10(energy / FRAME_SAMPLES));
        this.levelMs += now() - startedAt;
    }
}

registerProcessor("audio-capture-worklet-processor", CaptureWorkletProcessor);
