/**
 * The source the in-app picker chose, waiting for the getDisplayMedia() call that shares it with the
 * computer sound: only getDisplayMedia captures that sound (loopback), and it has no way to name a source.
 * Keyed by frame, and only good for a few seconds: the page calls getDisplayMedia() right after.
 */
const PENDING_MS = 10_000;
const pending = new Map<string, { sourceId: string; at: number }>();

type Frame = { processId: number; routingId: number };
const key = (frame: Frame) => `${frame.processId}:${frame.routingId}`;

export function setDisplayMediaSource(frame: Frame, sourceId: string): void {
    pending.set(key(frame), { sourceId, at: Date.now() });
}

export function takeDisplayMediaSource(frame: Frame): string | undefined {
    const entry = pending.get(key(frame));
    pending.delete(key(frame));
    return entry && Date.now() - entry.at < PENDING_MS ? entry.sourceId : undefined;
}
