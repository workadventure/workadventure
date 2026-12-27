// Fit of serverTimeMs = a × (sampleIndex / 48) + b over a track's SyncPoints (CONTRACT.md §4).

export interface SyncSample {
    sampleIndex: number;
    clientPerfNowMs: number;
    serverOffsetMs: number;
    rttMs: number;
}

export interface Clock {
    a: number;
    b: number;
    uncertaintyMs: number;
}

/**
 * Weighted least squares, weight 1 / (rtt + 1 ms)²: a point's error is at most rtt / 2, so low-RTT points count more.
 * uncertaintyMs = weighted RMS of the residuals + half the smallest RTT (the error no fit can see).
 */
export function fitClock(points: SyncSample[]): Clock | null {
    if (points.length < 2) return null;
    const xs = points.map((p) => p.sampleIndex / 48);
    const ys = points.map((p) => p.clientPerfNowMs + p.serverOffsetMs);
    const ws = points.map((p) => 1 / (Math.max(0, p.rttMs) + 1) ** 2);
    const sw = ws.reduce((s, w) => s + w, 0);
    // Centred sums: x is ~10⁵ ms and y ~10¹² ms, raw sums of squares would lose the slope.
    const mx = xs.reduce((s, x, i) => s + ws[i]! * x, 0) / sw;
    const my = ys.reduce((s, y, i) => s + ws[i]! * y, 0) / sw;
    let sxx = 0;
    let sxy = 0;
    xs.forEach((x, i) => {
        sxx += ws[i]! * (x - mx) ** 2;
        sxy += ws[i]! * (x - mx) * (ys[i]! - my);
    });
    const a = sxx > 1e-9 ? sxy / sxx : 1; // all points at the same sample: assume no drift
    const b = my - a * mx;
    const residual2 = xs.reduce((s, x, i) => s + ws[i]! * (ys[i]! - (a * x + b)) ** 2, 0) / sw;
    const minRtt = Math.min(...points.map((p) => p.rttMs));
    return { a, b, uncertaintyMs: Math.sqrt(residual2) + minRtt / 2 };
}
