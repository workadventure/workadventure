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
    private firstSampleIndex = -1;
    private heard = false;

    process(inputs: Float32Array[][]): boolean {
        const channels = inputs[0] ?? [];
        const length = channels[0]?.length ?? 128;
        if (this.firstSampleIndex < 0) {
            this.firstSampleIndex = currentFrame;
        }
        this.heard ||= channels.length > 0;
        for (let i = 0; i < length; i++) {
            let sample = 0;
            for (const channel of channels) {
                sample += channel[i] / channels.length;
            }
            this.buffer[this.filled++] = sample;
            if (this.filled === BATCH_SAMPLES) {
                this.port.postMessage(
                    { firstSampleIndex: this.firstSampleIndex, pcm: this.buffer, heard: this.heard },
                    [this.buffer.buffer],
                );
                this.buffer = new Float32Array(BATCH_SAMPLES);
                this.filled = 0;
                this.heard = channels.length > 0 && i + 1 < length;
                this.firstSampleIndex = currentFrame + i + 1;
            }
        }
        return true;
    }
}

registerProcessor("audio-capture-worklet-processor", CaptureWorkletProcessor);
export {};
