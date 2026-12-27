#!/usr/bin/env node
// Picks what a cleanup run reads, and remembers what was read. See SKILL.md.
//
//   node slices.mjs pick [code|docs|architecture|docs-structure]    prints JSON, changes nothing
//   node slices.mjs record <commit> [--note "<text>"]... <key>...   updates the ledger issue
//   node slices.mjs links                                           prints the broken links of the docs, except those
//                                                                   in the files of active pull requests
//
// It reads the files of the current checkout.
import { execFile, execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const REPOSITORY = "repos/workadventure/workadventure";
const LABEL = "code-cleanup";
const LEDGER_TITLE = "Code cleanup ledger";
const MAX_OPEN_PRS = 3;
const MAX_OPEN_ISSUES = 2;
const BUSY_DAYS = 14;
const WIDE_EVERY_DAYS = 28;
const MAX_NOTES = 50;
const WIDE_MODES = ["architecture", "docs-structure"];

const KINDS = {
    // Size in lines
    code: {
        cap: 3000,
        size: (text) => text.split("\n").length,
        matches: (file) =>
            /\.(ts|svelte|js|mjs|cjs|php|scss|css)$/.test(file) &&
            !/(^|\/)(i18n|tests?|dist|public|vendor|[^/]*generated[^/]*)\/|\.(test|spec|d)\.ts$|^(maps|docs)\//.test(
                file,
            ),
        // A directory that was clean and has not changed is still clean
        rescanUnchanged: false,
    },
    // Size in words
    docs: {
        cap: 3500,
        size: (text) => text.split(/\s+/).length,
        matches: (file) =>
            /\.mdx?$/.test(file) &&
            !/(^|\/)(CHANGELOG|LICENSE|CLAUDE\.md)|^play\/announcements\/|^\.|^maps\/|self-hosting\/env-variables\.md$/.test(
                file,
            ),
        // A page goes stale when the code changes, not when the page does
        rescanUnchanged: true,
    },
};

/** One unit per directory, or several (`dir`, `dir#2`…) when it is larger than `cap`. */
export function splitIntoUnits(files, cap) {
    const byDirectory = Map.groupBy(files, (file) => path.posix.dirname(file.path));
    const units = [];
    for (const [directory, members] of [...byDirectory].sort(([a], [b]) => (a < b ? -1 : 1))) {
        let unit;
        let count = 0;
        for (const file of members.sort((a, b) => (a.path < b.path ? -1 : 1))) {
            if (!unit || unit.size + file.size > cap) {
                count += 1;
                unit = { key: count === 1 ? directory : `${directory}#${count}`, directory, size: 0, files: [] };
                units.push(unit);
            }
            unit.files.push(file);
            unit.size += file.size;
        }
    }
    return units;
}

const lastScan = (ledger, key) => {
    const [date = "", commit] = (ledger.scanned[key] ?? "").split(" ");
    return { date, commit };
};

function sharedDepth(a, b) {
    const [left, right] = [a.split("/"), b.split("/")];
    const different = left.findIndex((part, index) => part !== right[index]);
    return different === -1 ? left.length : different;
}

/**
 * The unit read longest ago, completed with its neighbours up to `cap`. Files of active pull requests are left out,
 * and a unit mostly made of them waits for another run.
 */
export function pickSlice({ units, ledger, cap, busy, changedSince, rescanUnchanged, random = Math.random }) {
    const isDue = (unit) => {
        const { commit } = lastScan(ledger, unit.key);
        if (!commit || rescanUnchanged) {
            return true;
        }
        const changed = changedSince(commit);
        return !changed || unit.files.some((file) => changed.has(file.path));
    };

    const candidates = units
        .map((unit) => {
            const files = unit.files.filter((file) => !busy.has(file.path));
            return {
                ...unit,
                date: lastScan(ledger, unit.key).date,
                order: random(),
                files,
                busyFiles: unit.files.filter((file) => busy.has(file.path)),
                freeSize: files.reduce((total, file) => total + file.size, 0),
            };
        })
        .filter((unit) => unit.freeSize * 2 >= unit.size && isDue(unit))
        .sort((a, b) => (a.date === b.date ? a.order - b.order : a.date < b.date ? -1 : 1));

    const [first, ...others] = candidates;
    if (!first) {
        return undefined;
    }
    const slice = [first];
    let size = first.freeSize;
    const neighbours = others
        .filter((unit) => unit.date <= first.date)
        .sort((a, b) => sharedDepth(b.directory, first.directory) - sharedDepth(a.directory, first.directory));
    for (const unit of neighbours) {
        if (size + unit.freeSize <= cap) {
            slice.push(unit);
            size += unit.freeSize;
        }
    }
    return {
        keys: slice.map((unit) => unit.key),
        size,
        files: slice.flatMap((unit) => unit.files.map((file) => file.path)),
        busyFiles: slice.flatMap((unit) => unit.busyFiles.map((file) => file.path)),
    };
}

const daysBetween = (from, to) => (Date.parse(to) - Date.parse(from)) / 86_400_000;

/** A wide run once a month, alternating between code and docs. Otherwise docs on Fridays and code on other days. */
export function chooseMode(ledger, today, openIssues) {
    const wide = WIDE_MODES.map((mode) => ({ mode, date: lastScan(ledger, mode).date }));
    const latest = [ledger.started ?? today, ...wide.map(({ date }) => date)].sort().at(-1);
    if (daysBetween(latest, today) >= WIDE_EVERY_DAYS && openIssues < MAX_OPEN_ISSUES) {
        return wide.sort((a, b) => (a.date < b.date ? -1 : a.date > b.date ? 1 : 0))[0].mode;
    }
    return new Date(today).getUTCDay() === 5 ? "docs" : "code";
}

export function parseLedger(body) {
    const json = /```json\r?\n([\s\S]*?)\r?\n```/.exec(body)?.[1];
    if (!json) {
        throw new Error(`The "${LEDGER_TITLE}" issue has no JSON block. Restore it from the issue's edit history.`);
    }
    return { scanned: {}, notes: [], ...JSON.parse(json) };
}

export function formatLedger(ledger) {
    return [
        "Memory of the `code-cleanup` skill: when each directory was last read, and at which commit.",
        "The skill rewrites this text on every run. To make it read a directory again, delete its line.",
        "",
        "```json",
        JSON.stringify(ledger, null, 1),
        "```",
        "",
    ].join("\n");
}

export function recordScan(ledger, { commit, keys, notes, today }) {
    const scanned = { ...ledger.scanned };
    for (const key of keys) {
        scanned[key] = `${today} ${commit}`;
    }
    return {
        ...ledger,
        started: ledger.started ?? today,
        scanned: Object.fromEntries(Object.entries(scanned).sort(([a], [b]) => (a < b ? -1 : 1))),
        notes: [...ledger.notes, ...notes.map((text) => `${today} ${text}`)].slice(-MAX_NOTES),
    };
}

/** The repository is public: anybody can comment, but only the team may tell the skill what to do. */
export function fromTeam(comments) {
    return comments
        .filter(
            ({ author_association, body }) => ["OWNER", "MEMBER", "COLLABORATOR"].includes(author_association) && body,
        )
        .map(({ body }) => body);
}

/**
 * The links of a page, images included, that lead nowhere: relative links, and the addresses of the documentation site
 * whose pages are all in this repository.
 */
export function brokenLinks(page, text, exists) {
    const withoutCode = text.replace(/```[\s\S]*?```|`[^`\n]*`/g, "");
    return [...withoutCode.matchAll(/\]\((\/(?:user|map-building)\/[^)\s#]+|(?![a-z]+:|[/#<])[^)\s#]+)/gi)]
        .map(([, link]) => link)
        .filter((link) => {
            const from = link.startsWith("/") ? "docs" : path.posix.dirname(page);
            const target = path.posix.join(from, decodeURI(link));
            return !["", ".md", ".mdx"].some((extension) => exists(target + extension));
        });
}

const run = (command, args, input) =>
    execFileSync(command, args, {
        encoding: "utf8",
        input,
        maxBuffer: 1024 ** 3,
        stdio: ["pipe", "pipe", "inherit"],
    }).trim();

/** Calls the REST API: `gh pr` and `gh issue` use GraphQL, which cloud sessions refuse. */
async function api(path) {
    const { stdout } = await promisify(execFile)("gh", ["api", `${REPOSITORY}/${path}`], { maxBuffer: 1024 ** 3 });
    return JSON.parse(stdout);
}

async function apiList(path) {
    const items = [];
    for (let page = 1; ; page += 1) {
        const batch = await api(`${path}${path.includes("?") ? "&" : "?"}per_page=100&page=${page}`);
        items.push(...batch);
        if (batch.length < 100) {
            return items;
        }
    }
}

/** A few at a time: GitHub refuses too many requests at once. */
async function mapInBatches(items, callback) {
    const results = [];
    for (let start = 0; start < items.length; start += 10) {
        results.push(...(await Promise.all(items.slice(start, start + 10).map(callback))));
    }
    return results;
}

const filesOf = async ({ number }) => (await apiList(`pulls/${number}/files`)).map(({ filename }) => filename);

/** Everything with the label: the ledger, the proposals (issues) and the pull requests. */
async function readMemory() {
    const all = await apiList(`issues?labels=${LABEL}&state=all`);
    const issues = all.filter((item) => !item.pull_request);
    const ledgerIssue = issues.find(({ title }) => title === LEDGER_TITLE);
    return {
        ledgerIssue,
        proposals: issues.filter((issue) => issue !== ledgerIssue),
        pullRequests: all.filter((item) => item.pull_request),
    };
}

/** What a later run needs to know about a pull request or a proposal. */
async function summarize(item) {
    const { number, title, html_url: url, body, state, state_reason: reason, pull_request: pullRequest } = item;
    const discussion = [`issues/${number}/comments`];
    if (pullRequest) {
        discussion.push(`pulls/${number}/comments`, `pulls/${number}/reviews`);
    }
    return {
        ...{ number, title, url, body },
        state: pullRequest?.merged_at ? "merged" : state,
        ...(!pullRequest && reason && { reason }),
        teamComments: fromTeam((await Promise.all(discussion.map(apiList))).flat()),
    };
}

function readFiles(kind) {
    return run("git", ["ls-files"])
        .split("\n")
        .filter(kind.matches)
        .map((file) => ({ path: file, size: kind.size(readFileSync(file, "utf8")) }));
}

const allBrokenLinks = (ignoredPages) =>
    readFiles(KINDS.docs)
        .filter(({ path: page }) => !ignoredPages.has(page))
        .flatMap(({ path: page }) =>
            brokenLinks(page, readFileSync(page, "utf8"), existsSync).map((link) => `${page}: ${link}`),
        );

async function filesOfActivePullRequests(today) {
    const since = Date.parse(today) - BUSY_DAYS * 86_400_000;
    const pullRequests = await apiList("pulls?state=open");
    const active = pullRequests.filter(
        ({ updated_at, user }) => Date.parse(updated_at) >= since && user.type !== "Bot",
    );
    return new Set((await mapInBatches(active, filesOf)).flat());
}

function changedFilesSince() {
    const cache = new Map();
    return (commit) => {
        if (!cache.has(commit)) {
            let changed;
            try {
                changed = new Set(run("git", ["diff", "--name-only", commit, "HEAD"]).split("\n"));
            } catch {
                // Unknown commit (shallow clone): read the unit again
            }
            cache.set(commit, changed);
        }
        return cache.get(commit);
    };
}

async function pick(requestedMode, today) {
    const { ledgerIssue, proposals, pullRequests } = await readMemory();
    const ledger = ledgerIssue ? parseLedger(ledgerIssue.body) : { scanned: {}, notes: [] };
    const isOpen = ({ state }) => state === "open";
    const openProposals = proposals.filter(isOpen).length;
    const mode = requestedMode ?? chooseMode(ledger, today, openProposals);
    const commit = run("git", ["rev-parse", "HEAD"]).slice(0, 12);
    const common = { mode, commit, notes: ledger.notes };

    if (WIDE_MODES.includes(mode)) {
        if (openProposals >= MAX_OPEN_ISSUES) {
            return { ...common, stop: `${openProposals} proposals are already open` };
        }
        return { ...common, keys: [mode], earlierProposals: await mapInBatches(proposals, summarize) };
    }

    const kind = KINDS[mode];
    if (!kind) {
        throw new Error(`Unknown mode "${mode}"`);
    }
    const openPullRequests = pullRequests.filter(isOpen).length;
    if (openPullRequests >= MAX_OPEN_PRS) {
        return { ...common, stop: `${openPullRequests} cleanup pull requests are waiting for a review` };
    }

    const busy = await filesOfActivePullRequests(today);
    const slice = pickSlice({
        units: splitIntoUnits(readFiles(kind), kind.cap),
        ledger,
        cap: kind.cap,
        busy,
        changedSince: changedFilesSince(),
        rescanUnchanged: kind.rescanUnchanged,
    });
    if (!slice) {
        return { ...common, stop: "nothing changed since the last scan" };
    }
    const files = new Set(slice.files);
    // ponytail: one request per earlier pull request. After several years, look at the latest ones only.
    const related = await mapInBatches(pullRequests, async (item) =>
        (await filesOf(item)).some((file) => files.has(file)) ? summarize(item) : undefined,
    );
    return {
        ...common,
        ...slice,
        ...(mode === "docs" && { brokenLinks: allBrokenLinks(busy) }),
        earlierPullRequests: related.filter(Boolean),
    };
}

async function record(args, today) {
    const [commit, ...rest] = args;
    const notes = [];
    const keys = [];
    while (rest.length > 0) {
        const arg = rest.shift();
        if (arg === "--note") {
            notes.push(rest.shift());
        } else {
            keys.push(arg);
        }
    }
    if (!/^[0-9a-f]{7,40}$/.test(commit ?? "") || keys.length === 0) {
        throw new Error('Usage: slices.mjs record <commit> [--note "<text>"]... <key>...');
    }
    const { ledgerIssue } = await readMemory();
    if (!ledgerIssue) {
        throw new Error(`No "${LEDGER_TITLE}" issue: see "Setup" in SKILL.md`);
    }
    const body = formatLedger(recordScan(parseLedger(ledgerIssue.body), { commit, keys, notes, today }));
    run(
        "gh",
        ["api", "-X", "PATCH", `${REPOSITORY}/issues/${ledgerIssue.number}`, "--input", "-"],
        JSON.stringify({ body }),
    );
    return `Recorded in ${ledgerIssue.html_url}`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
    const [command, ...args] = process.argv.slice(2);
    const today = new Date().toISOString().slice(0, 10);
    process.chdir(run("git", ["rev-parse", "--show-toplevel"]));
    if (command === "pick") {
        console.info(JSON.stringify(await pick(args[0], today), null, 2));
    } else if (command === "record") {
        console.info(await record(args, today));
    } else if (command === "links") {
        console.info(allBrokenLinks(await filesOfActivePullRequests(today)).join("\n"));
    } else if (command === "empty-ledger") {
        console.info(formatLedger({ started: today, scanned: {}, notes: [] }));
    } else {
        throw new Error("Usage: slices.mjs pick [mode] | record <commit> <key>... | links | empty-ledger");
    }
}
