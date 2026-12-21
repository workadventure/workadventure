#!/usr/bin/env node
/**
 * Regenerate the PWTEST_SHARD_WEIGHTS values in .github/workflows/build-test-and-deploy.yml.
 *
 * Playwright's `--shard` balances by test COUNT. Our tests are wildly uneven (a 0.7s error-page
 * check and a 60s matrix-chat test both count as "1"), so a count-balanced split left the chromium
 * shards 3.5x apart in wall time and the slowest one alone defined the whole pipeline's duration.
 *
 * `PWTEST_SHARD_WEIGHTS` ("a:b:c") sets each shard's test count explicitly. Shards are still
 * contiguous runs of whole spec files in listing order, so choosing the counts places the
 * boundaries — and the boundaries can be placed to balance DURATION instead of count.
 *
 * Usage:
 *   node scripts/shard-weights.mjs [runId...]   # default: latest build-test-and-deploy run
 *
 * Pass the ids of 2-3 recent runs based on master: the times are averaged, and the latest run may come
 * from an old release branch.
 *
 * Needs `gh` authenticated, and the Room API client built, or `--list` cannot import room-api.spec:
 *   (cd ../libs/room-api-clients/room-api-client-js && npm ci && npm run ts-proto)
 * room-api.spec also wants ROOM_API_SECRET_KEY set in ../.env (any value).
 */
import { execFileSync } from "node:child_process";

/** project -> [shards, grep-invert] — must match the workflow matrix. */
const PROJECTS = {
    chromium: [11, "@slow|@nodesktop"],
    firefox: [7, "@slow|@nofirefox|@nodesktop"],
    mobilechromium: [3, "@slow|@nomobile"],
    mobilefirefox: [2, "@slow|@nomobile|@nofirefox"],
};

const sh = (cmd, args) => execFileSync(cmd, args, { encoding: "utf8", maxBuffer: 512 * 1024 * 1024 });

/**
 * A test is keyed by its titles, not its file, so its timing follows it when a spec file is split, and without its
 * tags, so tagging it (say @nomobile) does not lose its timing either.
 */
const testKey = (project, titles) => `${project}\t${titles.replace(/\s*@\w+/g, "")}`;

/** Per-project, per-test time (seconds) from a finished CI run's logs. */
function durations(runId) {
    const jobs = JSON.parse(sh("gh", ["run", "view", runId, "--json", "jobs"])).jobs.filter((j) =>
        j.name.startsWith("End to end tests with"),
    );
    const out = new Map();
    // The list reporter prints: [project] › path/to/file.spec.ts:12:5 › describe › title (1.2s), with
    // " (retry #1)" before the time of a retry. Units scale with the value: 900ms, 12.3s, 2.0m. Missing "m"
    // silently zeroes the SLOWEST tests, which is precisely backwards for balancing — keep all three.
    const line = /\[(\w+)\] › \S+\.spec\.ts:\d+:\d+ › (.*?)(?: \(retry #\d+\))? \((\d+(?:\.\d+)?)(ms|s|m)\)/g;
    const scale = { ms: 1 / 1000, s: 1, m: 60 };
    for (const job of jobs) {
        const log = sh("gh", ["run", "view", "--job", String(job.databaseId), "--log"]);
        for (const [, project, titles, n, unit] of log.matchAll(line)) {
            const key = testKey(project, titles);
            out.set(key, (out.get(key) ?? 0) + Number(n) * scale[unit]);
        }
    }
    if (!out.size) throw new Error(`No test durations found in run ${runId} — did the e2e jobs run?`);
    return out;
}

/** Spec files in Playwright's shard order, with how many tests each contributes and how long they take. */
function listGroups(project, ignore, seconds) {
    const log = sh("npm", [
        "run", "test-prod-like", "--silent", "--",
        `--project=${project}`, "--grep-invert", ignore, "--list",
    ]);
    const groups = [];
    const line = new RegExp(`\\[${project}\\] › (\\S+\\.spec\\.ts):\\d+:\\d+ › (.*\\S)`, "g");
    for (const [, file, titles] of log.matchAll(line)) {
        if (groups.at(-1)?.file !== file) groups.push({ file, tests: 0, seconds: 0, untimed: 0 });
        const group = groups.at(-1);
        const time = seconds.get(testKey(project, titles));
        group.tests++;
        group.seconds += time ?? 0;
        if (time === undefined) group.untimed++;
    }
    return groups;
}

/** Split `groups` into `n` contiguous blocks minimising the slowest block (binary search on the cap). */
function partition(groups, n) {
    const fill = (cap) => {
        const blocks = [[]];
        let acc = 0;
        for (const g of groups) {
            if (acc + g.seconds > cap && blocks.at(-1).length) (blocks.push([]), (acc = 0));
            blocks.at(-1).push(g);
            acc += g.seconds;
        }
        return blocks;
    };
    let lo = Math.max(...groups.map((g) => g.seconds));
    let hi = groups.reduce((a, g) => a + g.seconds, 0);
    while (hi - lo > 0.001) {
        const mid = (lo + hi) / 2;
        if (fill(mid).length <= n) hi = mid;
        else lo = mid;
    }
    const blocks = fill(hi);
    while (blocks.length < n) blocks.push([]); // a project with fewer files than shards
    return blocks;
}

const runIds = process.argv.length > 2 ? process.argv.slice(2) : [String(
    JSON.parse(sh("gh", ["run", "list", "--workflow=build-test-and-deploy.yml",
        "--status=success", "--limit=1", "--json", "databaseId"]))[0].databaseId,
)];
console.log(`Reading test durations from run(s) ${runIds.join(", ")}...\n`);
// Each job gets a VM of its own, and one VM runs all its tests up to 25% slower than another: averaging several
// runs keeps the weights from following that noise.
const runs = runIds.map(durations);
const seconds = new Map();
for (const key of new Set(runs.flatMap((run) => [...run.keys()]))) {
    const times = runs.map((run) => run.get(key)).filter((time) => time !== undefined);
    seconds.set(key, times.reduce((a, t) => a + t, 0) / times.length);
}

for (const [project, [shards, ignore]] of Object.entries(PROJECTS)) {
    const groups = listGroups(project, ignore, seconds);
    const tests = groups.reduce((a, g) => a + g.tests, 0);
    const untimed = groups.filter((g) => g.untimed);
    if (untimed.reduce((a, g) => a + g.untimed, 0) > tests / 2) {
        throw new Error(
            `${project}: no timing for most of its ${tests} tests. The run's log titles probably no longer ` +
                `match --list output; weights would be meaningless.`,
        );
    }
    const blocks = partition(groups, shards);
    const weights = blocks.map((b) => b.reduce((a, g) => a + g.tests, 0));
    const times = blocks.map((b) => b.reduce((a, g) => a + g.seconds, 0));
    console.log(`${project} x${shards}`);
    console.log(`  shardWeights: "${weights.join(":")}"`);
    console.log(`  predicted: ${times.map((t) => `${t.toFixed(0)}s`).join(" ")} (max ${Math.max(...times).toFixed(0)}s)`);
    if (untimed.length) {
        // Tests skipped at runtime print no time, and new ones have none yet.
        console.log(`  note: no timing, treated as 0s: ${untimed.map((g) => `${g.file} (${g.untimed})`).join(", ")}`);
    }
    console.log();
}
