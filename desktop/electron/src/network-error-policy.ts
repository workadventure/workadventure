/**
 * Chromium's code for a `net.fetch` that got no answer (offline, blocked, reset, timed out…), shown to the user
 * because it is what support needs. Undefined for any other error, such as an answer that is not JSON.
 */
export function networkErrorCode(error: unknown): string | undefined {
    if (!(error instanceof Error)) {
        return undefined;
    }
    // From AbortSignal.timeout(): our own limit, which Chromium has no code for.
    if (error.name === "TimeoutError") {
        return "ERR_TIMED_OUT";
    }
    return /\bnet::(ERR_\w+)/.exec(error.message)?.[1];
}
