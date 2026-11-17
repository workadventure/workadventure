#!/usr/bin/env node
// Bench for the audio-capture candidates. See ../CONTRACT.md and README.md.
//   node run.mjs <scenario> --candidate ts|go [--tracks N] [--duration S] [--procs P] [--gateways 1|2] [--no-up]
import { execFileSync, fork } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { monitorEventLoopDelay } from "node:perf_hooks";
import { parseArgs } from "node:util";
import { TrackClient } from "./client.mjs";
import { loadFixture, merge, newHistogram, percentile } from "./lib.mjs";


const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const { values: opts, positionals } = parseArgs({
    allowPositionals: true,
    options: {
        candidate: { type: "string" },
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

const PORT_PREFIX = { ts: "18", go: "28" }[opts.candidate] ?? "18";
process.env.BENCH_S3_ENDPOINT ??= `http://localhost:${PORT_PREFIX}000`;
const { leftoverSegments, verifyTrack } = await import("./verify.mjs");
const GATEWAY_URLS = [`ws://localhost:${PORT_PREFIX}080/audio`, `ws://localhost:${PORT_PREFIX}081/audio`];

// ---------- docker ----------

function compose(...args) {
    return execFileSync("docker", ["compose", "-f", here("compose.yml"), ...args], {
        env: { ...process.env, CANDIDATE: opts.candidate, PORT_PREFIX },
        encoding: "utf8",
        stdio: ["ignore", "pipe", "inherit"],
    });
}

function stackUp() {
    if (opts["no-up"]) return;
    console.log(`[bench] fresh stack for candidate ${opts.candidate}…`);
    compose("down", "-v", "--remove-orphans");
    compose("up", "-d", "--build", "--wait");
}

async function waitHealthy() {
    for (const port of ["090", "091", "092", "093"].map((p) => PORT_PREFIX + p)) {
        for (let i = 0; ; i++) {
            try {
                if ((await fetch(`http://localhost:${port}/healthz`)).ok) break;
            } catch {}
            if (i > 60) throw new Error(`service on metrics port ${port} never became healthy`);
            await sleep(1000);
        }
    }
}

/** Samples `docker stats` of the candidate services until stopped. */
function sampleStats() {
    const samples = {};
    let running = true;
    const loop = (async () => {
        while (running) {
            try {
                const ids = compose("ps", "-q", "gateway", "gateway2", "recorder", "recorder2").split("\n").filter(Boolean);
                const out = execFileSync("docker", ["stats", "--no-stream", "--format", "{{json .}}", ...ids], { encoding: "utf8" });
                for (const line of out.split("\n").filter(Boolean)) {
                    const s = JSON.parse(line);
                    const service = s.Name.replace(/^audio-bench-\w+-/, "").replace(/-\d+$/, "");
                    const mem = s.MemUsage.split("/")[0].trim();
                    const mib = parseFloat(mem) * (mem.endsWith("GiB") ? 1024 : mem.endsWith("KiB") ? 1 / 1024 : 1);
                    (samples[service] ??= []).push({ cpu: parseFloat(s.CPUPerc), mib });
                }
            } catch {}
            await sleep(2000);
        }
    })();
    return async () => {
        running = false;
        await loop;
        const summary = {};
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

function makeClients({ count, fld, urls, indexOffset = 0, plan }) {
    const fixture = loadFixture();
    const histogram = newHistogram();
    const runId = fld.split("/").at(-1);
    const clients = [];
    for (let i = 0; i < count; i++) {
        const n = i + indexOffset;
        clients.push(
            new TrackClient({
                urls: [urls[n % urls.length], ...urls.filter((u) => u !== urls[n % urls.length])],
                sub: `spk${n}`,
                trk: `trk-${runId}-${n}`,
                fld,
                fixture,
                histogram,
                firstSampleIndex: 48000 * (7 + (n % 13)),
                plan: plan?.(n),
            }),
        );
    }
    return { clients, histogram };
}

/** Drives every client: one batch per 100 ms each, staggered over 10 slots; a ping every 5 s. */
function drive(clients, rampMs = 0) {
    const started = Date.now();
    clients.forEach((c, i) => setTimeout(() => c.start(), rampMs ? (i * rampMs) / clients.length : 0));
    let tick = 0;
    const timer = setInterval(() => {
        const slot = tick % 10;
        const pingSlot = tick % 500;
        tick++;
        for (let i = slot; i < clients.length; i += 10) {
            const c = clients[i];
            if (!c.ws) continue;
            c.tick();
            if (i % 500 === pingSlot) c.ping();
        }
    }, 10);
    return { stop: () => clearInterval(timer), elapsed: () => Date.now() - started };
}

async function endAll(clients) {
    const reasons = await Promise.all(clients.map((c) => c.end()));
    return reasons.filter((r) => r !== "ENDED").length;
}

function summarize(clients, histogram, extra = {}) {
    const stats = { reconnects: 0, errors: 0, sent: 0, stops: {} };
    for (const c of clients) {
        stats.reconnects += c.stats.reconnects;
        stats.errors += c.stats.errors;
        stats.sent += c.stats.sent;
        for (const [k, v] of Object.entries(c.stats.stops)) stats.stops[k] = (stats.stops[k] ?? 0) + v;
    }
    return { ...stats, histogram, batches: clients.reduce((n, c) => n + c.nextSeq - 1, 0), ...extra };
}

async function verifyAll(clients, fld) {
    const problems = (await Promise.all(clients.map((c) => verifyTrack(c)))).flat();
    const leftovers = await leftoverSegments(fld);
    if (leftovers) problems.push(`${leftovers} objects left under ${fld}/.segments/`);
    return problems;
}

// ---------- scenarios ----------

const scenarios = {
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
        clients.forEach((c) => (c.expectClock = true));
        const d = drive(clients);
        await sleep(75_000);
        d.stop();
        const notEnded = await endAll(clients);
        return { clients, histogram, notEnded };
    },

    async reconnect(fld) {
        const { clients, histogram } = makeClients({ count: 6, fld, urls: GATEWAY_URLS });
        const d = drive(clients);
        for (let i = 0; i < 4; i++) {
            await sleep(10_000);
            clients.forEach((c) => c.cut());
        }
        await sleep(5_000);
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

async function loadWorker() {
    const { count, offset, fld, durationMs, urls, verify } = JSON.parse(opts.worker);
    const lag = monitorEventLoopDelay({ resolution: 10 });
    lag.enable();
    const { clients, histogram } = makeClients({ count, indexOffset: offset, fld, urls });
    const d = drive(clients, 30_000);
    await sleep(durationMs);
    d.stop();
    const notEnded = await endAll(clients);
    const problems = (await Promise.all(clients.slice(0, verify).map((c) => verifyTrack(c)))).flat();
    process.send({
        ...summarize(clients, histogram, { notEnded, problems }),
        loopLagP99Ms: lag.percentile(99) / 1e6,
    });
}

async function load(fld) {
    const tracks = Number(opts.tracks ?? 1000);
    const procs = Number(opts.procs);
    const durationMs = Number(opts.duration ?? 300) * 1000;
    const urls = GATEWAY_URLS.slice(0, Number(opts.gateways));
    const per = Math.ceil(tracks / procs);
    const results = await Promise.all(
        Array.from({ length: procs }, (_, p) => {
            const count = Math.max(0, Math.min(per, tracks - p * per));
            const verify = Math.ceil(Number(opts.verify) / procs);
            const child = fork(here("run.mjs"), ["load", "--worker", JSON.stringify({ count, offset: p * per, fld, durationMs, urls, verify })]);
            return new Promise((resolve, reject) => {
                child.on("message", resolve);
                child.on("exit", (code) => code && reject(new Error(`worker ${p} exited with ${code}`)));
            });
        }),
    );
    const histogram = results.reduce((h, r) => merge(h, r.histogram), newHistogram());
    const sum = (k) => results.reduce((n, r) => n + r[k], 0);
    return {
        histogram,
        reconnects: sum("reconnects"),
        errors: sum("errors"),
        sent: sum("sent"),
        batches: sum("batches"),
        notEnded: sum("notEnded"),
        stops: results.reduce((s, r) => {
            for (const [k, v] of Object.entries(r.stops)) s[k] = (s[k] ?? 0) + v;
            return s;
        }, {}),
        problems: results.flatMap((r) => r.problems),
        benchLoopLagP99Ms: Math.max(...results.map((r) => r.loopLagP99Ms)),
        tracks,
        durationS: durationMs / 1000,
    };
}

// ---------- main ----------

async function main() {
    if (opts.worker) return loadWorker();
    const scenario = positionals[0];
    if (!["ts", "go"].includes(opts.candidate) || !(scenario in scenarios || scenario === "load")) {
        console.error("usage: node run.mjs <correctness|reconnect|crash-gateway|crash-recorder|load> --candidate ts|go [options]");
        process.exit(2);
    }
    stackUp();
    await waitHealthy();
    const runId = `${scenario}-${new Date().toISOString().replace(/[:.]/g, "-")}`;
    const fld = `auto-recordings/bench/${opts.candidate}/${runId}`;
    const stopStats = sampleStats();
    const started = Date.now();

    let result;
    if (scenario === "load") {
        result = await load(fld);
    } else {
        const { clients, histogram, notEnded } = await scenarios[scenario](fld);
        result = summarize(clients, histogram, { notEnded, problems: await verifyAll(clients, fld) });
    }
    const containers = await stopStats();
    const { histogram, problems, ...rest } = result;
    const report = {
        candidate: opts.candidate,
        scenario,
        runId,
        wallSeconds: Math.round((Date.now() - started) / 1000),
        ...rest,
        ackLatencyMs: {
            count: histogram.total,
            p50: percentile(histogram, 0.5),
            p95: percentile(histogram, 0.95),
            p99: percentile(histogram, 0.99),
            max: +histogram.max.toFixed(2),
        },
        containers,
        problems,
        passed: problems.length === 0 && result.notEnded === 0,
    };
    mkdirSync(here("results"), { recursive: true });
    writeFileSync(here(`results/${opts.candidate}-${runId}.json`), JSON.stringify(report, null, 2));
    console.log(JSON.stringify({ ...report, problems: problems.slice(0, 20) }, null, 2));
    process.exit(report.passed ? 0 : 1);
}

main().catch((error) => {
    console.error(error);
    process.exit(1);
});
