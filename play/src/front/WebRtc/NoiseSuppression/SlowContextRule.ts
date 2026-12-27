/** How often to read the clocks. Long enough for `currentTime`, which moves in steps of tens of ms. */
export const SLOW_CONTEXT_WINDOW_MS = 2000;
// Share of the audio a window may lose.
export const MAX_LOST_SHARE = 0.05;
// One stall (a tab switch, a model loading) can straddle two windows, and the fallback lasts: three in a row.
const SLOW_WINDOWS = 3;

/**
 * Detects an AudioContext that renders slower than real time: its output has holes, and nothing else tells. Feed it
 * the wall clock and the context's `currentTime`, read together; the timer that reads them may be late.
 */
export class SlowContextRule {
    private last: { wallMs: number; audioMs: number } | undefined;
    private slowWindows = 0;

    /** Returns the share of the audio lost in this window once several in a row lost too much. */
    public push(wallMs: number, audioMs: number): number | undefined {
        const last = this.last;
        this.last = { wallMs, audioMs };
        if (!last || wallMs <= last.wallMs) {
            return undefined;
        }
        const lostShare = 1 - (audioMs - last.audioMs) / (wallMs - last.wallMs);
        this.slowWindows = lostShare > MAX_LOST_SHARE ? this.slowWindows + 1 : 0;
        return this.slowWindows >= SLOW_WINDOWS ? lostShare : undefined;
    }

    /** The context stopped on purpose (suspended): the time meanwhile is not lost audio. */
    public reset(): void {
        this.last = undefined;
        this.slowWindows = 0;
    }
}
