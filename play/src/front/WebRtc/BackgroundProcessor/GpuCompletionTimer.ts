const POLL_INTERVAL_MS = 2;
const MAX_WAIT_MS = 1_000;

/**
 * Measures how long WebGL work takes until the GPU is done with it.
 *
 * WebGL calls return once the commands are queued, so the time they take in JavaScript says nothing about the GPU:
 * with software rendering, a segmentation that returns in 2 ms really takes 70 ms. A fence tells when the GPU got
 * there. Its status only changes between tasks, hence the polling: the resolution is a few milliseconds, always
 * rounded up, and the result includes any wait behind the other GPU work of the page (the game).
 */
export class GpuCompletionTimer {
    private sync: WebGLSync | null = null;
    private timeoutId: ReturnType<typeof setTimeout> | undefined;

    constructor(private readonly gl: WebGL2RenderingContext) {}

    /**
     * Calls back with the time from startedAtMs (performance.now()) to the GPU completing every command queued so
     * far, capped at 1 s. Ignored while another measurement is running, and when the context is lost.
     */
    public measure(startedAtMs: number, onMeasured: (durationMs: number) => void): void {
        if (this.sync) {
            return;
        }
        const gl = this.gl;
        const sync = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0);
        if (!sync) {
            return;
        }
        this.sync = sync;
        gl.flush();

        const poll = () => {
            const status = gl.clientWaitSync(sync, 0, 0);
            const elapsedMs = performance.now() - startedAtMs;
            if (status === gl.TIMEOUT_EXPIRED && elapsedMs < MAX_WAIT_MS) {
                this.timeoutId = setTimeout(poll, POLL_INTERVAL_MS);
                return;
            }
            this.cancel();
            // WAIT_FAILED is a lost context: it says nothing about speed.
            if (status !== gl.WAIT_FAILED) {
                onMeasured(Math.min(elapsedMs, MAX_WAIT_MS));
            }
        };
        this.timeoutId = setTimeout(poll, POLL_INTERVAL_MS);
    }

    /** Drops the running measurement, if any. */
    public cancel(): void {
        clearTimeout(this.timeoutId);
        if (this.sync) {
            this.gl.deleteSync(this.sync);
            this.sync = null;
        }
    }
}
