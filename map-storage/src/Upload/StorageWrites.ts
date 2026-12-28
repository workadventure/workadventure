/** A ZIP replaces its directory, so it must wait for child writes and vice versa. */
export class StorageWrites {
    private readonly pending = new Map<string, Promise<void>>();

    async run(storageKey: string | readonly string[], write: () => Promise<void>): Promise<void> {
        // Terminate every component so "office" never blocks "office-2". The root matches all keys.
        const keys = (typeof storageKey === "string" ? [storageKey] : storageKey).map((key) =>
            key
                .split("/")
                .filter((part) => part && part !== ".")
                .map((part) => part + "/")
                .join(""),
        );
        const blockers = new Set<Promise<void>>();
        for (const [other, pending] of this.pending) {
            if (keys.some((key) => other.startsWith(key) || key.startsWith(other))) blockers.add(pending);
        }

        // Each caller receives its own error. A failed predecessor must not cancel later writes.
        const current = Promise.allSettled(blockers).then(write);
        for (const key of keys) this.pending.set(key, current);
        try {
            await current;
        } finally {
            for (const key of keys) {
                if (this.pending.get(key) === current) this.pending.delete(key);
            }
        }
    }
}

/** Keep the reservation until every in-flight file operation has stopped, including on failure. */
export async function finishWrites(writes: Promise<void>[]): Promise<void> {
    for (const result of await Promise.allSettled(writes)) {
        if (result.status === "rejected") throw result.reason;
    }
}
