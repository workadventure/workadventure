import { describe, expect, test } from "vitest";
import { AudioClientMessage } from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import { decodeServer, encodeClient, loadFixture, merge, newHistogram, percentile, record } from "../src/lib";

describe("bench library", () => {
    test("the fixture is 20 ms mono Opus", () => {
        const { preSkip, packets } = loadFixture();
        expect(preSkip).toBeGreaterThan(0);
        expect(packets.length).toBeGreaterThanOrEqual(490);
        expect(packets.length).toBeLessThanOrEqual(510);
        // TOC byte, code 0: one frame per packet.
        for (const p of packets) expect((p[0] ?? 0) & 0x03).toBe(0);
    });

    test("client messages round-trip through the protocol", () => {
        const opus = [new Uint8Array([1, 2, 3])];
        const bytes = encodeClient({
            $case: "frames",
            frames: { seq: 42, firstSampleIndex: 960_000, opus, silence: false, sampleCount: 0 },
        });
        expect(AudioClientMessage.decode(bytes).message).toEqual({
            $case: "frames",
            frames: { seq: 42, firstSampleIndex: 960_000, opus, silence: false, sampleCount: 0 },
        });
        expect(decodeServer(new Uint8Array([0x0a, 0x02, 0x08, 0x2a]))).toEqual({ $case: "ack", ack: { seq: 42 } });
    });

    test("histogram percentiles", () => {
        const h = newHistogram();
        for (let i = 1; i <= 100; i++) record(h, i);
        expect(percentile(h, 0.5)).toBe(50.25);
        expect(merge(newHistogram(), h).total).toBe(100);
    });
});
