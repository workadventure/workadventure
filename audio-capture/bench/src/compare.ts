/* eslint-disable no-console -- a command line tool */
/**
 * Compares what the egress and the browsers recorded of the same meetings (`AUTO_RECORDING_CAPTURE=both`).
 *
 *     npm run compare -- <folder holding auto-recordings/ and auto-recordings-browser/>
 */
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const SAMPLE_RATE = 8000;
/** The files are compared on their loudness, one level every 10 ms: two encoders never give the same samples. */
const LEVELS_PER_SECOND = 100;
const SAMPLES_PER_LEVEL = SAMPLE_RATE / LEVELS_PER_SECOND;
/** Levels are in dB above -60 dBFS. Between "quiet" and "voice" is neither: a threshold edge is not a hole. */
const VOICE = 20;
const QUIET = 5;
const WINDOW = 10 * LEVELS_PER_SECOND;
const MAX_LAG = 2 * LEVELS_PER_SECOND;

/** What makes the command fail. */
const MAX_DURATION_ERROR_S = 0.5;
const MAX_LAG_S = 0.5;
const MAX_LAG_CHANGE_S = 0.1;
const MAX_HOLE_S = 0.5;
const MIN_CORRELATION = 0.6;

export interface Track {
    file: string | null;
    speaker: string;
    offsetSeconds: number;
    durationSeconds: number | null;
    timesFromEgress?: boolean;
    timesFromCapture?: boolean;
}

export interface Manifest {
    meetingId: string;
    tracks: Track[];
}

export type Decode = (file: string) => Int16Array;

/** The loudness of each 10 ms, in dB above -60 dBFS (0 = silence). */
export function levels(pcm: Int16Array): Float32Array {
    const result = new Float32Array(Math.floor(pcm.length / SAMPLES_PER_LEVEL));
    for (let i = 0; i < result.length; i++) {
        let energy = 0;
        for (let j = 0; j < SAMPLES_PER_LEVEL; j++) energy += (pcm[i * SAMPLES_PER_LEVEL + j] ?? 0) ** 2;
        const rms = Math.sqrt(energy / SAMPLES_PER_LEVEL) / 32768;
        result[i] = Math.max(0, 20 * Math.log10(rms + 1e-9) + 60);
    }
    return result;
}

export interface WindowLag {
    atSeconds: number;
    /** Positive: the browser's file is late on the egress's. */
    lagSeconds: number;
    correlation: number;
}

function correlationAt(a: Float32Array, b: Float32Array, from: number, lag: number): number {
    let [sumA, sumB, sumAA, sumBB, sumAB] = [0, 0, 0, 0, 0];
    for (let i = from; i < from + WINDOW; i++) {
        const x = a[i] ?? 0;
        const y = b[i + lag] ?? 0;
        sumA += x;
        sumB += y;
        sumAA += x * x;
        sumBB += y * y;
        sumAB += x * y;
    }
    const variances = (sumAA - sumA ** 2 / WINDOW) * (sumBB - sumB ** 2 / WINDOW);
    return variances > 0 ? (sumAB - (sumA * sumB) / WINDOW) / Math.sqrt(variances) : 0;
}

/** The lag of every 10 s holding at least 1 s of voice. Flat is good, a ramp is a clock drift, a step is a hole. */
export function windowLags(egress: Float32Array, browser: Float32Array): WindowLag[] {
    const result: WindowLag[] = [];
    for (let from = 0; from < egress.length; from += WINDOW) {
        const voice = egress.subarray(from, from + WINDOW).filter((level) => level > VOICE).length;
        if (voice < LEVELS_PER_SECOND) continue;
        let best = { lag: 0, correlation: -1 };
        for (let lag = -MAX_LAG; lag <= MAX_LAG; lag++) {
            const correlation = correlationAt(egress, browser, from, lag);
            if (correlation > best.correlation) best = { lag, correlation };
        }
        result.push({
            atSeconds: from / LEVELS_PER_SECOND,
            lagSeconds: best.lag / LEVELS_PER_SECOND,
            correlation: best.correlation,
        });
    }
    return result;
}

/**
 * The voice of `from` that `to` does not have, once `to` is shifted by `lagSeconds`. A hole lasts until `to` has sound
 * again: the pauses between its words do not split it.
 */
export function missingVoice(from: Float32Array, to: Float32Array, lagSeconds: number) {
    const lag = Math.round(lagSeconds * LEVELS_PER_SECOND);
    let [total, longest, longestAt, hole, holeAt] = [0, 0, 0, 0, 0];
    from.forEach((level, i) => {
        if ((to[i + lag] ?? 0) >= QUIET) hole = 0;
        else if (level > VOICE) {
            if (hole === 0) holeAt = i;
            hole++;
            total++;
            if (hole > longest) [longest, longestAt] = [hole, holeAt];
        }
    });
    return {
        totalSeconds: total / LEVELS_PER_SECOND,
        longestSeconds: longest / LEVELS_PER_SECOND,
        longestAtSeconds: longestAt / LEVELS_PER_SECOND,
    };
}

/** One speaker's files, each at its place in the meeting: a track resumed after a cut has several. */
function timeline(side: string, tracks: Track[], decode: Decode, problems: string[]): Float32Array {
    const placed: { at: number; levels: Float32Array }[] = [];
    if (tracks.length === 0) problems.push(`${side}: not in the manifest`);
    for (const track of tracks) {
        if (track.file === null) {
            problems.push(`${side}: no file`);
            continue;
        }
        if (!(track.timesFromEgress ?? track.timesFromCapture)) problems.push(`${side}: approximate times`);
        let pcm: Int16Array;
        try {
            pcm = decode(track.file);
        } catch (error) {
            problems.push(`${side}: cannot read ${track.file} (${String(error)})`);
            continue;
        }
        const seconds = pcm.length / SAMPLE_RATE;
        if (track.durationSeconds !== null && Math.abs(seconds - track.durationSeconds) > MAX_DURATION_ERROR_S) {
            problems.push(`${side}: file of ${seconds.toFixed(2)} s, ${track.durationSeconds} s in the manifest`);
        }
        placed.push({ at: Math.round(track.offsetSeconds * LEVELS_PER_SECOND), levels: levels(pcm) });
    }
    const result = new Float32Array(Math.max(0, ...placed.map((file) => file.at + file.levels.length)));
    for (const file of placed) {
        file.levels.forEach((level, i) => {
            const slot = file.at + i;
            if (slot >= 0) result[slot] = Math.max(result[slot] ?? 0, level);
        });
    }
    return result;
}

export function compareSpeaker(egressTracks: Track[], browserTracks: Track[], decode: Decode) {
    const problems: string[] = [];
    const egress = timeline("egress", egressTracks, decode, problems);
    const browser = timeline("browser", browserTracks, decode, problems);
    const lags = windowLags(egress, browser);
    const matched = lags.filter(({ correlation }) => correlation >= MIN_CORRELATION);
    const sorted = matched.map(({ lagSeconds }) => lagSeconds).sort((a, b) => a - b);
    const lag = sorted[Math.floor(sorted.length / 2)] ?? 0;
    const lagChange = (sorted.at(-1) ?? 0) - (sorted[0] ?? 0);
    const lostByBrowser = missingVoice(egress, browser, lag);
    const lostByEgress = missingVoice(browser, egress, -lag);

    if (lags.length === 0) problems.push("no voice in the egress file: nothing was compared");
    for (const { atSeconds, correlation } of lags) {
        if (correlation < MIN_CORRELATION) {
            problems.push(`the voices do not match at ${atSeconds} s (correlation ${correlation.toFixed(2)})`);
        }
    }
    if (Math.abs(lag) > MAX_LAG_S) problems.push(`the files are ${lag} s apart`);
    if (lagChange > MAX_LAG_CHANGE_S) problems.push(`the lag moves by ${lagChange.toFixed(2)} s during the meeting`);
    for (const [side, lost] of Object.entries({ browser: lostByBrowser, egress: lostByEgress })) {
        if (lost.longestSeconds > MAX_HOLE_S) {
            problems.push(`${side}: ${lost.longestSeconds} s of voice missing at ${lost.longestAtSeconds} s`);
        }
    }
    return { lagSeconds: lag, lags, lostByBrowser, lostByEgress, problems };
}

/** `aresample=async=1` puts back the silence of a file whose timestamps have gaps. */
function decodeWithFfmpeg(path: string): Int16Array {
    const filter = `aresample=${SAMPLE_RATE}:async=1`;
    const args = ["-v", "error", "-i", path, "-af", filter, "-ac", "1", "-f", "s16le", "-"];
    const pcm = execFileSync("ffmpeg", args, { maxBuffer: 2 ** 30 });
    return new Int16Array(new Uint8Array(pcm).buffer);
}

function manifests(folder: string): Map<string, Manifest> {
    const paths = readdirSync(folder, { recursive: true, encoding: "utf8" }).filter((p) => p.endsWith("manifest.json"));
    return new Map(
        paths.map((path) => {
            const manifest = JSON.parse(readFileSync(join(folder, path), "utf8")) as Manifest;
            return [manifest.meetingId, manifest];
        }),
    );
}

function main(root: string | undefined): void {
    if (!root) throw new Error("usage: npm run compare -- <folder>");
    const egress = manifests(join(root, "auto-recordings"));
    const browser = manifests(join(root, "auto-recordings-browser"));
    const decode: Decode = (file) => decodeWithFfmpeg(join(root, file));
    const meetingIds = new Set([...egress.keys(), ...browser.keys()]);
    if (meetingIds.size === 0) throw new Error(`no manifest under ${root}`);
    let failed = 0;
    for (const meetingId of meetingIds) {
        const egressTracks = egress.get(meetingId)?.tracks ?? [];
        const browserTracks = browser.get(meetingId)?.tracks ?? [];
        for (const speaker of new Set([...egressTracks, ...browserTracks].map((track) => track.speaker))) {
            const isSpeaker = (track: Track) => track.speaker === speaker;
            const result = compareSpeaker(egressTracks.filter(isSpeaker), browserTracks.filter(isSpeaker), decode);
            if (result.problems.length > 0) failed++;
            console.log(`\n${result.problems.length > 0 ? "FAIL" : "ok  "} meeting ${meetingId}, speaker ${speaker}`);
            console.log(`  lag ${result.lagSeconds} s, by window: ${result.lags.map((w) => w.lagSeconds).join(" ")}`);
            console.log(`  voice only in the egress file: ${result.lostByBrowser.totalSeconds} s`);
            console.log(`  voice only in the browser file: ${result.lostByEgress.totalSeconds} s`);
            for (const problem of result.problems) console.log(`  - ${problem}`);
        }
    }
    process.exitCode = failed > 0 ? 1 : 0;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) main(process.argv[2]);
