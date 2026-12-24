import { readFileSync } from "node:fs";
import { CPU_OVERHEAT_THRESHOLD } from "../Enum/EnvironmentVariable";

const CGROUP_V2_CPU_MAX = "/sys/fs/cgroup/cpu.max";
const CGROUP_V1_QUOTA = "/sys/fs/cgroup/cpu/cpu.cfs_quota_us";
const CGROUP_V1_PERIOD = "/sys/fs/cgroup/cpu/cpu.cfs_period_us";

function readOptionalFile(path: string): string | undefined {
    try {
        return readFileSync(path, "utf8");
    } catch {
        return undefined;
    }
}

function parsePositiveInt(raw: string | undefined): number | undefined {
    if (!raw || !/^\d+$/.test(raw)) {
        return undefined;
    }
    const value = Number(raw);
    return Number.isSafeInteger(value) && value > 0 ? value : undefined;
}

export function parseCgroupCpuCapacity(readFile: (path: string) => string | undefined = readOptionalFile): number {
    const v2Raw = readFile(CGROUP_V2_CPU_MAX);
    if (v2Raw !== undefined) {
        const [quotaStr, periodStr] = v2Raw.trim().split(/\s+/);
        if (quotaStr === "max") {
            return 1;
        }
        const quota = parsePositiveInt(quotaStr);
        const period = parsePositiveInt(periodStr);
        if (quota !== undefined && period !== undefined) {
            return Math.min(1, quota / period);
        }
        return 1;
    }

    const v1QuotaRaw = readFile(CGROUP_V1_QUOTA)?.trim();
    const v1PeriodRaw = readFile(CGROUP_V1_PERIOD)?.trim();
    if (v1QuotaRaw === "-1") {
        return 1;
    }
    const v1Quota = parsePositiveInt(v1QuotaRaw);
    const v1Period = parsePositiveInt(v1PeriodRaw);
    if (v1Quota !== undefined && v1Period !== undefined) {
        return Math.min(1, v1Quota / v1Period);
    }

    return 1;
}

function secNSec2ms(secNSec: Array<number> | number) {
    if (Array.isArray(secNSec)) {
        return secNSec[0] * 1000 + secNSec[1] / 1000000;
    }
    return secNSec / 1000;
}

export class CpuTracker {
    private cpuPercent = 0;
    private overHeating = false;
    private readonly cpuCapacityCores: number;
    private readonly interval: NodeJS.Timeout;

    constructor(cpuCapacityCores: number = parseCgroupCpuCapacity()) {
        this.cpuCapacityCores = cpuCapacityCores > 0 ? Math.min(1, cpuCapacityCores) : 1;
        let time = process.hrtime.bigint();
        let usage = process.cpuUsage();
        this.interval = setInterval(() => {
            const elapTime = process.hrtime.bigint();
            const elapUsage = process.cpuUsage(usage);
            usage = process.cpuUsage();

            const elapTimeMS = elapTime - time;
            const elapUserMS = secNSec2ms(elapUsage.user);
            const elapSystMS = secNSec2ms(elapUsage.system);
            this.cpuPercent = Math.round(
                ((100 * (elapUserMS + elapSystMS)) / (Number(elapTimeMS) * this.cpuCapacityCores)) * 1000000
            );

            time = elapTime;

            if (!this.overHeating && this.cpuPercent > CPU_OVERHEAT_THRESHOLD) {
                this.overHeating = true;
                console.warn('CPU high threshold alert. Going in "overheat" mode');
            } else if (this.overHeating && this.cpuPercent <= CPU_OVERHEAT_THRESHOLD) {
                this.overHeating = false;
                console.info('CPU is back to normal. Canceling "overheat" mode');
            }
        }, 100);
        this.interval.unref?.();
    }

    public stop(): void {
        clearInterval(this.interval);
    }

    public getCpuPercent(): number {
        return this.cpuPercent;
    }

    public isOverHeating(): boolean {
        return this.overHeating;
    }
}

const cpuTracker = new CpuTracker();

export { cpuTracker };
