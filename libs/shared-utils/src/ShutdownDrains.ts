/**
 * Where services say "I hold something in memory that must reach its destination
 * before this process exits".
 *
 * A service registers itself where it is built, so the server does not have to name
 * each one. A service that does not register silently loses its buffer on every deploy.
 *
 * Shared by the back and the pusher: both hold analytics in memory that a deploy
 * would otherwise throw away, and the registry has nothing process-specific in it.
 *
 * Registration only records the callback: nothing runs until `runDrains` is
 * called.
 */
type DrainableService = {
    name: string;
    /** Flush what is buffered, within the budget. Must not reject on timeout. */
    drain: (timeoutMs: number) => Promise<void>;
    /** Release the timers and stop accepting work. Runs whether the drain worked or not. */
    stop: () => void;
};

const services: DrainableService[] = [];

export function registerDrainableService(service: DrainableService): void {
    services.push(service);
}

/**
 * Drains everything registered, in parallel, and reports each failure by name.
 *
 * Parallel rather than sequential because the budget is wall-clock: services do
 * not contend, and running them in series would make the shutdown budget their
 * sum rather than their maximum.
 *
 * Never rejects. A service that throws is logged and does not stop the others —
 * a failed flush is a lost buffer, not a reason to skip the remaining flushes.
 */
export async function runDrains(timeoutMs: number): Promise<void> {
    const results = await Promise.allSettled(
        services.map((service) => service.drain(timeoutMs).finally(() => service.stop())),
    );

    results.forEach((result, index) => {
        if (result.status === "rejected") {
            console.error(`Error while draining ${services[index].name} during shutdown`, result.reason);
        }
    });
}

/** Test seam: the registry is process-global, so suites have to be able to reset it. */
export function clearDrainableServices(): void {
    services.length = 0;
}
