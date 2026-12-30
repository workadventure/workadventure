import type { ServerUnaryCall } from "@grpc/grpc-js";
import { WamFile } from "@workadventure/map-editor";
import type { WAMFileFormat } from "@workadventure/map-editor";
import type {
    EditMapCommandMessage,
    EditMapCommandWithKeyMessage,
    UpdateMapToNewestWithKeyMessage,
} from "@workadventure/messages";
import { UploadedFileKind } from "@workadventure/messages";
import type { Empty } from "@workadventure/messages/src/ts-proto-generated/google/protobuf/empty";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Hoisted above the imports below: EnvironmentVariable exits the process when these are missing.
vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
});

import { entitiesManager } from "../EntitiesManager";
import { fileSystem } from "../fileSystem";
import { FileModule } from "../Modules/FileModule";
import { hookManager } from "../Modules/HookManager";
import { mapPathUsingUrl } from "../Services/PathMapper";
import { mapsManager } from "../MapsManager";
import { mapStorageServer } from "../MapStorageServer";

const ZONE_TAG = "zone-editor";
const prefabRef = { id: "chair", collectionName: "basic" };

// A zone (0,0)-(320,320) writable by ZONE_TAG, one entity inside it and one outside.
function makeWam(): WAMFileFormat {
    return {
        version: "1.0.0",
        mapUrl: "http://play.test/map.tmj",
        entityCollections: [],
        areas: [
            {
                id: "zone",
                name: "zone",
                x: 0,
                y: 0,
                width: 320,
                height: 320,
                visible: true,
                properties: [
                    { id: "rights", type: "restrictedRightsPropertyData", writeTags: [ZONE_TAG], readTags: [] },
                ],
            },
        ],
        entities: {
            inside: { x: 32, y: 32, prefabRef, properties: [] },
            outside: { x: 640, y: 640, prefabRef, properties: [] },
        },
    };
}

type EditMapMessage = NonNullable<NonNullable<EditMapCommandMessage["editMapMessage"]>["message"]>;

const VISITOR = { userCanEdit: false, connectedUserTags: [] as string[] };
const ZONE_EDITOR = { userCanEdit: false, connectedUserTags: [ZONE_TAG] };

let wamFile: WamFile;
let addCommandToQueue: ReturnType<typeof vi.spyOn>;
let entitiesExecute: ReturnType<typeof vi.spyOn>;

function send(user: typeof VISITOR, message: EditMapMessage): Promise<EditMapCommandMessage> {
    const request: EditMapCommandWithKeyMessage = {
        mapKey: "http://play.test/map.wam",
        editMapCommandMessage: { id: "command-1", editMapMessage: { message } },
        userUUID: "user-uuid",
        ...user,
    };
    return new Promise((resolve, reject) => {
        mapStorageServer.handleEditMapCommandWithKeyMessage(
            { request } as ServerUnaryCall<EditMapCommandWithKeyMessage, Empty>,
            (error, response) => (response ? resolve(response) : reject(new Error(JSON.stringify(error)))),
        );
    });
}

async function expectRefused(user: typeof VISITOR, message: EditMapMessage): Promise<void> {
    const wamBefore = structuredClone(wamFile.getWam());
    const response = await send(user, message);
    expect(response.editMapMessage?.message?.$case).toBe("errorCommandMessage");
    const errorMessage = response.editMapMessage?.message;
    expect(errorMessage?.$case === "errorCommandMessage" && errorMessage.errorCommandMessage.reason).toMatch(
        /is not allowed/,
    );
    expect(wamFile.getWam()).toEqual(wamBefore);
    expect(addCommandToQueue).not.toHaveBeenCalled();
    expect(entitiesExecute).not.toHaveBeenCalled();
}

async function expectAccepted(user: typeof VISITOR, message: EditMapMessage): Promise<void> {
    const response = await send(user, message);
    expect(response.editMapMessage?.message?.$case).toBe(message.$case);
    expect(addCommandToQueue).toHaveBeenCalledOnce();
}

function createEntity(x: number, y: number, width = 32, height = 32): EditMapMessage {
    return {
        $case: "createEntityMessage",
        createEntityMessage: {
            id: "new",
            x,
            y,
            width,
            height,
            prefabId: "chair",
            collectionName: "basic",
            properties: [],
        },
    };
}

function modifyEntity(id: string, x: number, y: number, width = 32, height = 32): EditMapMessage {
    return { $case: "modifyEntityMessage", modifyEntityMessage: { id, x, y, width, height, properties: [] } };
}

function deleteEntity(id: string): EditMapMessage {
    return { $case: "deleteEntityMessage", deleteEntityMessage: { id } };
}

const uploadFile: EditMapMessage = {
    $case: "uploadFileMessage",
    uploadFileMessage: {
        id: "file",
        name: "doc.pdf",
        propertyId: "prop",
        kind: UploadedFileKind.Document,
        file: new Uint8Array([1]),
    },
};

const uploadEntity: EditMapMessage = {
    $case: "uploadEntityMessage",
    uploadEntityMessage: {
        id: "custom",
        name: "custom",
        tags: [],
        imagePath: "custom.png",
        direction: 0,
        color: "",
        file: new Uint8Array([1]),
    },
};

describe("MapStorageServer entity edit permissions", () => {
    new FileModule().init(hookManager);
    const document = {
        id: "copy",
        type: "openFile",
        name: "agenda.pdf",
        link: "https://play.test/private/files/agenda-original.pdf",
        newTab: false,
        hideUrl: false,
    } as const;

    beforeEach(() => {
        wamFile = new WamFile(makeWam());
        vi.spyOn(mapsManager, "getOrLoadWamFile").mockImplementation(() => Promise.resolve(wamFile));
        // Run the command without the auto-save timers and the map cache of the real executeCommand.
        vi.spyOn(mapsManager, "executeCommand").mockImplementation(async (_key, _domain, command) => {
            await command.execute();
        });
        addCommandToQueue = vi.spyOn(mapsManager, "addCommandToQueue").mockImplementation(() => {});
        entitiesExecute = vi.spyOn(entitiesManager, "executeCommand").mockResolvedValue();
        vi.spyOn(console, "error").mockImplementation(() => {});
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    describe("invalid property batches", () => {
        const properties = [document, { id: "invalid", type: "unknownProperty" }];
        const bounds = { x: 32, y: 32, width: 32, height: 32, properties };
        const commands: EditMapMessage[] = [
            { $case: "createAreaMessage", createAreaMessage: { ...bounds, id: "new", name: "Library" } },
            { $case: "modifyAreaMessage", modifyAreaMessage: { ...bounds, id: "zone", modifyProperties: true } },
            {
                $case: "createEntityMessage",
                createEntityMessage: { ...bounds, id: "new", prefabId: "chair", collectionName: "basic" },
            },
            { $case: "modifyEntityMessage", modifyEntityMessage: { ...bounds, id: "inside", modifyProperties: true } },
        ];
        it.each(commands)("rejects $case before changing attachments or the map", async (command) => {
            const copy = vi.spyOn(fileSystem, "copy").mockResolvedValue();
            const remove = vi.spyOn(fileSystem, "deleteFiles").mockResolvedValue();
            const before = structuredClone(wamFile.getWam());

            const result = await send({ ...VISITOR, userCanEdit: true }, command);
            expect(copy).not.toHaveBeenCalled();
            expect(remove).not.toHaveBeenCalled();
            expect(result.editMapMessage?.message?.$case).toBe("errorCommandMessage");
            expect(wamFile.getWam()).toEqual(before);
            expect(addCommandToQueue).not.toHaveBeenCalled();
        });
    });

    it("does not copy attachments for duplicate area or entity IDs", async () => {
        const copy = vi.spyOn(fileSystem, "copy").mockResolvedValue();
        const bounds = { x: 32, y: 32, width: 32, height: 32, properties: [document] };
        const editor = { ...VISITOR, userCanEdit: true };
        const area = await send(editor, {
            $case: "createAreaMessage",
            createAreaMessage: { ...bounds, id: "zone", name: "Library" },
        });
        expect(area.editMapMessage?.message?.$case).toBe("errorCommandMessage");
        await expectAccepted(editor, {
            $case: "createEntityMessage",
            createEntityMessage: { ...bounds, id: "inside", prefabId: "chair", collectionName: "basic" },
        });
        expect(copy).not.toHaveBeenCalled();
        expect(wamFile.getWam().entities.inside.properties).toEqual([]);
    });

    describe("delete", () => {
        it("refuses a visitor deleting an entity", async () => {
            await expectRefused(VISITOR, deleteEntity("inside"));
        });

        it("refuses a zone editor deleting an entity outside their zone", async () => {
            await expectRefused(ZONE_EDITOR, deleteEntity("outside"));
        });

        it("lets a zone editor delete an entity inside their zone", async () => {
            await expectAccepted(ZONE_EDITOR, deleteEntity("inside"));
            expect(wamFile.getWam().entities.inside).toBeUndefined();
        });

        it("still dispatches the delete of an entity that no longer exists, so clients converge", async () => {
            await expectAccepted(VISITOR, deleteEntity("already-deleted"));
        });
    });

    describe("create", () => {
        it("refuses a zone editor creating an entity outside their zone", async () => {
            await expectRefused(ZONE_EDITOR, createEntity(640, 640));
        });

        it("refuses an entity outside the zone whose fake size puts its center inside", async () => {
            await expectRefused(ZONE_EDITOR, createEntity(-200, -200, 600, 600));
        });

        it("lets a zone editor create an entity inside their zone", async () => {
            await expectAccepted(ZONE_EDITOR, createEntity(64, 64));
            expect(wamFile.getWam().entities.new).toBeDefined();
        });
    });

    describe("modify", () => {
        it("refuses a zone editor moving an entity from outside into their zone", async () => {
            await expectRefused(ZONE_EDITOR, modifyEntity("outside", 64, 64));
        });

        it("refuses a zone editor moving an entity out of their zone", async () => {
            await expectRefused(ZONE_EDITOR, modifyEntity("inside", 640, 640));
        });

        it("keeps area attachments when moving the area without editing its properties", async () => {
            const remove = vi.spyOn(fileSystem, "deleteFiles").mockResolvedValue();
            const wam = makeWam();
            wam.areas[0].properties.push(document);
            wamFile = new WamFile(wam);
            await expectAccepted(
                { ...VISITOR, userCanEdit: true },
                {
                    $case: "modifyAreaMessage",
                    modifyAreaMessage: { id: "zone", x: 12, properties: [] },
                },
            );
            expect(remove).not.toHaveBeenCalled();
            expect(wamFile.getWam().areas[0].properties).toContainEqual(document);
        });

        it("keeps attachments when moving an entity", async () => {
            const remove = vi.spyOn(fileSystem, "deleteFiles").mockResolvedValue();
            wamFile.getWam().entities.inside.properties = [document];
            await expectAccepted(ZONE_EDITOR, modifyEntity("inside", 96, 96));
            expect(remove).not.toHaveBeenCalled();
            expect(wamFile.getWam().entities.inside.properties).toEqual([document]);
        });

        it("clears entity properties without deleting attachments before autosave", async () => {
            const remove = vi.spyOn(fileSystem, "deleteFiles").mockResolvedValue();
            wamFile.getWam().entities.inside.properties = [document];
            await expectAccepted(ZONE_EDITOR, {
                $case: "modifyEntityMessage",
                modifyEntityMessage: {
                    id: "inside",
                    x: 96,
                    y: 96,
                    width: 32,
                    height: 32,
                    properties: [],
                    modifyProperties: true,
                },
            });
            expect(remove).not.toHaveBeenCalled();
            expect(wamFile.getWam().entities.inside.properties).toEqual([]);
        });

        it("echoes and queues the copied attachment link stored on the entity", async () => {
            const copy = vi.spyOn(fileSystem, "copy").mockResolvedValue();
            const response = await send(ZONE_EDITOR, {
                $case: "modifyEntityMessage",
                modifyEntityMessage: {
                    id: "inside",
                    x: 32,
                    y: 32,
                    width: 32,
                    height: 32,
                    properties: [document],
                    modifyProperties: true,
                },
            });
            expect(copy).toHaveBeenCalledOnce();
            const stored = [{ ...document, link: "https://play.test/private/files/agenda-copy.pdf" }];
            expect(wamFile.getWam().entities.inside.properties).toEqual(stored);
            const echo = response.editMapMessage?.message;
            expect(echo?.$case === "modifyEntityMessage" && echo.modifyEntityMessage.properties).toEqual(stored);
            expect(addCommandToQueue).toHaveBeenCalledWith(expect.any(String), response);
        });

        it("lets a zone editor move an entity inside their zone", async () => {
            await expectAccepted(ZONE_EDITOR, modifyEntity("inside", 96, 96));
            expect(wamFile.getWam().entities.inside.x).toBe(96);
        });
    });

    describe("upload", () => {
        it("refuses a file upload from a user with no editor access", async () => {
            await expectRefused(VISITOR, uploadFile);
        });

        it("refuses a custom entity upload from a user with no editor access", async () => {
            await expectRefused(VISITOR, uploadEntity);
        });

        it("lets a zone editor upload a file", async () => {
            await expectAccepted(ZONE_EDITOR, uploadFile);
            expect(entitiesExecute).toHaveBeenCalledOnce();
        });
    });

    describe("files of others", () => {
        const link = (file: string) => `https://play.test/private/files/${file}`;
        const openFile = (id: string, name: string, url: string) => ({ ...document, id, name, link: url });
        const secret = openFile("secret", "minutes.pdf", link("minutes-secret.pdf"));
        const budget = openFile("budget", "board budget.pdf", link("board%20budget-budget.pdf"));
        const plans = openFile("vault", "plans.pdf", link("plans-vault.pdf"));
        const rules = openFile("shared", "rules.pdf", link("rules-shared.pdf"));
        const gong = { id: "gong", type: "playAudio", audioName: "gong.mp3", audioLink: "" } as const;
        let copy: ReturnType<typeof vi.spyOn>;

        const place = (...properties: unknown[]): EditMapMessage => ({
            $case: "createEntityMessage",
            createEntityMessage: {
                id: "new",
                x: 64,
                y: 64,
                width: 32,
                height: 32,
                prefabId: "chair",
                collectionName: "basic",
                properties,
            },
        });
        const attach = (...properties: unknown[]): EditMapMessage => ({
            $case: "modifyEntityMessage",
            modifyEntityMessage: {
                id: "inside",
                x: 32,
                y: 32,
                width: 32,
                height: 32,
                properties,
                modifyProperties: true,
            },
        });
        const upload = (name: string, propertyId: string, kind = UploadedFileKind.Document): EditMapMessage => ({
            $case: "uploadFileMessage",
            uploadFileMessage: { id: "file", name, propertyId, kind, file: new Uint8Array([1]) },
        });

        // The board room restricts its documents. Another map of the world has a document of its own and one of the
        // lobby's.
        beforeEach(() => {
            const wam = makeWam();
            const board = { ...wam.areas[0], x: 1000, properties: [] };
            const rights = {
                id: "board-rights",
                type: "restrictedRightsPropertyData" as const,
                readTags: ["board"],
                writeTags: [],
            };
            wam.areas.push(
                { ...board, id: "board", properties: [secret, budget, gong, rights] },
                { ...board, id: "lobby", properties: [document, { ...rules, id: "rules" }] },
            );
            wam.entities.inside.properties = [openFile("mine", "notes.pdf", link("notes-mine.pdf"))];
            wam.entities.outside.properties = [openFile("theirs", "notes.pdf", link("notes-theirs.pdf"))];
            wamFile = new WamFile(wam);
            const annex = makeWam();
            annex.areas[0].properties = [plans, rules, openFile("web", "page.pdf", "https://play.test/page.pdf")];
            copy = vi.spyOn(fileSystem, "copy").mockResolvedValue();
            vi.spyOn(fileSystem, "exist").mockResolvedValue(true);
            vi.spyOn(fileSystem, "listFiles").mockResolvedValue(["annex.wam", "broken.wam", "map.wam"]);
            vi.spyOn(fileSystem, "readFileAsString").mockImplementation((key) =>
                Promise.resolve(key === "annex.wam" ? JSON.stringify(annex) : "{"),
            );
        });

        it.each([
            ["a copy of a restricted document", place(openFile("new", "minutes.pdf", secret.link))],
            ["a restricted document on an existing entity", attach(openFile("new", "minutes.pdf", secret.link))],
            ["a changed link", attach(openFile("mine", "notes.pdf", secret.link))],
            [
                "a restricted document whose link spells a space as a plus",
                place({ ...budget, link: link("board+budget-budget.pdf") }),
            ],
            [
                "a restricted document under another name, its space spelled as a plus",
                attach(openFile("new", "x.pdf", link("board+budget-budget.pdf"))),
            ],
            ["a copy of another map's document", place(openFile("new", "plans.pdf", plans.link))],
            ["another map's document under the same property", place(plans)],
            ["another map's document under another name", place(openFile("new", "holiday.pdf", plans.link))],
            ["a copy over another file", place(openFile("secret", "minutes.pdf", link("minutes-own.pdf")))],
        ])("refuses %s", async (_name, message) => {
            await expectRefused(ZONE_EDITOR, message);
            expect(copy).not.toHaveBeenCalled();
        });

        // Only the link of a document opens its file.
        describe.each([
            ["names their properties", { ...secret, link: "" }, { ...plans, link: "" }],
            [
                "plays them as sounds",
                { id: "secret", type: "playAudio", audioName: "", audioLink: secret.link } as const,
                { id: "vault", type: "playAudio", audioName: "", audioLink: plans.link } as const,
            ],
        ])("when an entity %s", (_alias, minutes, vault) => {
            it.each([
                [
                    "a copy of a restricted document",
                    attach(minutes, vault, openFile("new", "minutes.pdf", secret.link)),
                ],
                ["another map's document under the same property", attach(minutes, plans)],
                ["another map's document on a new entity", place(openFile("new", "holiday.pdf", plans.link))],
            ])("refuses %s", async (_name, message) => {
                await expectAccepted(ZONE_EDITOR, attach(minutes, vault));
                vi.clearAllMocks();
                await expectRefused(ZONE_EDITOR, message);
                expect(copy).not.toHaveBeenCalled();
            });
        });

        it.each([
            ["an area's document", upload("minutes.pdf", "secret")],
            ["a readable area's document", upload("agenda.pdf", "copy")],
            ["an area's sound", upload("gong.mp3", "gong", UploadedFileKind.Sound)],
            ["the document of an entity outside the zone", upload("notes.pdf", "theirs")],
            ["another map's document", upload("plans.pdf", "vault")],
        ])("refuses to replace %s", async (_name, message) => {
            await expectRefused(ZONE_EDITOR, message);
        });

        it("does not hand over a file to an entity that names its property", async () => {
            wamFile.getWam().entities.inside.properties = [
                { ...secret, link: "" },
                { ...plans, link: "" },
            ];
            await expectRefused(ZONE_EDITOR, upload("minutes.pdf", "secret"));
            await expectRefused(ZONE_EDITOR, upload("plans.pdf", "vault"));
        });

        it("reads each other map once for the sources and destinations of multiple copies", async () => {
            await expectAccepted(
                ZONE_EDITOR,
                place(
                    openFile("first", "draft.pdf", link("draft-source.pdf")),
                    openFile("second", "notes.pdf", link("notes-source.pdf")),
                ),
            );
            expect(copy).toHaveBeenCalledTimes(2);
            expect(fileSystem.listFiles).toHaveBeenCalledOnce();
            const reads = vi.mocked(fileSystem.readFileAsString).mock.calls.map(([key]) => key);
            expect(reads.sort()).toEqual(["annex.wam", "broken.wam"]);
        });

        it("checks later destinations and reads the world again on the next command", async () => {
            const command = place(
                openFile("first", "draft.pdf", link("draft-source.pdf")),
                openFile("vault", "plans.pdf", link("plans-source.pdf")),
            );
            await expectRefused(ZONE_EDITOR, command);
            expect(copy).not.toHaveBeenCalled();
            expect(fileSystem.listFiles).toHaveBeenCalledOnce();

            vi.mocked(fileSystem.readFileAsString).mockResolvedValue(JSON.stringify(makeWam()));
            await expectAccepted(ZONE_EDITOR, command);
            expect(fileSystem.listFiles).toHaveBeenCalledTimes(2);
        });

        it("copies the documents that the editor may read", async () => {
            vi.mocked(fileSystem.exist).mockImplementation((key) => Promise.resolve(!key.includes("-new")));
            await expectAccepted(
                ZONE_EDITOR,
                place(
                    openFile("new", "agenda.pdf", document.link),
                    openFile("new-2", "notes.pdf", link("notes-theirs.pdf")),
                    openFile("new-3", "rules.pdf", rules.link),
                ),
            );
            expect(vi.mocked(fileSystem.copy).mock.calls).toEqual([
                ["private/files/agenda-original.pdf", "private/files/agenda-new.pdf"],
                ["private/files/notes-theirs.pdf", "private/files/notes-new-2.pdf"],
                ["private/files/rules-shared.pdf", "private/files/rules-new-3.pdf"],
            ]);
        });

        it.each([
            ["their own document", upload("notes.pdf", "mine")],
            ["a document that no map uses", upload("draft.pdf", "draft")],
        ])("lets a zone editor replace %s", async (_name, message) => {
            await expectAccepted(ZONE_EDITOR, message);
            expect(entitiesExecute).toHaveBeenCalledOnce();
        });

        it("attaches a new upload, a public file and the documents already there", async () => {
            const properties = [
                openFile("mine", "notes.pdf", link("notes-mine.pdf")),
                openFile("cv", "cv.pdf", link("cv-cv.pdf")),
                openFile("web", "page.pdf", "https://play.test/page.pdf"),
            ];
            await expectAccepted(ZONE_EDITOR, attach(...properties));
            expect(wamFile.getWam().entities.inside.properties).toEqual(properties);
        });

        it.each([
            ["attach", place(openFile("new", "minutes.pdf", secret.link))],
            ["replace", upload("minutes.pdf", "secret")],
        ])("lets a map editor %s every file", async (_name, message) => {
            await expectAccepted({ ...VISITOR, userCanEdit: true }, message);
        });
    });
});

describe("MapStorageServer chat rooms of areas", () => {
    const EDITOR = { ...VISITOR, userCanEdit: true };
    const bounds = { x: 0, y: 0, width: 32, height: 32, name: "Lobby" };
    const chat = (id: string, matrixRoomId?: string, resourceUrl?: string) => ({
        id,
        type: "matrixRoomPropertyData" as const,
        shouldOpenAutomatically: false,
        displayName: "Lobby",
        ...(matrixRoomId && { serverData: { matrixRoomId } }),
        ...(resourceUrl && { resourceUrl }),
    });
    const stored = (id: string) => wamFile.getGameMapAreas().getArea(id)?.properties;
    const echoed = (response: EditMapCommandMessage) => {
        const message = response.editMapMessage?.message;
        if (message?.$case === "createAreaMessage") return message.createAreaMessage;
        if (message?.$case === "modifyAreaMessage") return message.modifyAreaMessage;
        throw new Error(`Unexpected answer ${message?.$case}`);
    };
    const modify = (id: string, properties: unknown[]) =>
        send(EDITOR, {
            $case: "modifyAreaMessage",
            modifyAreaMessage: { ...bounds, id, properties, modifyProperties: true },
        }).then(echoed);

    beforeEach(() => {
        const wam = makeWam();
        wam.areas.push(
            { ...bounds, id: "lounge", visible: true, properties: [chat("c0", "!lounge:d")] },
            {
                ...bounds,
                id: "hooked",
                visible: true,
                properties: [chat("c1", "!hooked:d", "http://play.test/roomArea")],
            },
        );
        wamFile = new WamFile(wam);
        vi.spyOn(mapsManager, "getOrLoadWamFile").mockImplementation(() => Promise.resolve(wamFile));
        vi.spyOn(mapsManager, "executeCommand").mockImplementation(async (_key, _domain, command) => {
            await command.execute();
        });
        vi.spyOn(mapsManager, "addCommandToQueue").mockImplementation(() => {});
        vi.spyOn(console, "error").mockImplementation(() => {});
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("creates an area without the room that the client submits", async () => {
        const answer = echoed(
            await send(EDITOR, {
                $case: "createAreaMessage",
                createAreaMessage: { ...bounds, id: "new", properties: [chat("n0", "!typed:d")] },
            }),
        );
        expect(stored("new")).toEqual([chat("n0")]);
        expect(answer).toMatchObject({ properties: [chat("n0")], modifyServerData: true });
    });

    it("keeps the assigned room of a property and applies the rest of the edit", async () => {
        const answer = await modify("lounge", [{ ...chat("c0", "!typed:d"), displayName: "Hall" }]);
        const expected = [{ ...chat("c0", "!lounge:d"), displayName: "Hall" }];
        expect(stored("lounge")).toEqual(expected);
        expect(answer).toMatchObject({ properties: expected, modifyServerData: true });
    });

    it("leaves an ordinary edit of a chat area alone", async () => {
        const properties = [{ ...chat("c0", "!lounge:d"), displayName: "Hall" }];
        expect(await modify("lounge", properties)).toMatchObject({ properties, modifyServerData: false });
        expect(stored("lounge")).toEqual(properties);
    });

    it("keeps the assigned room when the editor does not send one", async () => {
        await modify("lounge", [chat("c0")]);
        expect(stored("lounge")).toEqual([chat("c0", "!lounge:d")]);
    });

    it.each([
        ["is new to the area", "zone", chat("c2", "!typed:d"), chat("c2")],
        ["leaves its resource", "hooked", chat("c1", "!hooked:d"), chat("c1")],
    ])("drops the submitted room when the property %s", async (_case, area, submitted, expected) => {
        await modify(area, [submitted]);
        expect(stored(area)).toEqual([expected]);
    });

    it("does not take a room from a property of another type", async () => {
        await modify("zone", [{ id: "s", type: "silent", serverData: { matrixRoomId: "!typed:d" } }]);
        await modify("zone", [chat("s", "!typed:d")]);
        expect(stored("zone")).toEqual([chat("s")]);
    });
});

it("replays intervening edits for a client holding the pre-redo cursor", async () => {
    vi.useFakeTimers();
    const mapKey = "http://play.test/redo.wam";
    const key = mapPathUsingUrl(new URL(mapKey));
    const replay = (commandId: string) =>
        new Promise<string[]>((resolve, reject) => {
            const request = { mapKey, updateMapToNewestMessage: { commandId } };
            mapStorageServer.handleUpdateMapToNewestMessage(
                { request } as ServerUnaryCall<UpdateMapToNewestWithKeyMessage, Empty>,
                (error, response) => {
                    if (response) resolve(response.editMapCommands.map((command) => command.id));
                    else reject(new Error(JSON.stringify(error)));
                },
            );
        });
    try {
        vi.spyOn(fileSystem, "readFileAsString").mockResolvedValue(JSON.stringify(makeWam()));
        const wam = await mapsManager.loadWAMToMemory(key);
        const add = (id: string, message: EditMapMessage) =>
            mapsManager.addCommandToQueue(key, { id, editMapMessage: { message } });
        add("original", createEntity(32, 32));
        expect(wam.getLastCommandId()).toBe("original");
        add("undo", deleteEntity("new"));
        add("remote", modifyEntity("inside", 64, 64));
        add("redo", createEntity(32, 32));
        expect(wam.getLastCommandId()).toBe("redo");
        await expect(replay("original")).resolves.toEqual(["undo", "remote", "redo"]);
        await expect(replay("redo")).resolves.toEqual([]);
    } finally {
        mapsManager.clearAfterUpload(key);
        vi.clearAllTimers();
        vi.useRealTimers();
        vi.restoreAllMocks();
    }
});
