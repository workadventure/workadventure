/** Smooth enough for a 2D map, and no screen refresh rate makes the game run more often. */
export const DEFAULT_STEPS_PER_SECOND = 60;

/**
 * Timestamps of a 60 Hz screen arrive a little before or after 1/60 s: without this tolerance, such a screen would
 * drop every other frame at a 60 cap.
 */
const TOLERANCE_MS = 1;

/**
 * Picks the requestAnimationFrame ticks the game steps on, so the game runs at most `maxStepsPerSecond` times per
 * second whatever the screen refresh rate. Without it Phaser steps (and renders whenever a scene is dirty) at the
 * display rate: 120, 144 or 165 times per second on a high refresh rate screen.
 *
 * Phaser's own `fps.limit` is not used: TimeStep.stepLimitFPS hands its accumulated time to the step and keeps the
 * remainder too, so that time is counted twice and the physics runs up to 60 % too fast (measured in #6601). Here a
 * skipped tick adds its delta up instead, and the next step gets exactly the time that passed since the previous one.
 */
export class FrameLimiter {
    private interval = 0;
    private nextStepTime = 0;
    private skippedDelta = 0;

    constructor(maxStepsPerSecond: number) {
        this.setMaxStepsPerSecond(maxStepsPerSecond);
    }

    public setMaxStepsPerSecond(maxStepsPerSecond: number): void {
        if (!(maxStepsPerSecond > 0)) {
            throw new Error(`maxStepsPerSecond must be a positive number, got ${maxStepsPerSecond}`);
        }
        const interval = 1000 / maxStepsPerSecond;
        if (interval < this.interval) {
            // A higher cap applies at once: leaving a meeting must not keep the game slow for up to 200 ms.
            this.nextStepTime = 0;
        }
        this.interval = interval;
    }

    /**
     * @param time The requestAnimationFrame timestamp.
     * @param delta The time since the previous tick.
     * @returns The delta to step the game with (this tick's and every skipped one's), or undefined to skip this tick.
     */
    public accept(time: number, delta: number): number | undefined {
        if (time < this.nextStepTime - TOLERANCE_MS) {
            this.skippedDelta += delta;
            return undefined;
        }
        // Keep a steady cadence, except after a long pause (hidden tab, slow frame): then restart from now rather than
        // stepping on every tick to catch up.
        this.nextStepTime =
            time - this.nextStepTime > this.interval ? time + this.interval : this.nextStepTime + this.interval;
        const steppedDelta = delta + this.skippedDelta;
        this.skippedDelta = 0;
        return steppedDelta;
    }
}
