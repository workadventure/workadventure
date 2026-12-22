import { describe, expect, test } from "vitest";
import { compareSpeaker, type Track } from "../src/compare";

const RATE = 8000;
const SECONDS = 40;

/** Words of random lengths and loudness, the same at every run. */
function voice(): Int16Array {
    let seed = 1;
    const random = () => {
        seed = (seed * 16807) % 2147483647;
        return seed / 2147483647;
    };
    const pcm = new Int16Array(SECONDS * RATE);
    for (let at = 0; at < pcm.length; ) {
        const word = Math.floor((0.1 + random() * 0.5) * RATE);
        const loudness = 3000 + random() * 20000;
        for (let i = 0; i < word && at + i < pcm.length; i++) pcm[at + i] = loudness * Math.sin(i / 3);
        at += word + Math.floor((0.05 + random() * 0.4) * RATE);
    }
    return pcm;
}

const track = (file: string, offsetSeconds: number, durationSeconds: number): Track => ({
    file,
    speaker: "uuid-a",
    offsetSeconds,
    durationSeconds,
    timesFromCapture: true,
});

function compare(browser: Int16Array, browserOffset = 1) {
    const files: Record<string, Int16Array> = { egress: voice(), browser };
    return compareSpeaker(
        [track("egress", 1, SECONDS)],
        [track("browser", browserOffset, browser.length / RATE)],
        (file) => files[file] ?? new Int16Array(),
    );
}

describe("comparison of the egress and browser recordings", () => {
    test("the same voice has no problem", () => {
        const { problems, lagSeconds, lags } = compare(voice());
        expect(problems).toEqual([]);
        expect(lagSeconds).toBe(0);
        expect(lags.length).toBeGreaterThanOrEqual(4);
    });

    test("a file placed too late is seen, with its sign", () => {
        const { problems, lagSeconds } = compare(voice(), 1.8);
        expect(lagSeconds).toBeCloseTo(0.8);
        expect(problems).toEqual(["the files are 0.8 s apart"]);
    });

    test("3 s replaced by silence are a hole, at the right place", () => {
        const { problems, lostByBrowser } = compare(voice().fill(0, 15 * RATE, 18 * RATE));
        expect(lostByBrowser.longestSeconds).toBeGreaterThan(1);
        expect(lostByBrowser.longestAtSeconds).toBeGreaterThanOrEqual(16);
        expect(lostByBrowser.longestAtSeconds).toBeLessThan(19);
        expect(problems.join()).toContain("browser:");
    });

    test("0.5 s cut out of the file moves the lag", () => {
        const pcm = voice();
        const cut = new Int16Array(pcm.length - RATE / 2);
        cut.set(pcm.subarray(0, 20 * RATE));
        cut.set(pcm.subarray(20.5 * RATE), 20 * RATE);
        const { problems, lags } = compare(cut);
        expect(lags[0]?.lagSeconds).toBeCloseTo(0);
        expect(lags.at(-1)?.lagSeconds).toBeCloseTo(-0.5);
        expect(problems.join()).toContain("the lag moves by 0.50 s");
    });

    test("a member without a file is reported", () => {
        const missing: Track = { ...track("", 0, 0), file: null, durationSeconds: null };
        const { problems } = compareSpeaker([track("egress", 1, SECONDS)], [missing], () => voice());
        expect(problems).toContain("browser: no file");
    });
});
