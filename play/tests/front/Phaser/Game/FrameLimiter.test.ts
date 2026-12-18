import { describe, expect, it } from "vitest";
import { FrameLimiter } from "../../../../src/front/Phaser/Game/FrameLimiter";

/**
 * Feeds the limiter one second (or `durationMs`) of requestAnimationFrame ticks at `refreshRate` Hz, optionally with
 * timestamp jitter, the way Phaser's TimeStep calls Game.step.
 */
function run(
    limiter: FrameLimiter,
    refreshRate: number,
    { durationMs = 1000, startTime = 0, jitterMs = 0 } = {},
): { steps: number; steppedTime: number; endTime: number } {
    const frame = 1000 / refreshRate;
    let steps = 0;
    let steppedTime = 0;
    let previous = startTime;
    const frames = Math.round(durationMs / frame);
    for (let i = 1; i <= frames; i++) {
        const jitter = jitterMs === 0 ? 0 : (i % 2 === 0 ? 1 : -1) * jitterMs;
        const time = startTime + i * frame + jitter;
        const delta = limiter.accept(time, time - previous);
        previous = time;
        if (delta !== undefined) {
            steps++;
            steppedTime += delta;
        }
    }
    return { steps, steppedTime, endTime: previous };
}

describe("FrameLimiter", () => {
    it("steps 60 times per second on a 165 Hz screen", () => {
        const { steps } = run(new FrameLimiter(60), 165);
        expect(steps).toBeGreaterThanOrEqual(55);
        expect(steps).toBeLessThanOrEqual(61);
    });

    it("steps 60 times per second on a 120 Hz and a 144 Hz screen", () => {
        // 60, plus the first frame, which always steps.
        expect(run(new FrameLimiter(60), 120).steps).toBeLessThanOrEqual(61);
        expect(run(new FrameLimiter(60), 120).steps).toBeGreaterThanOrEqual(60);
        const { steps } = run(new FrameLimiter(60), 144);
        expect(steps).toBeGreaterThanOrEqual(55);
        expect(steps).toBeLessThanOrEqual(61);
    });

    it("drops no frame on a 60 Hz screen, even with timestamp jitter", () => {
        expect(run(new FrameLimiter(60), 60, { jitterMs: 0.4 }).steps).toBe(60);
    });

    it("hands the skipped time to the next step, so the game moves at the same speed at any cap", () => {
        // Phaser's own `fps.limit` counts its leftover time twice: walking got up to 60 % faster (see #6601).
        for (const refreshRate of [60, 120, 144, 165, 240]) {
            for (const cap of [5, 30, 60]) {
                const { steppedTime, endTime } = run(new FrameLimiter(cap), refreshRate, { durationMs: 5000 });
                const pending = endTime - steppedTime;
                // Whatever was not stepped yet is at most one step interval, waiting for the next step.
                expect(pending).toBeGreaterThanOrEqual(-0.001);
                expect(pending).toBeLessThanOrEqual(1000 / cap + 0.001);
            }
        }
    });

    it("steps 30 times per second at a 30 cap", () => {
        const { steps } = run(new FrameLimiter(30), 165);
        expect(steps).toBeGreaterThanOrEqual(28);
        expect(steps).toBeLessThanOrEqual(31);
    });

    it("steps on the very next frame when the cap goes up", () => {
        const limiter = new FrameLimiter(5);
        expect(limiter.accept(1000, 16)).toBe(16);
        expect(limiter.accept(1016, 16)).toBeUndefined();

        limiter.setMaxStepsPerSecond(60);

        expect(limiter.accept(1032, 16)).toBe(32);
    });

    it("waits for the new interval when the cap goes down", () => {
        const limiter = new FrameLimiter(60);
        const { endTime } = run(limiter, 165);

        limiter.setMaxStepsPerSecond(5);
        const { steps } = run(limiter, 165, { startTime: endTime });

        expect(steps).toBeGreaterThanOrEqual(4);
        expect(steps).toBeLessThanOrEqual(6);
    });

    it("does not catch up in a burst after the page was asleep", () => {
        const limiter = new FrameLimiter(60);
        const { endTime } = run(limiter, 165);

        // The tab was hidden for 10 s: rAF stopped, then resumes with one large delta.
        const resumed = endTime + 10_000;
        expect(limiter.accept(resumed, 10_000)).toBe(10_000);
        const { steps } = run(limiter, 165, { startTime: resumed });

        expect(steps).toBeLessThanOrEqual(61);
    });

    it("rejects a cap that is not a positive number", () => {
        expect(() => new FrameLimiter(0)).toThrow();
        expect(() => new FrameLimiter(Number.NaN)).toThrow();
        expect(() => new FrameLimiter(60).setMaxStepsPerSecond(-1)).toThrow();
    });
});
