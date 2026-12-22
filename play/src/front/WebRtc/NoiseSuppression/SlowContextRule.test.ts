import { describe, expect, it } from "vitest";
import { SlowContextRule } from "./SlowContextRule";

// Feeds windows of [wall ms, audio ms], and returns the index of the one where the rule fires (or -1).
function firstDetection(rule: SlowContextRule, windows: [wallMs: number, audioMs: number][]): number {
    let wall = 0;
    let audio = 0;
    rule.push(wall, audio);
    return windows.findIndex(([wallMs, audioMs]) => {
        wall += wallMs;
        audio += audioMs;
        return rule.push(wall, audio) !== undefined;
    });
}

function repeat(count: number, wallMs: number, audioMs: number): [number, number][] {
    return Array.from({ length: count }, () => [wallMs, audioMs]);
}

describe("SlowContextRule", () => {
    it("fires on the third window in a row that lost audio, with the share lost", () => {
        expect(firstDetection(new SlowContextRule(), [...repeat(5, 2000, 2000), ...repeat(5, 2000, 1800)])).toBe(7);

        const rule = new SlowContextRule();
        rule.push(0, 0);
        rule.push(2000, 1800);
        rule.push(4000, 3600);
        expect(rule.push(6000, 5400)).toBeCloseTo(0.1);
    });

    it("ignores one stall", () => {
        const stall: [number, number][] = [[2000, 1500]];
        expect(firstDetection(new SlowContextRule(), [...stall, ...repeat(5, 2000, 2000), ...stall])).toBe(-1);
    });

    it("ignores one stall that straddles two windows", () => {
        const windows = [...repeat(2, 2000, 1850), ...repeat(5, 2000, 2000)];
        expect(firstDetection(new SlowContextRule(), windows)).toBe(-1);
    });

    it("ignores a late timer: both clocks moved on", () => {
        expect(firstDetection(new SlowContextRule(), repeat(5, 60_000, 60_000))).toBe(-1);
    });

    it("ignores a currentTime that moves in steps", () => {
        const windows = repeat(20, 2000, 2000).map(([wall], i): [number, number] => [wall, i % 2 ? 2128 : 1872]);
        expect(firstDetection(new SlowContextRule(), windows)).toBe(-1);
    });

    it("does not count the time suspended as lost", () => {
        const rule = new SlowContextRule();
        rule.push(0, 0);
        rule.push(2000, 1500);
        rule.reset();
        expect(rule.push(60_000, 1500)).toBeUndefined();
        expect(rule.push(62_000, 3500)).toBeUndefined();
    });
});
