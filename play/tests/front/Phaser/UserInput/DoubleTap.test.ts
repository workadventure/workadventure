import { describe, expect, it } from "vitest";
import { DoubleTap } from "../../../../src/front/Phaser/UserInput/DoubleTap";

describe("DoubleTap", () => {
    it("reports a second tap close in time and place as a double tap", () => {
        const taps = new DoubleTap();
        expect(taps.tap({ x: 100, y: 100 }, 1000)).toBe(false);
        expect(taps.tap({ x: 108, y: 95 }, 1200)).toBe(true);
    });

    it("does not count a second tap that comes too late", () => {
        const taps = new DoubleTap();
        taps.tap({ x: 100, y: 100 }, 1000);
        expect(taps.tap({ x: 100, y: 100 }, 1400)).toBe(false);
    });

    it("does not count a second tap somewhere else on the map", () => {
        const taps = new DoubleTap();
        taps.tap({ x: 100, y: 100 }, 1000);
        expect(taps.tap({ x: 200, y: 100 }, 1100)).toBe(false);
    });

    it("starts over after a double tap, so a third quick tap is a single tap again", () => {
        const taps = new DoubleTap();
        taps.tap({ x: 100, y: 100 }, 1000);
        expect(taps.tap({ x: 100, y: 100 }, 1100)).toBe(true);
        expect(taps.tap({ x: 100, y: 100 }, 1200)).toBe(false);
    });

    it("forgets the first tap once reset", () => {
        const taps = new DoubleTap();
        taps.tap({ x: 100, y: 100 }, 1000);
        taps.reset();
        expect(taps.tap({ x: 100, y: 100 }, 1100)).toBe(false);
    });
});
