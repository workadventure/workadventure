import { setTimeout } from "node:timers/promises";
import { EntityCollectionRaw } from "@workadventure/map-editor";
import { CustomEntityDirection } from "@workadventure/messages";
import type { ModifyCustomEntityMessage, UploadEntityMessage } from "@workadventure/messages";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const files = new Map<string, string>();

// PathMapper pulls in EnvironmentVariable, which validates process.env and exits the process.
vi.mock("../PathMapper", () => ({
    mapPathUsingDomainWithPrefix: (filePath: string, domain: string) => `${domain}${filePath}`,
}));

vi.mock("../../fileSystem", () => ({
    fileSystem: {
        exist: (path: string) => Promise.resolve(files.has(path)),
        readFileAsString: (path: string) => Promise.resolve(files.get(path) ?? ""),
        writeStringAsFile: (path: string, content: string) => {
            files.set(path, content);
            return Promise.resolve();
        },
        writeByteArrayAsFile: () => Promise.resolve(),
        deleteFiles: () => Promise.resolve(),
    },
}));

import { fileSystem } from "../../fileSystem";
import { CustomEntityCollectionService } from "../CustomEntityCollectionService";

const HOSTNAME = "play.workadventure.localhost";
const OWNER_UUID = "998ce839-3dea-4698-8b41-ebbdf7688ad9";

function uploadMessage(overrides: Partial<UploadEntityMessage> = {}): UploadEntityMessage {
    return {
        file: new Uint8Array(0),
        id: "entity-1",
        name: "My asset",
        tags: ["Custom"],
        imagePath: "entity-1-asset.png",
        direction: CustomEntityDirection.Down,
        color: "",
        collisionGrid: undefined,
        depthOffset: undefined,
        ownerId: OWNER_UUID,
        ...overrides,
    };
}

/** Each command creates its own service: so do the tests of concurrent commands. */
function newService() {
    return new CustomEntityCollectionService(HOSTNAME);
}

function modifyMessage(id: string, name: string): ModifyCustomEntityMessage {
    return { id, name, tags: [], collisionGrid: undefined, depthOffset: undefined };
}

function storedNames(): Record<string, string> {
    const [content] = [...files.values()];
    return Object.fromEntries(
        EntityCollectionRaw.parse(JSON.parse(content)).collection.map((entity) => [entity.id, entity.name]),
    );
}

async function readCollection(service: CustomEntityCollectionService) {
    const entity = await service.getEntity("entity-1");
    expect(entity).toBeDefined();
    return entity;
}

describe("CustomEntityCollectionService", () => {
    beforeEach(() => {
        files.clear();
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("persists the ownerId set on the upload message", async () => {
        const service = new CustomEntityCollectionService("play.workadventure.localhost");

        await service.uploadEntity(uploadMessage());

        expect((await readCollection(service))?.ownerId).toBe(OWNER_UUID);
    });

    it("keeps the ownerId when the entity is modified", async () => {
        const service = new CustomEntityCollectionService("play.workadventure.localhost");
        await service.uploadEntity(uploadMessage());

        await service.modifyEntity({
            id: "entity-1",
            name: "Renamed",
            tags: ["Other"],
            collisionGrid: undefined,
            depthOffset: 12,
        });

        const entity = await readCollection(service);
        expect(entity?.name).toBe("Renamed");
        expect(entity?.ownerId).toBe(OWNER_UUID);
    });

    it("writes a collection file that still parses without any ownerId", async () => {
        const service = new CustomEntityCollectionService("play.workadventure.localhost");

        await service.uploadEntity(uploadMessage({ ownerId: undefined }));

        const [content] = [...files.values()];
        expect(() => EntityCollectionRaw.parse(JSON.parse(content))).not.toThrow();
        expect((await readCollection(service))?.ownerId).toBeUndefined();
    });

    it("loses nothing when separate instances upload, modify and delete at the same time", async () => {
        for (const id of ["modified-1", "modified-2", "deleted-1", "deleted-2"]) {
            // eslint-disable-next-line no-await-in-loop
            await newService().uploadEntity(uploadMessage({ id, name: "Original" }));
        }

        await Promise.all([
            newService().uploadEntity(uploadMessage({ id: "uploaded-1", name: "New" })),
            newService().modifyEntity(modifyMessage("modified-1", "Renamed")),
            newService().deleteEntity({ id: "deleted-1" }),
            newService().uploadEntity(uploadMessage({ id: "uploaded-2", name: "New" })),
            newService().modifyEntity(modifyMessage("modified-2", "Renamed")),
            newService().deleteEntity({ id: "deleted-2" }),
        ]);

        expect(storedNames()).toEqual({
            "modified-1": "Renamed",
            "modified-2": "Renamed",
            "uploaded-1": "New",
            "uploaded-2": "New",
        });
    });

    it("does not let a read that creates the missing file overwrite a concurrent upload", async () => {
        // The first write is the one of the read, which creates the empty file: let the upload overtake it.
        vi.spyOn(fileSystem, "writeStringAsFile").mockImplementationOnce(async (path, content) => {
            await setTimeout(10);
            files.set(path, content);
        });

        await Promise.all([newService().getEntity("unknown"), newService().uploadEntity(uploadMessage())]);

        expect(storedNames()).toEqual({ "entity-1": "My asset" });
    });

    it.each([
        ["uploadEntity", () => newService().uploadEntity(uploadMessage({ id: "entity-2" }))],
        ["modifyEntity", () => newService().modifyEntity(modifyMessage("entity-1", "Renamed"))],
        ["deleteEntity", () => newService().deleteEntity({ id: "entity-1" })],
    ])("rejects %s when the write fails, and still runs the next operation", async (_name, operation) => {
        await newService().uploadEntity(uploadMessage());
        vi.spyOn(fileSystem, "writeStringAsFile").mockRejectedValueOnce(new Error("Disk full"));

        const failing = operation();
        const next = newService().uploadEntity(uploadMessage({ id: "entity-3", name: "Next" }));

        await expect(failing).rejects.toThrow("Disk full");
        await next;
        expect(storedNames()).toEqual({ "entity-1": "My asset", "entity-3": "Next" });
    });
});
