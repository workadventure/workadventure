import type { ServerUnaryCall } from "@grpc/grpc-js";
import type { AreaData, EntityDataProperty, WAMFileFormat } from "@workadventure/map-editor";
import type { EditMapCommandMessage, EditMapCommandWithKeyMessage } from "@workadventure/messages";
import type { Empty } from "@workadventure/messages/src/ts-proto-generated/google/protobuf/empty";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

// Hoisted above the imports below: EnvironmentVariable exits the process when these are missing.
vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
});

import { fileSystem } from "../fileSystem";
import { mapsManager } from "../MapsManager";
import { mapStorageServer } from "../MapStorageServer";

type EditMapMessage = NonNullable<NonNullable<EditMapCommandMessage["editMapMessage"]>["message"]>;

const HOST = "http://play.test";
const document = (id: string, name: string, link = "") =>
    ({ id, type: "openFile", name, link, newTab: false, hideUrl: false }) as const;
const sound = (id: string, audioName: string, audioLink = "") =>
    ({ id, type: "playAudio", audioName, audioLink }) as const;

const area = (id: string, x: number, properties: AreaData["properties"]): AreaData => ({
    ...{ id, name: id, x, y: 0, width: 320, height: 320, visible: true, properties },
});
const map = (areas: AreaData[]): WAMFileFormat => ({
    ...{ version: "2.1.0", mapUrl: "./map.tmj", entityCollections: [], entities: {}, areas },
});

let disk: Map<string, string>;

beforeEach(() => {
    vi.useFakeTimers();
    const zone = area("zone", 0, [
        { id: "rights", type: "restrictedRightsPropertyData", writeTags: ["zone-editor"], readTags: [] },
    ]);
    const board = area("board", 1000, [
        document("secret", "minutes.pdf", `${HOST}/private/files/minutes-secret.pdf`),
        sound("gong", "gong.mp3", `${HOST}/assets/sounds/gong-gong.mp3`),
        { id: "readers", type: "restrictedRightsPropertyData", writeTags: [], readTags: ["board"] },
    ]);
    const annex = map([area("vault", 0, [document("vault", "plans.pdf", `${HOST}/private/files/plans-vault.pdf`)])]);
    disk = new Map([
        ["map.wam", JSON.stringify(map([zone, board]))],
        ["annex.wam", JSON.stringify(annex)],
        ["private/files/spare-own.pdf", "original"],
    ]);
    vi.spyOn(fileSystem, "exist").mockImplementation((file) => Promise.resolve(disk.has(file)));
    vi.spyOn(fileSystem, "readFileAsString").mockImplementation((file) => Promise.resolve(disk.get(file) ?? ""));
    vi.spyOn(fileSystem, "listFiles").mockImplementation(() =>
        Promise.resolve([...disk.keys()].filter((file) => file.endsWith(".wam"))),
    );
    vi.spyOn(fileSystem, "writeStringAsFile").mockImplementation((file, data) => {
        disk.set(file, data);
        return Promise.resolve();
    });
    vi.spyOn(fileSystem, "deleteFiles").mockImplementation((file) => {
        disk.delete(file);
        return Promise.resolve();
    });
});

afterEach(() => {
    mapsManager.clearAfterUpload("map.wam");
    vi.clearAllTimers();
    vi.useRealTimers();
    vi.restoreAllMocks();
});

async function edit(message: EditMapMessage): Promise<void> {
    const request: EditMapCommandWithKeyMessage = {
        mapKey: `${HOST}/map.wam`,
        editMapCommandMessage: { id: "command", editMapMessage: { message } },
        userUUID: "user-uuid",
        userCanEdit: false,
        connectedUserTags: ["zone-editor"],
    };
    const response = await new Promise<EditMapCommandMessage>((resolve, reject) => {
        mapStorageServer.handleEditMapCommandWithKeyMessage(
            { request } as ServerUnaryCall<EditMapCommandWithKeyMessage, Empty>,
            (error, reply) => (reply ? resolve(reply) : reject(new Error(JSON.stringify(error)))),
        );
    });
    expect(response.editMapMessage?.message?.$case).toBe(message.$case);
}

/** Places an entity with these properties in the zone, removes them, and lets the autosave release their files. */
async function placeAndRemove(remove: "entity" | "properties", properties: EntityDataProperty[]): Promise<void> {
    const entity = { id: "alias", x: 32, y: 32, width: 32, height: 32 };
    // The file of this property has no other use, so its removal shows that the release ran.
    const placed = [...properties, document("own", "spare.pdf")];
    await edit({
        $case: "createEntityMessage",
        createEntityMessage: { ...entity, prefabId: "chair", collectionName: "basic", properties: placed },
    });
    await edit(
        remove === "entity"
            ? { $case: "deleteEntityMessage", deleteEntityMessage: { id: entity.id } }
            : {
                  $case: "modifyEntityMessage",
                  modifyEntityMessage: { ...entity, properties: [], modifyProperties: true },
              },
    );
    await vi.advanceTimersByTimeAsync(15_000);
    expect(disk.has("private/files/spare-own.pdf")).toBe(false);
}

it.each(["entity", "properties"] as const)(
    "keeps the files of others when a zone editor removes the %s naming them",
    async (remove) => {
        const files = [
            "private/files/minutes-secret.pdf",
            "private/files/plans-vault.pdf",
            "assets/sounds/gong-gong.mp3",
        ];
        for (const file of files) disk.set(file, "original");
        await placeAndRemove(remove, [
            document("secret", "minutes.pdf"),
            document("vault", "plans.pdf"),
            sound("gong", "gong.mp3"),
        ]);
        expect(files.filter((file) => !disk.has(file))).toEqual([]);
    },
);

// Older copies of a property share the file of the original, so only their link tells that they use it.
const playing = (link: string) => sound("copy", "", HOST + link);
const opening = (link: string) => document("copy", "", HOST + link);
it.each([
    ["/assets/sounds/team%20bell-a.mp3", playing, "assets/sounds/team bell-a.mp3", sound("a", "team bell.mp3")],
    ["/assets/sounds/team+bell-a.mp3", playing, "assets/sounds/team bell-a.mp3", sound("a", "team bell.mp3")],
    ["/assets//sounds/bell-a.mp3", playing, "assets/sounds/bell-a.mp3", sound("a", "bell.mp3")],
    ["/assets/sounds/bell-a.mp3", opening, "assets/sounds/bell-a.mp3", sound("a", "bell.mp3")],
    ["/private/files/my+plan-a.pdf", opening, "private/files/my plan-a.pdf", document("a", "my plan.pdf")],
    ["/private/files/a+b-a.pdf", opening, "private/files/a+b-a.pdf", document("a", "a+b.pdf")],
])("keeps the file that another map links to as %s", async (link, copy, file, name) => {
    disk.set(file, "original");
    disk.set("copy.wam", JSON.stringify(map([area("copies", 0, [copy(link)])])));
    await placeAndRemove("entity", [name]);
    expect(disk.has(file)).toBe(true);
});

it("releases unused files although another map links to a page with an encoded slash", async () => {
    const page = document("page", "", "https://example.test/a%2Fb");
    disk.set("copy.wam", JSON.stringify(map([area("copies", 0, [page])])));
    await placeAndRemove("entity", []);
});

// The check runs without a pause, so the whole service waits for it. The timeout is the assertion on its cost.
it("checks many removed files against many links without stalling", { timeout: 15_000 }, async () => {
    const ids = Array.from({ length: 20_000 }, (_, i) => String(i));
    const links = ids.map((id) => playing(`/assets/sounds/bell-${id}.mp3`));
    disk.set("copy.wam", JSON.stringify(map([area("copies", 0, links)])));
    disk.set("assets/sounds/bell-0.mp3", "original");
    await placeAndRemove(
        "entity",
        ids.map((id) => sound(id, "bell.mp3")),
    );
    expect(disk.has("assets/sounds/bell-0.mp3")).toBe(true);
});
