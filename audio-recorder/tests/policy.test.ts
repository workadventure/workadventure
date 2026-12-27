import { describe, expect, test } from "vitest";
import { excessTracks, fairShare, finalizeCause, nextAction, unflushedSince } from "../src/policy";

const timing = { segmentMs: 60_000, idleMs: 120_000, flushMarginMs: 20_000 };
const started = { startMs: "1000", seen: "1000" };

describe("nextAction", () => {
    test("nothing for a hash without startMs (deleted, or never a real track)", () => {
        expect(nextAction({}, 10_000_000, timing)).toBeNull();
    });

    test("finalize once ended, done, or idle too long", () => {
        expect(nextAction({ ...started, ended: "1" }, 2000, timing)).toBe("finalize");
        expect(nextAction({ ...started, done: "1" }, 2000, timing)).toBe("finalize");
        const flushedRecently = { ...started, cursor: "110000-0" };
        expect(nextAction(flushedRecently, 1000 + 120_000, timing)).toBeNull();
        expect(nextAction(flushedRecently, 1000 + 120_001, timing)).toBe("finalize");
    });

    test("flush when the oldest unwritten audio reaches segment - margin", () => {
        expect(nextAction(started, 1000 + 39_999, timing)).toBeNull();
        expect(nextAction(started, 1000 + 40_000, timing)).toBe("flush");
    });

    test("after a flush, the age counts from the cursor", () => {
        const state = { ...started, seen: "90000", cursor: "50000-3" };
        expect(nextAction(state, 89_999, timing)).toBeNull();
        expect(nextAction(state, 90_000, timing)).toBe("flush");
    });
});

describe("leases", () => {
    test("fair share is an even split plus slack, even with no recorder heartbeat yet", () => {
        expect(fairShare(100, 4)).toBe(30);
        expect(fairShare(0, 3)).toBe(5);
        expect(fairShare(10, 0)).toBe(15);
    });

    test("gives back only idle tracks above the share", () => {
        const owned = ["a", "b", "c", "d"];
        expect(excessTracks(owned, new Set(), 2)).toEqual(["c", "d"]);
        expect(excessTracks(owned, new Set(["a", "c"]), 1)).toEqual(["d"]);
        expect(excessTracks(owned, new Set(), 10)).toEqual([]);
    });
});

describe("metrics inputs", () => {
    test("unflushed audio dates from the cursor, or from the start before the first flush", () => {
        expect(unflushedSince(started)).toBe(1000);
        expect(unflushedSince({ ...started, cursor: "61000-3" })).toBe(61_000);
    });

    test("a resumed track keeps its old cursor: its unflushed audio dates from the new start", () => {
        expect(unflushedSince({ startMs: "900000", cursor: "61000-3" })).toBe(900_000);
    });

    test("a track is finalized because it ended, or because it went idle", () => {
        expect(finalizeCause({ ...started, ended: "1" })).toBe("ended");
        expect(finalizeCause(started)).toBe("idle");
    });
});
