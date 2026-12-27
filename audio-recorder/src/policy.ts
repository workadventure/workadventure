// The recorder's decisions, without I/O: what a track needs now, and how many tracks one recorder should hold.

/** The fields of `audio:x:t:<trk>` the decisions read. */
export interface TrackState {
    startMs?: string;
    seen?: string;
    ended?: string;
    done?: string;
    /** Last stream id copied to S3 ("<ms>-<n>"). */
    cursor?: string;
}

export interface Timing {
    segmentMs: number;
    idleMs: number;
    flushMarginMs: number;
}

export type Action = "flush" | "finalize" | null;

/** When the oldest audio not yet on S3 reached Redis: the cursor's time, or the start (a resumed track has both). */
export function unflushedSince(state: TrackState): number {
    return Math.max(Number(state.startMs), Number(state.cursor?.split("-")[0] ?? 0));
}

export function nextAction(state: TrackState, now: number, timing: Timing): Action {
    if (!state.startMs) return null; // deleted under us, or not a real track
    if (state.done || state.ended || now - Number(state.seen) > timing.idleMs) return "finalize";
    if (now - unflushedSince(state) >= timing.segmentMs - timing.flushMarginMs) return "flush";
    return null;
}

/** Why a track is finalized: its End arrived, or nothing came for too long (a tab closed without End). */
export function finalizeCause(state: TrackState): "ended" | "idle" {
    return state.ended ? "ended" : "idle";
}

/** An even split, plus some slack so a track freed by a dying recorder is picked up before the others rebalance. */
export function fairShare(tracks: number, recorders: number): number {
    return Math.ceil(tracks / Math.max(1, recorders)) + 5;
}

/** Tracks to give back: the ones above the share, never one in the middle of a write. */
export function excessTracks(owned: Iterable<string>, busy: ReadonlySet<string>, share: number): string[] {
    return [...owned].filter((trk) => !busy.has(trk)).slice(share);
}
