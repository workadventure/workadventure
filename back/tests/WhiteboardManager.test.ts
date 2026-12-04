import { Subject } from "rxjs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WAMFileFormat } from "@workadventure/map-editor";
import type { SubMessage, WhiteboardStorageKey } from "@workadventure/messages";
import type { User } from "../src/Model/User";
import {
    WhiteboardManager,
    WHITEBOARD_EVICT_DELAY_MS,
    WHITEBOARD_SAVE_DELAY_MS,
} from "../src/Model/Whiteboard/WhiteboardManager";
import type { WhiteboardPersistence } from "../src/Model/Whiteboard/WhiteboardPersistence";
import type { WhiteboardElement } from "../src/Model/Whiteboard/WhiteboardScene";

const rect = (id: string, version = 1): WhiteboardElement => ({
    id,
    type: "rectangle",
    index: "a0",
    version,
    versionNonce: 1,
});

function makeRoom(ephemeral = false) {
    const wam = {
        version: "1.0.0",
        mapUrl: "map.tmj",
        entities: {},
        areas: [
            {
                id: "area",
                name: "Atelier",
                x: 0,
                y: 0,
                width: 10,
                height: 10,
                visible: true,
                properties: [{ id: "board", type: "whiteboard", ephemeral }],
            },
        ],
    } as unknown as WAMFileFormat;
    return {
        wamUrl: "http://map-storage/maps/office.wam",
        getWam: () => wam,
        userLeaveStream: new Subject<User>(),
        destroyRoomStream: new Subject<void>(),
    };
}

function makeUser(id: number): User & { received: SubMessage[] } {
    const received: SubMessage[] = [];
    return {
        id,
        uuid: `user-${id}`,
        name: `User ${id}`,
        tags: [],
        canEdit: false,
        disconnected: false,
        received,
        emitInBatch: (message: SubMessage) => received.push(message),
    } as unknown as User & { received: SubMessage[] };
}

const join = { areaId: "area", propertyId: "board", message: { $case: "join" as const, join: {} } };
const leave = { areaId: "area", propertyId: "board", message: { $case: "leave" as const, leave: {} } };
const draw = (elements: WhiteboardElement[]) => ({
    areaId: "area",
    propertyId: "board",
    message: { $case: "elements" as const, elements: { elementsJson: JSON.stringify(elements) } },
});

function sceneOf(user: { received: SubMessage[] }): unknown[] {
    const scene = user.received
        .map((m) =>
            m.message?.$case === "whiteboardServerMessage" ? m.message.whiteboardServerMessage.message : undefined,
        )
        .find((m) => m?.$case === "scene");
    return scene?.$case === "scene" ? (JSON.parse(scene.scene.elementsJson) as unknown[]) : [];
}

describe("WhiteboardManager persistence", () => {
    let stored: Map<string, WhiteboardElement[]>;
    let persistence: WhiteboardPersistence & { saves: number; prunes: boolean[]; deletedFiles: number };

    beforeEach(() => {
        vi.useFakeTimers();
        stored = new Map([["area/board", [rect("from-storage")]]]);
        const counting = { saves: 0, prunes: [] as boolean[], deletedFiles: 0 };
        persistence = Object.assign(counting, {
            load: (key: WhiteboardStorageKey) => Promise.resolve(stored.get(`${key.areaId}/${key.propertyId}`) ?? []),
            save: (key: WhiteboardStorageKey, elements: WhiteboardElement[], pruneFiles: boolean) => {
                counting.saves++;
                counting.prunes.push(pruneFiles);
                stored.set(`${key.areaId}/${key.propertyId}`, elements);
                return Promise.resolve();
            },
            deleteFiles: () => {
                counting.deletedFiles++;
                return Promise.resolve();
            },
        });
    });
    afterEach(() => vi.useRealTimers());

    it("loads the stored board on the first join and saves it when the last person leaves", async () => {
        const manager = new WhiteboardManager(makeRoom(), persistence);
        const alice = makeUser(1);
        await manager.handleMessage(alice, join);
        expect(sceneOf(alice)).toEqual([rect("from-storage")]);

        await manager.handleMessage(alice, draw([rect("new")]));
        expect(persistence.saves).toBe(0);
        await manager.handleMessage(alice, leave);
        await vi.runOnlyPendingTimersAsync();
        expect(stored.get("area/board")?.map((element) => element.id)).toEqual(["from-storage", "new"]);
    });

    it("never writes an ephemeral board and forgets it once empty", async () => {
        const manager = new WhiteboardManager(makeRoom(true), persistence);
        const alice = makeUser(1);
        await manager.handleMessage(alice, join);
        expect(sceneOf(alice)).toEqual([]);
        await manager.handleMessage(alice, draw([rect("scribble")]));
        await manager.handleMessage(alice, leave);
        await vi.advanceTimersByTimeAsync(WHITEBOARD_EVICT_DELAY_MS + 1);
        expect(persistence.saves).toBe(0);
        // Its images were stored for the others to fetch: they go with it.
        expect(persistence.deletedFiles).toBe(1);

        const bob = makeUser(2);
        await manager.handleMessage(bob, join);
        expect(sceneOf(bob)).toEqual([]);
    });

    it("keeps what was drawn when the map editor makes an ephemeral board persistent", async () => {
        const room = makeRoom(true);
        const manager = new WhiteboardManager(room, persistence);
        const alice = makeUser(1);
        await manager.handleMessage(alice, join);
        await manager.handleMessage(alice, draw([rect("scribble")]));
        await vi.advanceTimersByTimeAsync(WHITEBOARD_SAVE_DELAY_MS + 1);
        const property = room.getWam().areas[0].properties[0] as { ephemeral: boolean };
        property.ephemeral = false;
        await manager.handleMessage(alice, leave);
        await vi.advanceTimersByTimeAsync(WHITEBOARD_EVICT_DELAY_MS + 1);
        expect(stored.get("area/board")?.map((element) => element.id)).toEqual(["scribble"]);
        expect(persistence.deletedFiles).toBe(0);
    });

    it("does not let in someone who left while the board was loading", async () => {
        let release: () => void = () => undefined;
        persistence.load = () =>
            new Promise((resolve) => {
                release = () => resolve([]);
            });
        const manager = new WhiteboardManager(makeRoom(), persistence);
        const alice = makeUser(1);
        const joining = manager.handleMessage(alice, join);
        await manager.handleMessage(alice, leave);
        release();
        await joining;
        expect(alice.received).toHaveLength(0);

        const bob = makeUser(2);
        await manager.handleMessage(bob, join);
        const participants = bob.received
            .map((m) =>
                m.message?.$case === "whiteboardServerMessage" ? m.message.whiteboardServerMessage.message : undefined,
            )
            .find((m) => m?.$case === "participants");
        expect(
            participants?.$case === "participants" ? participants.participants.participants.map((p) => p.userId) : [],
        ).toEqual([2]);
    });

    it("does not start from an empty board when the stored one cannot be loaded", async () => {
        persistence.load = () => Promise.reject(new Error("map-storage down"));
        const manager = new WhiteboardManager(makeRoom(), persistence);
        const alice = makeUser(1);
        await manager.handleMessage(alice, join);
        expect(alice.received).toHaveLength(0);
        await manager.handleMessage(alice, draw([rect("lost")]));
        await vi.runOnlyPendingTimersAsync();
        expect(persistence.saves).toBe(0);
    });

    it("drops unused images only once nobody is on the board", async () => {
        const manager = new WhiteboardManager(makeRoom(), persistence);
        const alice = makeUser(1);
        await manager.handleMessage(alice, join);
        await manager.handleMessage(alice, draw([rect("new")]));
        await vi.advanceTimersByTimeAsync(WHITEBOARD_SAVE_DELAY_MS + 1);
        await manager.handleMessage(alice, draw([rect("new", 2)]));
        await manager.handleMessage(alice, leave);
        await vi.runOnlyPendingTimersAsync();
        expect(persistence.prunes).toEqual([false, true]);
    });

    it("writes the saves of a board one after the other, the newest last", async () => {
        const writes: string[][] = [];
        let releaseFirst: () => void = () => undefined;
        persistence.save = (key, elements) => {
            writes.push(elements.map((element) => `${element.id}@${element.version}`));
            return writes.length === 1
                ? new Promise<void>((resolve) => {
                      releaseFirst = resolve;
                  })
                : Promise.resolve();
        };
        const manager = new WhiteboardManager(makeRoom(), persistence);
        const alice = makeUser(1);
        await manager.handleMessage(alice, join);
        await manager.handleMessage(alice, draw([rect("new")]));
        await vi.advanceTimersByTimeAsync(WHITEBOARD_SAVE_DELAY_MS + 1);
        // The first save hangs; a newer stroke and the leave ask for another one meanwhile.
        await manager.handleMessage(alice, draw([rect("new", 2)]));
        await manager.handleMessage(alice, leave);
        await vi.advanceTimersByTimeAsync(0);
        expect(writes).toHaveLength(1);
        releaseFirst();
        await vi.advanceTimersByTimeAsync(0);
        expect(writes.at(-1)).toContain("new@2");
    });
});
