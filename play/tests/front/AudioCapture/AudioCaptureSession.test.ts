import { afterEach, describe, expect, it, vi } from "vitest";
import { AudioCaptureSession, EncodeTimes } from "../../../src/front/AudioCapture/AudioCaptureSession";

describe("AudioCaptureSession.chooseEncoder", () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it("takes WebCodecs when it encodes Opus", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockResolvedValue({ supported: true }) });
        expect(await AudioCaptureSession.chooseEncoder()).toBe("webcodecs");
    });

    it("has none when WebCodecs does not encode Opus", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockResolvedValue({ supported: false }) });
        expect(await AudioCaptureSession.chooseEncoder()).toBe("none");
    });

    it("has none when asking throws", async () => {
        vi.stubGlobal("AudioEncoder", { isConfigSupported: vi.fn().mockRejectedValue(new TypeError("opus?")) });
        expect(await AudioCaptureSession.chooseEncoder()).toBe("none");
    });

    it("has none without WebCodecs", async () => {
        vi.stubGlobal("AudioEncoder", undefined);
        expect(await AudioCaptureSession.chooseEncoder()).toBe("none");
    });
});

describe("EncodeTimes", () => {
    it("gives the median and 95th percentile of the encoding time per second of audio", () => {
        const times = new EncodeTimes();
        expect(times.percentiles()).toEqual({ encodeMsPerSecondP50: 0, encodeMsPerSecondP95: 0 });
        // 20 seconds: 10 batches of 100 ms each; second n costs n ms in all.
        for (let second = 1; second <= 20; second++) {
            for (let batch = 0; batch < 10; batch++) {
                times.add(second / 10, 4800);
            }
        }
        const { encodeMsPerSecondP50, encodeMsPerSecondP95 } = times.percentiles();
        expect(encodeMsPerSecondP50).toBeCloseTo(11);
        expect(encodeMsPerSecondP95).toBeCloseTo(20);
    });
});
