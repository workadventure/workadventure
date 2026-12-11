/**
 * Front-only switches to A/B test rendering optimisations on a live world, e.g. during a load test.
 *
 * - From the URL: `?perf=noBlur,cap60` turns these flags on (and remembers them in this browser), `?perf=` turns them
 *   all off.
 * - From the console, live: `WA_PERF.set("noBlur", true)`, then `await WA_PERF.measure(10)` to compare.
 *
 * Flags:
 * - `noBlur`: removes the `backdrop-filter` blur of the UI drawn over the game. Each blurred element is blurred again
 *   by the GPU whenever the game below it redraws.
 * - `cap60`: caps the game at 60 steps (hence renders) per second on 120/144 Hz screens.
 * - `alwaysRender`: renders every frame, as if the scene were always dirty (the reference to compare against).
 */
const FLAGS = ["noBlur", "cap60", "alwaysRender"] as const;
export type PerfFlag = (typeof FLAGS)[number];

const STORAGE_KEY = "perfFlags";
const NO_BLUR_CLASS = "perf-no-blur";

const enabled = new Set<PerfFlag>();
let renders = 0;

function isPerfFlag(value: string): value is PerfFlag {
    return (FLAGS as readonly string[]).includes(value);
}

export function isPerfFlagOn(flag: PerfFlag): boolean {
    return enabled.has(flag);
}

export function setPerfFlag(flag: PerfFlag, on: boolean): void {
    if (on) {
        enabled.add(flag);
    } else {
        enabled.delete(flag);
    }
    document.documentElement.classList.toggle(NO_BLUR_CLASS, enabled.has("noBlur"));
    try {
        localStorage.setItem(STORAGE_KEY, [...enabled].join(","));
    } catch (e) {
        console.warn("Could not save the perf flags", e);
    }
}

/** Called by the game each time it renders, so that measure() can tell renders from browser frames. */
export function countRender(): void {
    renders++;
}

/** Browser frames and game renders per second over the next `seconds`, with the flags they were measured with. */
async function measure(seconds = 10): Promise<Record<string, unknown>> {
    const gaps: number[] = [];
    const rendersAtStart = renders;
    const start = performance.now();
    let last = start;
    await new Promise<void>((resolve) => {
        const onFrame = (now: number) => {
            gaps.push(now - last);
            last = now;
            if (now - start < seconds * 1000) {
                requestAnimationFrame(onFrame);
            } else {
                resolve();
            }
        };
        requestAnimationFrame(onFrame);
    });
    const elapsed = (last - start) / 1000;
    gaps.sort((a, b) => a - b);
    return {
        flags: [...enabled].join(",") || "none",
        fps: Math.round(gaps.length / elapsed),
        rendersPerSecond: Math.round((renders - rendersAtStart) / elapsed),
        p95FrameMs: Math.round(gaps[Math.floor(gaps.length * 0.95)] ?? 0),
        maxFrameMs: Math.round(gaps[gaps.length - 1] ?? 0),
    };
}

declare global {
    interface Window {
        WA_PERF?: {
            flags: readonly PerfFlag[];
            enabled: () => PerfFlag[];
            set: (flag: PerfFlag, on: boolean) => void;
            measure: (seconds?: number) => Promise<Record<string, unknown>>;
        };
    }
}

function init(): void {
    let saved: string | null = new URLSearchParams(window.location.search).get("perf");
    try {
        saved ??= localStorage.getItem(STORAGE_KEY);
    } catch (e) {
        console.warn("Could not read the perf flags", e);
    }
    const wanted = (saved ?? "").split(",").filter(isPerfFlag);
    for (const flag of FLAGS) {
        setPerfFlag(flag, wanted.includes(flag));
    }
    window.WA_PERF = {
        flags: FLAGS,
        enabled: () => [...enabled],
        set: setPerfFlag,
        measure,
    };
}

init();
