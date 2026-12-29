import { register } from "prom-client";
import { expect, it } from "vitest";
import { mock } from "vitest-mock-extended";
import type { Space } from "../src/Model/Space";
import { clientEventsEmitter } from "../src/Services/ClientEventsEmitter";
import "../src/Services/GaugeManager";

async function counts(world: string) {
    return Promise.all(
        ["publishers_per_space", "watchers_per_world"].map(async (name) => {
            const metric = await register.getSingleMetric(`workadventure_nb_${name}`)?.get();
            return metric?.values.find(({ labels }) => labels.world === world)?.value;
        }),
    );
}

it("sums sibling spaces and releases only the inactive world's labels", async () => {
    const first = mock<Space>({ name: "first", world: "shared", nbPublishers: 1, nbWatchers: 2 });
    const second = mock<Space>({ name: "second", world: "shared", nbPublishers: 2, nbWatchers: 3 });
    const other = mock<Space>({ name: "other", world: "isolated", nbPublishers: 1, nbWatchers: 9 });
    const { newSpaceSubject, spaceUpdatedSubject, deleteSpaceSubject } = clientEventsEmitter;
    for (const space of [first, second, other]) {
        newSpaceSubject.next(space);
        spaceUpdatedSubject.next(space);
    }
    spaceUpdatedSubject.next(second);
    expect(await counts("shared")).toEqual([3, 5]);
    deleteSpaceSubject.next(first);
    expect(await counts("shared")).toEqual([2, 3]);
    Object.assign(second, { nbPublishers: 0, nbWatchers: 0 });
    spaceUpdatedSubject.next(second);
    expect(await counts("shared")).toEqual([undefined, undefined]);
    expect(await counts("isolated")).toEqual([1, 9]);
    deleteSpaceSubject.next(second);
    deleteSpaceSubject.next(other);
    expect(await counts("isolated")).toEqual([undefined, undefined]);
});
