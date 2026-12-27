/* eslint-disable no-await-in-loop -- scenarios are sequences of timed steps */
// Bench for audio-gateway + audio-recorder. See ../CONTRACT.md and README.md.
//   npm run bench -- <scenario> [--tracks N] [--duration S] [--procs P] [--gateways 1|2] [--no-up]
import { execFileSync, fork } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { monitorEventLoopDelay, performance } from "node:perf_hooks";
import { parseArgs } from "node:util";
import { TrackClient, type Action } from "./client";
import { here, loadFixture, merge, newHistogram, percentile, sleep, type Histogram } from "./lib";
import { leftoverSegments, verifyTrack } from "./verify";

const { values: opts, positionals } = parseArgs({
    allowPositionals: true,
    options: {
        tracks: { type: "string" },
        duration: { type: "string" },
        procs: { type: "string", default: "4" },
        gateways: { type: "string", default: "1" },
        verify: { type: "string", default: "20" },
        "no-up": { type: "boolean", default: false },
        // internal, for forked load workers
        worker: { type: "string" },
    },
});

const GATEWAY_URLS = ["ws://localhost:18080/audio", "ws://localhost:18081/audio"];

// ---------- docker ----------

function compose(...args: string[]): string {
    return execFileSync("docker", ["compose", "-f", here("compose.yml"), ...args], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "inherit"],
    });
}

function stackUp(): void {
    if (opts["no-up"]) return;
    console.log("[bench] fresh stack…");
    compose("down", "-v", "--remove-orphans");
    compose("up", "-d", "--build", "--wait");
}

async function waitHealthy(): Promise<void> {
    for (const port of [18090, 18091, 18092, 18093]) {
        for (let i = 0; ; i++) {
            try {
                if ((await fetch(`http://localhost:${port}/healthz`)).ok) break;
            } catch {
                // not up yet
            }
            if (i > 60) throw new Error(`service on metrics port ${port} never became healthy`);
            await sleep(1000);
        }
    }
}

interface ContainerStats {
    Name: string;
    CPUPerc: string;
    MemUsage: string;
}

/** Samples `docker stats` of the services under test until stopped. */
function sampleStats(): () => Promise<Record<string, { cpuAvg: number; cpuMax: number; memMaxMiB: number }>> {
    const samples: Record<string, { cpu: number; mib: number }[]> = {};
    let running = true;
    const loop = (async () => {
        while (running) {
            try {
                const ids = compose("ps", "-q", "gateway", "gateway2", "recorder", "recorder2")
                    .split("\n")
                    .filter(Boolean);
                const out = execFileSync("docker", ["stats", "--no-stream", "--format", "{{json .}}", ...ids], {
                    encoding: "utf8",
                });
                for (const line of out.split("\n").filter(Boolean)) {
                    const s = JSON.parse(line) as ContainerStats;
                    const service = s.Name.replace(/^audio-bench-/, "").replace(/-\d+$/, "");
                    const mem = (s.MemUsage.split("/")[0] ?? "").trim();
                    const mib = parseFloat(mem) * (mem.endsWith("GiB") ? 1024 : mem.endsWith("KiB") ? 1 / 1024 : 1);
                    (samples[service] ??= []).push({ cpu: parseFloat(s.CPUPerc), mib });
                }
            } catch {
                // a container restarting during a crash scenario
            }
            await sleep(2000);
        }
    })();
    return async () => {
        running = false;
        await loop;
        const summary: Record<string, { cpuAvg: number; cpuMax: number; memMaxMiB: number }> = {};
        for (const [service, list] of Object.entries(samples)) {
            const cpu = list.map((x) => x.cpu);
            summary[service] = {
                cpuAvg: +(cpu.reduce((a, b) => a + b, 0) / cpu.length).toFixed(1),
                cpuMax: Math.max(...cpu),
                memMaxMiB: +Math.max(...list.map((x) => x.mib)).toFixed(1),
            };
        }
        return summary;
    };
}

// ---------- tracks ----------

interface MakeClients {
    count: number;
    fld: string;
    urls: string[];
    indexOffset?: number;
    plan?: (n: number) => (seq: number) => Action;
}

function makeClients({ count, fld, urls, indexOffset = 0, plan }: MakeClients) {
    const fixture = loadFixture();
    const histogram = newHistogram();
    const runId = fld.split("/").at(-1) ?? "run";
    const clients: TrackClient[] = [];
    for (let i = 0; i < count; i++) {
        const n = i + indexOffset;
        const own = urls[n % urls.length] ?? "";
        clients.push(
            new TrackClient({
                urls: [own, ...urls.filter((u) => u !== own)],
                sub: `spk${n}`,
                trk: `trk-${runId}-${n}`,
                fld,
                fixture,
                histogram,
                // Both encoders, so the sidecar check covers Hello.encoder end to end.
                encoder: n % 2 === 0 ? "webcodecs" : "wasm",
                firstSampleIndex: 48000 * (7 + (n % 13)),
                plan: plan?.(n),
            }),
        );
    }
    return { clients, histogram };
}

/** Drives every client: one batch per 100 ms each, staggered over 10 slots; a ping every 5 s. */
function drive(clients: TrackClient[], rampMs = 0) {
    clients.forEach((c, i) => setTimeout(() => c.start(), rampMs ? (i * rampMs) / clients.length : 0));
    // Ticks follow the wall clock, not the number of timer callbacks: a late timer catches up, so every
    // client produces 48 000 samples per second like a real AudioWorklet.
    const started = performance.now();
    let tick = 0;
    const timer = setInterval(() => {
        const due = Math.floor((performance.now() - started) / 10);
        for (; tick <= due; tick++) {
            const slot = tick % 10;
            const pingSlot = tick % 500;
            for (let i = slot; i < clients.length; i += 10) {
                const c = clients[i];
                if (!c?.ws) continue;
                c.tick();
                if (i % 500 === pingSlot) c.ping(started + tick * 10);
            }
        }
    }, 10);
    return { stop: () => clearInterval(timer) };
}

async function endAll(clients: TrackClient[]): Promise<number> {
    const reasons = await Promise.all(clients.map((c) => c.end()));
    return reasons.filter((r) => r !== "ENDED").length;
}

interface Summary {
    reconnects: number;
    errors: number;
    sent: number;
    stops: Record<string, number>;
    histogram: Histogram;
    batches: number;
    notEnded: number;
    problems: string[];
}

function summarize(clients: TrackClient[], histogram: Histogram, notEnded: number, problems: string[]): Summary {
    const stats = { reconnects: 0, errors: 0, sent: 0, stops: {} as Record<string, number> };
    for (const c of clients) {
        stats.reconnects += c.stats.reconnects;
        stats.errors += c.stats.errors;
        stats.sent += c.stats.sent;
        for (const [k, v] of Object.entries(c.stats.stops)) stats.stops[k] = (stats.stops[k] ?? 0) + v;
    }
    const batches = clients.reduce((n, c) => n + c.nextSeq - 1, 0);
    return { ...stats, histogram, batches, notEnded, problems };
}

async function verifyAll(clients: TrackClient[], fld: string): Promise<string[]> {
    const problems = (await Promise.all(clients.map((c) => verifyTrack(c)))).flat();
    const leftovers = await leftoverSegments(fld);
    if (leftovers) problems.push(`${leftovers} objects left under ${fld}/.segments/`);
    return problems;
}

// ---------- scenarios ----------

type Scenario = (fld: string) => Promise<{ clients: TrackClient[]; histogram: Histogram; notEnded: number }>;

const scenarios: Record<string, Scenario> = {
    async correctness(fld) {
        // 6 tracks, 75 s (more than SEGMENT_SECONDS): two with mute periods, one with a lost 200 ms, all with SyncPoints.
        const { clients, histogram } = makeClients({
            count: 6,
            fld,
            urls: GATEWAY_URLS,
            plan: (n) => (seq) => {
                if (n % 3 === 1 && seq >= 100 && seq < 160) return "mute";
                if (n === 2 && seq === 300) return "gap";
                return "audio";
            },
        });
        for (const c of clients) c.expectClock = true;
        const d = drive(clients);
        await sleep(75_000);
        d.stop();
        return { clients, histogram, notEnded: await endAll(clients) };
    },

    async reconnect(fld) {
        const { clients, histogram } = makeClients({ count: 6, fld, urls: GATEWAY_URLS });
        const d = drive(clients);
        for (let i = 0; i < 4; i++) {
            await sleep(10_000);
            for (const c of clients) c.cut();
        }
        await sleep(5_000);
        d.stop();
        return { clients, histogram, notEnded: await endAll(clients) };
    },

    async outage(fld) {
        // Cut longer than the idle timeout (shortened, see main): the first file is final before the client is back.
        const { clients, histogram } = makeClients({ count: 6, fld, urls: GATEWAY_URLS });
        const d = drive(clients);
        await sleep(10_000);
        for (const c of clients) {
            c.files = 2;
            c.outage(35_000);
        }
        await sleep(45_000);
        d.stop();
        return { clients, histogram, notEnded: await endAll(clients) };
    },

    async "crash-gateway"(fld) {
        const { clients, histogram } = makeClients({ count: 20, fld, urls: GATEWAY_URLS });
        const d = drive(clients);
        await sleep(15_000);
        compose("kill", "-s", "SIGKILL", "gateway");
        await sleep(15_000);
        compose("start", "gateway");
        await sleep(5_000);
        compose("kill", "-s", "SIGKILL", "gateway2");
        await sleep(10_000);
        compose("start", "gateway2");
        await sleep(5_000);
        d.stop();
        return { clients, histogram, notEnded: await endAll(clients) };
    },

    async "crash-recorder"(fld) {
        const { clients, histogram } = makeClients({ count: 20, fld, urls: GATEWAY_URLS });
        const d = drive(clients);
        await sleep(30_000);
        compose("kill", "-s", "SIGKILL", "recorder");
        await sleep(20_000);
        compose("start", "recorder");
        await sleep(20_000);
        compose("kill", "-s", "SIGKILL", "recorder2");
        await sleep(20_000);
        compose("start", "recorder2");
        d.stop();
        return { clients, histogram, notEnded: await endAll(clients) };
    },
};

// ---------- load (forked workers) ----------

interface WorkerJob {
    count: number;
    offset: number;
    fld: string;
    durationMs: number;
    urls: string[];
    verify: number;
}

type WorkerResult = Summary & { loopLagP99Ms: number };

async function loadWorker(job: WorkerJob): Promise<void> {
    const lag = monitorEventLoopDelay({ resolution: 10 });
    lag.enable();
    const { clients, histogram } = makeClients({
        count: job.count,
        indexOffset: job.offset,
        fld: job.fld,
        urls: job.urls,
    });
    const d = drive(clients, 30_000);
    await sleep(job.durationMs);
    d.stop();
    const notEnded = await endAll(clients);
    const problems = (await Promise.all(clients.slice(0, job.verify).map((c) => verifyTrack(c)))).flat();
    const result: WorkerResult = {
        ...summarize(clients, histogram, notEnded, problems),
        loopLagP99Ms: lag.percentile(99) / 1e6,
    };
    process.send?.(result);
}

async function load(fld: string) {
    const tracks = Number(opts.tracks ?? 1000);
    const procs = Number(opts.procs);
    const durationMs = Number(opts.duration ?? 300) * 1000;
    const urls = GATEWAY_URLS.slice(0, Number(opts.gateways));
    const per = Math.ceil(tracks / procs);
    const results = await Promise.all(
        Array.from({ length: procs }, (_, p) => {
            const job: WorkerJob = {
                count: Math.max(0, Math.min(per, tracks - p * per)),
                offset: p * per,
                fld,
                durationMs,
                urls,
                verify: Math.ceil(Number(opts.verify) / procs),
            };
            const child = fork(here("src/run.ts"), ["load", "--worker", JSON.stringify(job)], {
                execArgv: ["--import", "tsx"],
            });
            return new Promise<WorkerResult>((resolve, reject) => {
                child.on("message", (message) => resolve(message as WorkerResult));
                child.on("exit", (code) => {
                    if (code) reject(new Error(`worker ${p} exited with ${code}`));
                });
            });
        }),
    );
    const histogram = results.reduce((h, r) => merge(h, r.histogram), newHistogram());
    const stops: Record<string, number> = {};
    for (const r of results) for (const [k, v] of Object.entries(r.stops)) stops[k] = (stops[k] ?? 0) + v;
    const sum = (pick: (r: WorkerResult) => number) => results.reduce((n, r) => n + pick(r), 0);
    return {
        summary: {
            histogram,
            stops,
            reconnects: sum((r) => r.reconnects),
            errors: sum((r) => r.errors),
            sent: sum((r) => r.sent),
            batches: sum((r) => r.batches),
            notEnded: sum((r) => r.notEnded),
            problems: results.flatMap((r) => r.problems),
        },
        extra: {
            benchLoopLagP99Ms: Math.max(...results.map((r) => r.loopLagP99Ms)),
            tracks,
            durationS: durationMs / 1000,
        },
    };
}

// ---------- main ----------

async function main(): Promise<void> {
    if (opts.worker) return loadWorker(JSON.parse(opts.worker) as WorkerJob);
    const scenario = positionals[0] ?? "";
    const run = scenarios[scenario];
    if (!run && scenario !== "load") {
        console.error(
            "usage: npm run bench -- <correctness|reconnect|outage|crash-gateway|crash-recorder|load> [options]",
        );
        process.exit(2);
    }
    if (scenario === "outage") process.env.TRACK_IDLE_TIMEOUT_SECONDS ??= "15"; // read by compose.yml
    stackUp();
    await waitHealthy();
    const runId = `${scenario}-${new Date().toISOString().replace(/[:.]/g, "-")}`;
    const fld = `auto-recordings/bench/${runId}`;
    const stopStats = sampleStats();
    const started = Date.now();

    let summary: Summary;
    let extra = {};
    if (run) {
        const { clients, histogram, notEnded } = await run(fld);
        summary = summarize(clients, histogram, notEnded, await verifyAll(clients, fld));
    } else {
        ({ summary, extra } = await load(fld));
    }
    const containers = await stopStats();
    const { histogram, problems, ...rest } = summary;
    const report = {
        scenario,
        runId,
        wallSeconds: Math.round((Date.now() - started) / 1000),
        ...rest,
        ...extra,
        ackLatencyMs: {
            count: histogram.total,
            p50: percentile(histogram, 0.5),
            p95: percentile(histogram, 0.95),
            p99: percentile(histogram, 0.99),
            max: +histogram.max.toFixed(2),
        },
        containers,
        problems,
        passed: problems.length === 0 && summary.notEnded === 0,
    };
    mkdirSync(here("results"), { recursive: true });
    writeFileSync(here(`results/${runId}.json`), JSON.stringify(report, null, 2));
    console.log(JSON.stringify({ ...report, problems: problems.slice(0, 20) }, null, 2));
    process.exit(report.passed ? 0 : 1);
}

main().catch((error: unknown) => {
    console.error(error);
    process.exit(1);
});
