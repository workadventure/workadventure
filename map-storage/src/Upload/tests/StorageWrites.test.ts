import { EventEmitter, once } from "node:events";
import { setImmediate } from "node:timers/promises";
import { expect, it, vi } from "vitest";
import { finishWrites, StorageWrites } from "../StorageWrites";

it("keeps a queued parent ahead of later siblings while unrelated folders proceed", async () => {
    const writes = new StorageWrites();
    const events = new EventEmitter();
    const order: string[] = [];
    const record = (name: string) => () => {
        order.push(name);
        return Promise.resolve();
    };
    const first = writes.run("a/office/floor.wam", async () => {
        await once(events, "release");
        order.push("first");
    });
    const parent = writes.run("/a//office/./", record("parent"));
    const sibling = writes.run("a/office/other.wam", record("sibling"));
    await writes.run("a/office-2", record("other"));
    await writes.run("b/office", record("tenant"));
    expect(order).toEqual(["other", "tenant"]);
    events.emit("release");
    await Promise.all([first, parent, sibling]);
    expect(order).toEqual(["other", "tenant", "first", "parent", "sibling"]);
});

it("drains unfinished entries after a ZIP failure before releasing the root", async () => {
    const writes = new StorageWrites();
    const events = new EventEmitter();
    const next = vi.fn().mockResolvedValue(undefined);
    const failed = writes.run("", () =>
        finishWrites([Promise.reject(new Error("write failed")), once(events, "release").then(() => undefined)]),
    );
    const rejection = expect(failed).rejects.toThrow("write failed");
    const later = writes.run("office/floor.wam", next);
    await setImmediate();
    expect(next).not.toHaveBeenCalled();
    events.emit("release");
    await Promise.all([rejection, later]);
    expect(next).toHaveBeenCalledOnce();
});

it("reserves both trees during a relocation", async () => {
    const writes = new StorageWrites();
    const events = new EventEmitter();
    const release = once(events, "release");
    const move = writes.run(["a", "b"], async () => {
        await release;
    });
    const write = vi.fn().mockResolvedValue(undefined);
    const source = writes.run("a/floor.wam", write);
    const target = writes.run("b/", write);
    await writes.run("ab", () => Promise.resolve());
    expect(write).not.toHaveBeenCalled();
    events.emit("release");
    await Promise.all([move, source, target]);
    expect(write).toHaveBeenCalledTimes(2);
});
