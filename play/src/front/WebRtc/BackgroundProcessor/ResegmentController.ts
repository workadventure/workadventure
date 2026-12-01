const CHECKPOINT_INTERVAL_MS = 15_000;
const SLOW_SEGMENTATION_MS = 30;
// GpuCompletionTimer reads about 4 ms on an idle GPU and includes waits behind other GPU work (about 12 to 25 ms for
// a segmentation on a GTX 1650 Ti), so the threshold is well above the real GPU time.
// ponytail: one machine's calibration; adjust from the meanGpuSegmentationMs telemetry.
const FAST_SEGMENTATION_MS = 20;
// Segmenting every frame doubles the GPU work for a mask one frame fresher, which is not worth it.
const MIN_INTERVAL = 2;
const MAX_INTERVAL = 4;
export const DEFAULT_RESEGMENT_INTERVAL = 2;

type Recommendation = -1 | 0 | 1;

/**
 * Decides how many frames reuse the last segmentation mask before a new one is computed.
 *
 * Every 15 s the mean segmentation time, GPU included, is checked: above 30 ms it recommends segmenting less often,
 * below 20 ms more often, between every 2nd and every 4th frame. The interval only moves when the same
 * recommendation shows up at two consecutive checkpoints, so a single busy period does not flip it back and forth.
 */
export class ResegmentController {
    private interval = DEFAULT_RESEGMENT_INTERVAL;
    private segmentMsSum = 0;
    private sampleCount = 0;
    private previousRecommendation: Recommendation = 0;
    private checkpointAtMs: number;

    constructor(nowMs = performance.now()) {
        this.checkpointAtMs = nowMs + CHECKPOINT_INTERVAL_MS;
    }

    public getInterval(): number {
        return this.interval;
    }

    /**
     * Records one segmentation duration, measured until the GPU is done (the calls return long before).
     * Returns the (possibly updated) interval.
     */
    public tick(segmentMs: number, nowMs = performance.now()): number {
        this.segmentMsSum += segmentMs;
        this.sampleCount++;
        if (nowMs < this.checkpointAtMs) {
            return this.interval;
        }

        const meanMs = this.segmentMsSum / this.sampleCount;
        const recommendation: Recommendation =
            meanMs > SLOW_SEGMENTATION_MS ? 1 : meanMs < FAST_SEGMENTATION_MS ? -1 : 0;
        if (recommendation !== 0 && recommendation === this.previousRecommendation) {
            this.interval = Math.min(MAX_INTERVAL, Math.max(MIN_INTERVAL, this.interval + recommendation));
            this.previousRecommendation = 0;
        } else {
            this.previousRecommendation = recommendation;
        }

        this.segmentMsSum = 0;
        this.sampleCount = 0;
        this.checkpointAtMs = nowMs + CHECKPOINT_INTERVAL_MS;
        return this.interval;
    }
}
