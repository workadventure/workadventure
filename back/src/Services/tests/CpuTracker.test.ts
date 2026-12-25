import { afterEach, describe, expect, it, vi } from "vitest";
import { CpuTracker, parseCgroupCpuCapacity } from "../CpuTracker";

function makeReader(files: Record<string, string>): (path: string) => string | undefined {
    return (path: string) => files[path];
}

describe("parseCgroupCpuCapacity", () => {
    it("parses cgroup v2 fractional quota (< 1 core)", () => {
        const capacity = parseCgroupCpuCapacity(
            makeReader({
                "/sys/fs/cgroup/cpu.max": "50000 100000\n",
            }),
        );
        expect(capacity).toBe(0.5);
    });

    it("returns 1 core for cgroup v2 'max'", () => {
        const capacity = parseCgroupCpuCapacity(
            makeReader({
                "/sys/fs/cgroup/cpu.max": "max 100000\n",
            }),
        );
        expect(capacity).toBe(1);
    });

    it("caps cgroup v2 quota > 1 core at 1", () => {
        const capacity = parseCgroupCpuCapacity(
            makeReader({
                "/sys/fs/cgroup/cpu.max": "200000 100000\n",
            }),
        );
        expect(capacity).toBe(1);
    });

    it("parses cgroup v1 fractional quota (< 1 core)", () => {
        const capacity = parseCgroupCpuCapacity(
            makeReader({
                "/sys/fs/cgroup/cpu/cpu.cfs_quota_us": "50000\n",
                "/sys/fs/cgroup/cpu/cpu.cfs_period_us": "100000\n",
            }),
        );
        expect(capacity).toBe(0.5);
    });

    it("returns 1 core for cgroup v1 '-1' (unlimited)", () => {
        const capacity = parseCgroupCpuCapacity(
            makeReader({
                "/sys/fs/cgroup/cpu/cpu.cfs_quota_us": "-1\n",
                "/sys/fs/cgroup/cpu/cpu.cfs_period_us": "100000\n",
            }),
        );
        expect(capacity).toBe(1);
    });

    it("falls back to 1 core on missing or malformed files", () => {
        expect(parseCgroupCpuCapacity(makeReader({}))).toBe(1);
        expect(parseCgroupCpuCapacity(makeReader({ "/sys/fs/cgroup/cpu.max": "invalid" }))).toBe(1);
        expect(parseCgroupCpuCapacity(makeReader({ "/sys/fs/cgroup/cpu.max": "0 100000" }))).toBe(1);
        expect(parseCgroupCpuCapacity(makeReader({ "/sys/fs/cgroup/cpu.max": "50000 0" }))).toBe(1);
        expect(
            parseCgroupCpuCapacity(
                makeReader({
                    "/sys/fs/cgroup/cpu/cpu.cfs_quota_us": "abc",
                    "/sys/fs/cgroup/cpu/cpu.cfs_period_us": "100000",
                }),
            ),
        ).toBe(1);
    });
});

describe("CpuTracker", () => {
    let tracker: CpuTracker | undefined;

    afterEach(() => {
        tracker?.stop();
        tracker = undefined;
        vi.restoreAllMocks();
        vi.useRealTimers();
    });

    it("scales overheat threshold against 0.5 core quota", () => {
        vi.useFakeTimers();

        let nowNs = 0n;
        vi.spyOn(process.hrtime, "bigint").mockImplementation(() => nowNs);
        vi.spyOn(process, "cpuUsage").mockImplementation((prev?: NodeJS.CpuUsage) => {
            if (prev) {
                return { user: 45_000, system: 0 };
            }
            return { user: 0, system: 0 };
        });

        tracker = new CpuTracker(0.5);

        nowNs = 100_000_000n;
        vi.advanceTimersByTime(100);

        expect(tracker.getCpuPercent()).toBe(90);
        expect(tracker.isOverHeating()).toBe(true);
    });

    it("does not overheat for the same CPU usage when capacity is 1.0 core", () => {
        vi.useFakeTimers();

        let nowNs = 0n;
        vi.spyOn(process.hrtime, "bigint").mockImplementation(() => nowNs);
        vi.spyOn(process, "cpuUsage").mockImplementation((prev?: NodeJS.CpuUsage) => {
            if (prev) {
                return { user: 45_000, system: 0 };
            }
            return { user: 0, system: 0 };
        });

        tracker = new CpuTracker(1.0);

        nowNs = 100_000_000n;
        vi.advanceTimersByTime(100);

        expect(tracker.getCpuPercent()).toBe(45);
        expect(tracker.isOverHeating()).toBe(false);
    });
});
