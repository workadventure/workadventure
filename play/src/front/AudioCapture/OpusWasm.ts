/**
 * libopus compiled to WASM (the build of @evan/opus: the plain libopus C API, no container, no Emscripten glue), for
 * browsers without a WebCodecs Opus encoder. Runs in the capture AudioWorklet, which has no `fetch`, no `performance`
 * and no `TextDecoder`: the main thread compiles the module and hands it over, and this glue uses none of them.
 */

/** The libopus functions the encoder uses (opus.h), on pointers into the module's memory. */
interface OpusExports {
    memory: WebAssembly.Memory;
    malloc(size: number): number;
    opus_encoder_get_size(channels: number): number;
    opus_encoder_init(state: number, sampleRate: number, channels: number, application: number): number;
    opus_encoder_ctl_set(state: number, request: number, value: number): number;
    opus_encode(state: number, pcm: number, frameSize: number, data: number, maxDataBytes: number): number;
}

const SAMPLE_RATE = 48000;
/** 20 ms, one Opus packet. */
export const FRAME_SAMPLES = 960;
/** As WebCodecs is configured. */
const BITRATE = 32000;
const OPUS_APPLICATION_AUDIO = 2049; // What WebCodecs uses by default.
const OPUS_SET_BITRATE_REQUEST = 4002;
/** opus_encode's advice for one packet. */
const MAX_PACKET_BYTES = 4000;

/** Throws on libopus' negative error codes (no strings: opus_strerror needs a TextDecoder). */
function check(code: number, what: string): number {
    if (code < 0) {
        throw new Error(`libopus ${what} failed with error ${code}`);
    }
    return code;
}

/**
 * A mono 48 kHz Opus encoder, configured like the WebCodecs one: each call encodes one frame of `FRAME_SAMPLES` float
 * samples into one packet. Its lookahead, the Ogg pre-skip, is libopus' fixed 312 samples at 48 kHz.
 */
export async function createOpusEncoder(module: WebAssembly.Module): Promise<(frame: Float32Array) => Uint8Array> {
    const instance = await WebAssembly.instantiate(module, {
        // libopus never does I/O: these only satisfy the WASI libc the build links.
        wasi_snapshot_preview1: { fd_seek: () => 0, fd_write: () => 0, fd_close: () => 0, proc_exit: () => {} },
        // Views are taken on every call, so a grown memory needs no notice.
        env: { emscripten_notify_memory_growth: () => {} },
    });
    const opus = instance.exports as unknown as OpusExports & { _initialize?: () => void };
    opus._initialize?.();
    const state = opus.malloc(opus.opus_encoder_get_size(1));
    check(opus.opus_encoder_init(state, SAMPLE_RATE, 1, OPUS_APPLICATION_AUDIO), "init");
    check(opus.opus_encoder_ctl_set(state, OPUS_SET_BITRATE_REQUEST, BITRATE), "set bitrate");
    const pcmPointer = opus.malloc(FRAME_SAMPLES * 2);
    const packetPointer = opus.malloc(MAX_PACKET_BYTES);
    return (frame) => {
        const pcm = new Int16Array(opus.memory.buffer, pcmPointer, FRAME_SAMPLES);
        for (let i = 0; i < FRAME_SAMPLES; i++) {
            pcm[i] = Math.max(-32768, Math.min(32767, Math.round(frame[i] * 32768)));
        }
        const length = check(
            opus.opus_encode(state, pcmPointer, FRAME_SAMPLES, packetPointer, MAX_PACKET_BYTES),
            "encode",
        );
        return new Uint8Array(opus.memory.buffer, packetPointer, length).slice();
    };
}
