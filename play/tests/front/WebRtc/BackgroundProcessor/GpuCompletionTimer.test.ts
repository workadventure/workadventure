import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GpuCompletionTimer } from "../../../../src/front/WebRtc/BackgroundProcessor/GpuCompletionTimer";

const ALREADY_SIGNALED = 1;
const TIMEOUT_EXPIRED = 2;
const WAIT_FAILED = 4;

describe("GpuCompletionTimer", () => {
    let status: number;
    let gl: {
        fenceSync: ReturnType<typeof vi.fn>;
        clientWaitSync: ReturnType<typeof vi.fn>;
        deleteSync: ReturnType<typeof vi.fn>;
        flush: ReturnType<typeof vi.fn>;
    };
    let timer: GpuCompletionTimer;
    const onMeasured = vi.fn();

    beforeEach(() => {
        vi.useFakeTimers();
        status = TIMEOUT_EXPIRED;
        onMeasured.mockClear();
        gl = {
            fenceSync: vi.fn(() => ({})),
            clientWaitSync: vi.fn(() => status),
            deleteSync: vi.fn(),
            flush: vi.fn(),
        };
        timer = new GpuCompletionTimer({
            ...gl,
            SYNC_GPU_COMMANDS_COMPLETE: 0x9117,
            ALREADY_SIGNALED,
            TIMEOUT_EXPIRED,
            WAIT_FAILED,
        } as unknown as WebGL2RenderingContext);
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it("measures until the GPU is done, not until the calls return", () => {
        timer.measure(performance.now(), onMeasured);
        vi.advanceTimersByTime(70);
        expect(onMeasured).not.toHaveBeenCalled();

        status = ALREADY_SIGNALED;
        vi.advanceTimersByTime(2);
        expect(onMeasured).toHaveBeenCalledOnce();
        expect(onMeasured.mock.calls[0][0]).toBeGreaterThanOrEqual(70);
        expect(onMeasured.mock.calls[0][0]).toBeLessThan(75);
        expect(gl.deleteSync).toHaveBeenCalledOnce();
    });

    it("runs one measurement at a time", () => {
        timer.measure(performance.now(), onMeasured);
        timer.measure(performance.now(), onMeasured);
        expect(gl.fenceSync).toHaveBeenCalledOnce();

        status = ALREADY_SIGNALED;
        vi.advanceTimersByTime(2);
        timer.measure(performance.now(), onMeasured);
        expect(gl.fenceSync).toHaveBeenCalledTimes(2);
    });

    it("reports a hung GPU as 1 s instead of hiding it", () => {
        timer.measure(performance.now(), onMeasured);
        vi.advanceTimersByTime(5_000);
        expect(onMeasured).toHaveBeenCalledOnce();
        expect(onMeasured).toHaveBeenCalledWith(1_000);
    });

    it("drops the measurement when the context is lost or the timer is cancelled", () => {
        timer.measure(performance.now(), onMeasured);
        status = WAIT_FAILED;
        vi.advanceTimersByTime(2);

        status = TIMEOUT_EXPIRED;
        timer.measure(performance.now(), onMeasured);
        timer.cancel();
        status = ALREADY_SIGNALED;
        vi.advanceTimersByTime(1_000);

        gl.fenceSync.mockReturnValue(null);
        timer.measure(performance.now(), onMeasured);
        vi.advanceTimersByTime(1_000);
        expect(onMeasured).not.toHaveBeenCalled();
    });
});
