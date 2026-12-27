import { describe, expect, it } from "vitest";
import {
    EnergyDetector,
    PRE_ROLL_BATCHES,
    TRAILING_BATCHES,
    VoiceGate,
} from "../../../src/front/AudioCapture/VoiceGate";

/** Pushes one batch per letter ("v" voiced, "." not) and writes what goes out: "A" as audio, "s" as silence. */
function gateOutput(pattern: string): string {
    const gate = new VoiceGate<number>();
    const out: { batch: number; speech: boolean }[] = [];
    [...pattern].forEach((letter, index) => out.push(...gate.push(index, letter === "v")));
    out.push(...gate.flush());
    expect(out.map(({ batch }) => batch)).toEqual([...pattern].map((_, index) => index));
    return out.map(({ speech }) => (speech ? "A" : "s")).join("");
}

describe("VoiceGate", () => {
    it("sends every batch once, in order, whatever the voice does", () => {
        let seed = 7;
        const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
        for (let run = 0; run < 200; run++) {
            const pattern = Array.from({ length: 60 }, () => (random() < 0.3 ? "v" : ".")).join("");
            gateOutput(pattern); // Asserts the order and the count.
        }
    });

    it("sends the 500 ms before speech as audio, and the silence before that as silence", () => {
        expect(PRE_ROLL_BATCHES).toBe(5);
        expect(gateOutput("v...........v")).toBe("AAAssssAAAAAA");
    });

    it("sends 200 ms after speech as audio, then holds, and cuts a long pause", () => {
        expect(TRAILING_BATCHES).toBe(2);
        expect(gateOutput("v............")).toBe("AAAssssssssss");
    });

    it("never cuts a pause shorter than the trailing audio and the pre-roll", () => {
        expect(gateOutput("v.......v")).toBe("AAAAAAAAA");
        expect(gateOutput("v........v")).toBe("AAAsAAAAAA");
    });

    it("holds back silence until the end, then sends it as silence: the file keeps its length", () => {
        const gate = new VoiceGate<number>();
        // The first two batches go at once, as after speech.
        expect(gate.push(0, false)).toEqual([{ batch: 0, speech: true }]);
        expect(gate.push(1, false)).toEqual([{ batch: 1, speech: true }]);
        expect(gate.push(2, false)).toEqual([]);
        expect(gate.push(3, false)).toEqual([]);
        expect(gate.flush()).toEqual([
            { batch: 2, speech: false },
            { batch: 3, speech: false },
        ]);
        expect(gate.flush()).toEqual([]);
    });
});

/** Batches of five 20 ms frames, at these levels (dBFS). */
function detect(detector: EnergyDetector, frames: number[]): boolean[] {
    const batches: boolean[] = [];
    for (let i = 0; i < frames.length; i += 5) {
        batches.push(detector.voiced(frames.slice(i, i + 5)));
    }
    return batches;
}
const seconds = (count: number, level: number) => new Array<number>(Math.round(count * 50)).fill(level);

/** 20 ms frame levels of steady noise, which moves by up to 1 dB from frame to frame, with speech on top or not. */
function noisy(count: number, noise: number, speech = (_frame: number) => -Infinity): number[] {
    return Array.from({ length: count * 50 }, (_, frame) => {
        const moving = noise + Math.sin(frame * 2.4) / 2;
        return 10 * Math.log10(10 ** (moving / 10) + 10 ** (speech(frame) / 10));
    });
}
/** Syllables of 160 ms, 80 ms apart. */
const syllables = (level: number) => (frame: number) => (frame % 12 < 8 ? level : -Infinity);

describe("EnergyDetector", () => {
    it("hears speech above the room's noise, and not the noise", () => {
        const detector = new EnergyDetector();
        // It takes 5 seconds to learn the room: until then, its noise counts as speech.
        expect(detect(detector, seconds(6, -50)).slice(-5)).toEqual(new Array(5).fill(false));
        expect(detect(detector, seconds(0.5, -25))).toEqual(new Array(5).fill(true));
    });

    it("starts at 0.5 and stops under 0.35: a level in between keeps the state it finds", () => {
        // Floor -50 dB: 3.5 dB above it is a probability of 0.42.
        const between = -46.5;
        const quiet = new EnergyDetector();
        detect(quiet, seconds(6, -50));
        expect(detect(quiet, seconds(1, between)).some(Boolean)).toBe(false);

        const speaking = new EnergyDetector();
        detect(speaking, seconds(6, -50));
        detect(speaking, seconds(0.2, -25));
        expect(detect(speaking, seconds(1, between)).every(Boolean)).toBe(true);
    });

    /** What is sent of these levels after 6 s of the noise alone: "A" audio, "s" silence. */
    function sentAfterNoise(noise: number, levels: number[]): string {
        const detector = new EnergyDetector();
        detect(detector, noisy(6, noise));
        return gateOutput(
            detect(detector, levels)
                .map((voiced) => (voiced ? "v" : "."))
                .join(""),
        );
    }

    it.each([3, 4, 6])("sends all of quiet speech %i dB above the noise", (snr) => {
        expect(sentAfterNoise(-50, noisy(4, -50, syllables(-50 + snr)))).toBe("A".repeat(40));
    });

    it("sends all the speech of a microphone with little gain", () => {
        expect(sentAfterNoise(-85, noisy(4, -85, syllables(-70)))).toBe("A".repeat(40));
    });

    it.each([-90, -70, -50, -40])("drops steady noise at %i dBFS, once learnt", (noise) => {
        // The gate starts open: its first two batches go as audio.
        expect(sentAfterNoise(noise, noisy(20, noise))).toBe("AA" + "s".repeat(198));
    });

    it("smooths: one loud frame does not start speech", () => {
        const detector = new EnergyDetector();
        detect(detector, seconds(6, -50));
        expect(detector.voiced([-20, -50, -50, -50, -50])).toBe(false);
    });

    it("keeps hearing someone who talks for a long time, with the short pauses of speech", () => {
        const detector = new EnergyDetector();
        detect(detector, seconds(6, -50));
        const talk = Array.from({ length: 20 * 50 }, (_, frame) => (frame % 15 < 12 ? -22 : -40));
        expect(detect(detector, talk).every(Boolean)).toBe(true);
    });

    it("sends everything in a room as loud as speech, rather than cutting someone", () => {
        const detector = new EnergyDetector();
        expect(detect(detector, seconds(10, -30)).every(Boolean)).toBe(true);
    });

    it("never hears a muted microphone", () => {
        const detector = new EnergyDetector();
        expect(detect(detector, seconds(2, -Infinity)).some(Boolean)).toBe(false);
    });

    it("hears speech from the start, before it knows the room", () => {
        expect(new EnergyDetector().voiced([-30, -30, -30, -30, -30])).toBe(true);
    });
});
