import type { WAMFileFormat } from "@workadventure/map-editor";
import { mapFetcher } from "@workadventure/map-editor/src/MapFetcher";
import type { EditMapCommandMessage } from "@workadventure/messages";
import type { OpensChatRoomQuery } from "@workadventure/messages/src/ts-proto-generated/services";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as environment from "../src/Enum/EnvironmentVariable";

/** The edits that map storage applied and has not saved yet. */
const unsaved = vi.hoisted(() => ({ commands: [] as EditMapCommandMessage[] }));
vi.mock("../src/Services/MapStorageClient", () => ({
    getMapStorageClient: () => ({
        handleUpdateMapToNewestMessage: (
            _request: unknown,
            _metadata: unknown,
            _options: unknown,
            reply: (error: null, answer: { editMapCommands: EditMapCommandMessage[] }) => void,
        ) => reply(null, { editMapCommands: unsaved.commands }),
    }),
}));

import { roomManager } from "../src/RoomManager";
import { socketManager } from "../src/Services/SocketManager";

const MAP = "https://play.test/~/here.wam";

type Area = WAMFileFormat["areas"][number];
const rights = (readTags: string[], writeTags: string[]): Area["properties"][number] => ({
    id: "rights",
    type: "restrictedRightsPropertyData",
    readTags,
    writeTags,
});
const area = (id: string, matrixRoomId: string, ...others: Area["properties"]): Area => ({
    id,
    name: id,
    x: 0,
    y: 0,
    width: 32,
    height: 32,
    visible: true,
    properties: [
        ...others,
        {
            id: "chat",
            type: "matrixRoomPropertyData",
            shouldOpenAutomatically: false,
            displayName: "",
            serverData: { matrixRoomId },
        },
    ],
});
const wam = (...areas: Area[]): WAMFileFormat => ({
    version: "1",
    mapUrl: "map.tmj",
    entities: {},
    areas,
    entityCollections: [],
    settings: {},
});

const creation = ({ id, name, x, y, width, height, properties }: Area): EditMapCommandMessage => ({
    id: "create-" + id,
    editMapMessage: {
        message: {
            $case: "createAreaMessage",
            createAreaMessage: { id, name, x, y, width, height, properties },
        },
    },
});

function opens(chatRoomId: string, tags: string[] = [], canEdit = false, roomUrl = MAP): Promise<boolean> {
    const request: OpensChatRoomQuery = { roomUrl, chatRoomId, tags, canEdit };
    return new Promise((resolve, reject) => {
        roomManager.opensChatRoom({ request } as Parameters<typeof roomManager.opensChatRoom>[0], (error, answer) =>
            answer
                ? resolve(answer.opens)
                : reject(new Error(error && "message" in error ? error.message : "No answer")),
        );
    });
}

describe("Chat rooms opened by the areas of a map", () => {
    const fetchWam = vi.spyOn(mapFetcher, "fetchWamFile");

    beforeEach(async () => {
        vi.spyOn(environment, "PUBLIC_MAP_STORAGE_URL", "get").mockReturnValue("https://storage.test/");
        fetchWam.mockResolvedValue(
            wam(
                area("open", "!open:d"),
                area("untagged", "!untagged:d", rights([], [])),
                area("readers", "!staff:d", rights(["staff"], ["boss"])),
                area("vault", "!shared:d", rights(["staff"], [])),
                area("lobby", "!shared:d"),
            ),
        );
        await socketManager.getOrCreateRoom(MAP);
    });

    afterEach(() => {
        unsaved.commands = [];
        socketManager.forceRemoveRoom(MAP);
    });

    it("follows the area access rule of the map", async () => {
        const everyone = ["!open:d", "!untagged:d", "!shared:d"].map((room) => opens(room));
        expect(await Promise.all(everyone)).toEqual([true, true, true]);
        expect(await opens("!staff:d", ["visitor"])).toBe(false);
        expect(await opens("!staff:d", ["staff"])).toBe(true);
        expect(await opens("!staff:d", ["boss"])).toBe(true);
        expect(await opens("!staff:d", [], true)).toBe(true);
    });

    it("opens no room that the map does not hold, even to its editors", async () => {
        expect(await opens("!elsewhere:d", ["admin", "staff"], true)).toBe(false);
        expect(await opens("", [], true)).toBe(false);
        expect(await opens("!open:d", [], true, "https://play.test/~/empty.wam")).toBe(false);
    });

    it("finds a chat room stored after the room copied its map", async () => {
        fetchWam.mockResolvedValue(wam(area("new", "!new:d", rights(["staff"], []))));
        expect(await opens("!new:d", ["staff"])).toBe(true);
        expect(await opens("!new:d")).toBe(false);
    });

    it("counts the edits of this room and those that map storage has not saved yet", async () => {
        const room = await socketManager.getOrCreateRoom(MAP);
        await room.getWamManager()?.applyCommand(creation(area("edited", "!edited:d")));
        expect(await opens("!edited:d")).toBe(true);
        // The editor reloaded the page: the room started again from the stored map. One edit was saved meanwhile.
        unsaved.commands = [creation(area("open", "!open:d")), creation(area("unsaved", "!unsaved:d"))];
        expect(await opens("!unsaved:d")).toBe(true);
    });

    it("follows a map uploaded while players are inside", async () => {
        const room = await socketManager.getOrCreateRoom(MAP);
        fetchWam.mockResolvedValue(wam(area("open", "!open:d", rights(["staff"], []))));
        expect(await opens("!open:d")).toBe(true);
        room.markWamReplaced();
        expect(await opens("!open:d")).toBe(false);
        expect(await opens("!open:d", ["staff"])).toBe(true);
        expect(await opens("!untagged:d")).toBe(false);
    });

    it("reports a map it cannot read instead of refusing the player", async () => {
        fetchWam.mockRejectedValue(new Error("storage down"));
        await expect(opens("!new:d")).rejects.toThrow("storage down");
        expect(await opens("!open:d")).toBe(true);
    });
});
