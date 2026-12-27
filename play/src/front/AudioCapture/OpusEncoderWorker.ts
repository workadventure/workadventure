import { createOpusEncoder, FRAME_SAMPLES } from "./OpusWasm";

/**
 * libopus in a worker of its own, so that the game's main thread does not pay for it. It gets the compiled module
 * first, then the PCM of one batch at a time, and answers each with its packets. Loaded via `?worker&inline`: browsers
 * refuse a worker from another origin (ASSETS_URL).
 */
export type EncodedBatch = { packets: Uint8Array[]; encodeMs: number };
export type OpusWorkerReply = EncodedBatch | { error: string };

let encoder: ReturnType<typeof createOpusEncoder> | undefined;

async function encodeBatch(pcm: Float32Array): Promise<EncodedBatch> {
    if (!encoder) {
        throw new Error("no libopus module yet");
    }
    const encode = await encoder;
    const startedAt = performance.now();
    const packets: Uint8Array[] = [];
    for (let start = 0; start < pcm.length; start += FRAME_SAMPLES) {
        packets.push(encode(pcm.subarray(start, start + FRAME_SAMPLES)));
    }
    return { packets, encodeMs: performance.now() - startedAt };
}

self.onmessage = (event: MessageEvent<WebAssembly.Module | Float32Array>) => {
    const answer = (reply: OpusWorkerReply) => self.postMessage(reply);
    const failed = (error: unknown) => answer({ error: String(error) });
    if (event.data instanceof Float32Array) {
        encodeBatch(event.data).then(answer, failed);
    } else {
        encoder = createOpusEncoder(event.data);
        encoder.catch(failed);
    }
};
