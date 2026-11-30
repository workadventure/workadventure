/** How long after a tap, in milliseconds, a second tap still makes a double tap (close to Android's 300 ms). */
export const DOUBLE_TAP_MS = 300;

/** How far apart, in game pixels, the two taps of a double tap may land: a finger rarely lands twice on the same pixel. */
export const DOUBLE_TAP_DISTANCE = 40;

interface TapPoint {
    x: number;
    y: number;
}

/**
 * Tells a double tap from two taps. On a touch screen, where there is no Shift key, a double tap is how the user
 * runs to a spot instead of walking there.
 */
export class DoubleTap {
    private last?: { x: number; y: number; time: number };

    /** Records a tap at `time` (milliseconds) and returns true when it completes a double tap. */
    public tap(point: TapPoint, time: number): boolean {
        const last = this.last;
        const isDouble =
            last !== undefined &&
            time - last.time <= DOUBLE_TAP_MS &&
            Math.hypot(point.x - last.x, point.y - last.y) <= DOUBLE_TAP_DISTANCE;
        // A double tap is complete: a third quick tap starts a new one rather than counting again.
        this.last = isDouble ? undefined : { x: point.x, y: point.y, time };
        return isDouble;
    }

    public reset(): void {
        this.last = undefined;
    }
}
