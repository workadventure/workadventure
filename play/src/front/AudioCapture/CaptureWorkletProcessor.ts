/**
 * Captures one mono track for the audio gateway. Never stops counting: `currentFrame` is the context's own sample
 * counter, so the timeline stays continuous when the microphone changes or goes away (its input is then empty and the
 * frames are silence). Posts 100 ms at a time (4 800 samples at 48 kHz): five 20 ms Opus packets, ten posts a second,
 * each saying whether a microphone was connected during it (`heard`): a batch nobody spoke in is sent as silence.
 */
const BATCH_SAMPLES = 4800;

class CaptureWorkletProcessor extends AudioWorkletProcessor {
    private buffer = new Float32Array(BATCH_SAMPLES);
    private filled = 0;
    /** Where the next quantum starts, at the least. */
    private nextFrame = 0;
    private heard = false;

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
            if (this.filled === BATCH_SAMPLES) {
                // Counted back from the batch's end: at its start, `currentFrame` may not be right yet.
                const firstSampleIndex = frame + i + 1 - BATCH_SAMPLES;
                this.port.postMessage({ firstSampleIndex, pcm: this.buffer, heard: this.heard }, [this.buffer.buffer]);
                this.buffer = new Float32Array(BATCH_SAMPLES);
                this.filled = 0;
                this.heard = channels.length > 0 && i + 1 < length;
            }
        }
        return true;
    }
}

registerProcessor("audio-capture-worklet-processor", CaptureWorkletProcessor);
export {};
