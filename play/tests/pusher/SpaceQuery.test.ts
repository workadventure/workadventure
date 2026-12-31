import { expect, it, vi } from "vitest";
import { mock } from "vitest-mock-extended";
import type { Space } from "../../src/pusher/models/Space";
import type { BackSpaceConnection } from "../../src/pusher/models/Websocket/SocketData";
import { Query } from "../../src/pusher/models/SpaceQuery";

it("discards a late answer after cancellation without losing the next query", async () => {
    const space = mock<Space>({ forwarder: mock<Space["forwarder"]>() });
    space.spaceStreamToBackPromise = Promise.resolve(mock<BackSpaceConnection>({ closed: false }));
    const queries = new Query(space);
    const message = { $case: "spaceStateQuery", spaceStateQuery: { spaceUserId: "user", query: undefined } } as const;
    const controller = new AbortController();
    const first = queries.send(message, { signal: controller.signal });
    const second = queries.send(message);
    await Promise.resolve();
    controller.abort();
    await expect(first).rejects.toThrow();

    const answer = { $case: "spaceStateAnswer", spaceStateAnswer: {} } as const;
    const log = vi.spyOn(console, "error").mockImplementation(() => undefined);
    try {
        queries.receiveAnswer(0, answer);
        expect(log).toHaveBeenCalledOnce();
        queries.receiveAnswer(1, answer);
        await expect(second).resolves.toEqual(answer);
    } finally {
        log.mockRestore();
    }
});
