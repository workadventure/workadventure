import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { describe, expect, it } from "vitest";
import { createOpusEncoder, FRAME_SAMPLES } from "../../../src/front/AudioCapture/OpusWasm";

const opusBytes = readFileSync(createRequire(import.meta.url).resolve("@evan/opus/wasm/opus.wasm"));

describe("libopus WASM", () => {
    it("encodes each 20 ms frame into one packet of its own, around 32 kb/s", async () => {
        const encode = await createOpusEncoder(await WebAssembly.compile(opusBytes));
        const packets = Array.from({ length: 50 }, (_unused, frame) =>
            encode(
                Float32Array.from(
                    { length: FRAME_SAMPLES },
                    (_, i) => 0.5 * Math.sin((2 * Math.PI * 440 * (frame * FRAME_SAMPLES + i)) / 48000),
                ),
            ),
        );
        expect(packets.every((packet) => packet.length > 0)).toBe(true);
        const bitrate = packets.reduce((bytes, packet) => bytes + packet.length, 0) * 8;
        expect(bitrate).toBeLessThan(48000);
        // Copies, not views of the module's memory: the next frame must not change them.
        expect(new Set(packets.map((packet) => packet.buffer)).size).toBe(50);
    });
});
