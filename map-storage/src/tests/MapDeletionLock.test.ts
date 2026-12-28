import { MapsCacheFileFormat, type Command } from "@workadventure/map-editor";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
});
import { UploadedFileKind } from "@workadventure/messages";
import { DeleteEntityMapStorageCommand } from "../Commands/Entity/DeleteEntityMapStorageCommand";
import { FileModule } from "../Modules/FileModule";
import { HookManager } from "../Modules/HookManager";
import { CustomFileService } from "../Services/CustomFileService";
import { fileSystem } from "../fileSystem";
import { mapsManager } from "../MapsManager";
import { MapListService } from "../Services/MapListService";
import { WebHookService } from "../Services/WebHookService";

const key = "office/a.wam";

afterEach(() => {
    mapsManager.clearAfterUpload(key);
    vi.useRealTimers();
    vi.restoreAllMocks();
});

describe("attachment cleanup after autosave", () => {
    const audio = {
        id: "sound",
        type: "playAudio",
        audioName: "bell.ogg",
        audioLink: "https://test/assets/sounds/bell-sound.ogg",
    };
    const path = "assets/sounds/bell-sound.ogg";
    const source = {
        version: "2.1.0",
        mapUrl: "./a.tmj",
        areas: [],
        entityCollections: [],
        entities: {
            chair: { x: 0, y: 0, prefabRef: { id: "chair", collectionName: "office" }, properties: [audio] },
        },
    };
    async function prepare(copy?: string) {
        vi.useFakeTimers();
        const disk = new Map([[key, JSON.stringify(source)]]);
        if (copy) disk.set("b.wam", copy);
        vi.spyOn(fileSystem, "readFileAsString").mockImplementation((file) => Promise.resolve(disk.get(file) ?? ""));
        vi.spyOn(fileSystem, "listFiles").mockImplementation(() => Promise.resolve([...disk.keys()]));
        const write = vi.spyOn(fileSystem, "writeStringAsFile").mockImplementation((file, data) => {
            disk.set(file, data);
            return Promise.resolve();
        });
        const remove = vi.spyOn(fileSystem, "deleteFiles").mockResolvedValue();
        const loaded = await mapsManager.loadWAMToMemory(key);
        const hooks = new HookManager();
        new FileModule().init(hooks);
        await mapsManager.executeCommand(
            key,
            "test",
            new DeleteEntityMapStorageCommand(loaded, "chair", "remove", "test", hooks),
        );
        expect(remove).not.toHaveBeenCalled();
        return { remove, write, disk };
    }

    it("keeps a removed upload through a failed save and releases it after retry", async () => {
        const { remove, write } = await prepare();
        write.mockRejectedValueOnce(new Error("disk offline"));
        await vi.advanceTimersByTimeAsync(15000);
        expect(remove).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(15000);
        expect(remove).toHaveBeenCalledExactlyOnceWith(path);
    });
    it.each(["copy", "unreadable"])("preserves uploads when another map is a %s", async (mode) => {
        const copy = {
            ...source,
            entities: {},
            areas: [
                {
                    id: "copy",
                    name: "Copy",
                    visible: true,
                    x: 0,
                    y: 0,
                    width: 32,
                    height: 32,
                    properties: [
                        { ...audio, id: "other", audioLink: "https://test/maps/assets/sounds/bell-%73ound.ogg" },
                    ],
                },
            ],
        };
        const { remove, write } = await prepare(mode === "copy" ? JSON.stringify(copy) : "{");
        await vi.advanceTimersByTimeAsync(15000);
        expect(write).toHaveBeenCalledOnce();
        expect(remove).not.toHaveBeenCalled();
    });
    it("preserves a reference that only exists in another loaded map", async () => {
        const { remove, disk } = await prepare();
        const copy = "unsaved.wam";
        disk.set(copy, JSON.stringify(source));
        await mapsManager.loadWAMToMemory(copy);
        disk.delete(copy);
        try {
            await vi.advanceTimersByTimeAsync(15000);
            expect(remove).not.toHaveBeenCalled();
        } finally {
            mapsManager.clearAfterUpload(copy);
        }
    });

    function replaceSound() {
        return new CustomFileService("test").uploadFile({
            id: "replace",
            kind: UploadedFileKind.Sound,
            name: "bell.ogg",
            propertyId: "sound",
            file: new Uint8Array([1]),
        });
    }

    it("waits for a running reference scan before writing a replacement", async () => {
        const { remove } = await prepare();
        let finishScan!: (keys: string[]) => void;
        const scan = new Promise<string[]>((resolve) => {
            finishScan = resolve;
        });
        vi.mocked(fileSystem.listFiles).mockReturnValueOnce(scan);
        const upload = vi.spyOn(fileSystem, "writeByteArrayAsFile").mockResolvedValue();
        await vi.advanceTimersByTimeAsync(15000);
        expect(fileSystem.listFiles).toHaveBeenCalledOnce();
        const replacement = replaceSound();
        await vi.advanceTimersByTimeAsync(1);
        expect(upload).not.toHaveBeenCalled();
        finishScan([key]);
        await replacement;
        expect(remove).toHaveBeenCalledExactlyOnceWith(path);
        expect(remove).toHaveBeenCalledBefore(upload);
        expect(upload).toHaveBeenCalledExactlyOnceWith(path, new Uint8Array([1]));
    });

    it("does not remove a replacement uploaded while the map is dirty", async () => {
        const { remove } = await prepare();
        vi.spyOn(fileSystem, "writeByteArrayAsFile").mockResolvedValue();
        await replaceSound();
        await vi.advanceTimersByTimeAsync(15000);
        expect(remove).not.toHaveBeenCalled();
    });
});

describe("searchable map listings", () => {
    const property = { id: "description", type: "areaDescriptionProperties", searchable: true } as const;
    const area = { id: "desk", name: "Desk", x: 0, y: 0, height: 32, width: 32, visible: true, properties: [property] };
    const map = {
        version: "1.0.0",
        mapUrl: "./a.tmj",
        areas: [area],
        entityCollections: [],
        entities: {
            chair: {
                x: 0,
                y: 0,
                prefabRef: { id: "chair", collectionName: "office" },
                properties: [{ id: "text", type: "entityDescriptionProperties", searchable: true }],
            },
        },
    };
    it("rebuilds both search counts from the WAM even when metadata is absent", async () => {
        const service = new MapListService(fileSystem, new WebHookService(undefined));
        vi.spyOn(fileSystem, "listFiles").mockResolvedValue([key]);
        vi.spyOn(fileSystem, "readFileAsString").mockResolvedValue(JSON.stringify(map));
        const write = vi.spyOn(fileSystem, "writeStringAsFile").mockResolvedValue();
        await service.generateCacheFile("test");
        expect(MapsCacheFileFormat.parse(JSON.parse(write.mock.calls[0][1])).maps[key].metadata).toMatchObject({
            areasSearchable: 1,
            entitiesSearchable: 1,
        });
    });

    it("publishes the latest search counts only after autosave succeeds", async () => {
        vi.useFakeTimers();
        vi.spyOn(fileSystem, "readFileAsString").mockResolvedValue(JSON.stringify(map));
        const update = vi.spyOn(MapListService.prototype, "updateWAMFileInCache").mockResolvedValue();
        const write = vi
            .spyOn(fileSystem, "writeStringAsFile")
            .mockRejectedValueOnce(new Error("offline"))
            .mockResolvedValue(undefined);
        const loaded = await mapsManager.loadWAMToMemory(key);
        await mapsManager.executeCommand(key, "office", {
            commandId: "hide",
            execute: () => {
                loaded.getWam().areas[0].properties = [];
                return Promise.resolve();
            },
        });
        expect(update).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(15000);
        expect(write).toHaveBeenCalledOnce();
        expect(update).not.toHaveBeenCalled();
        await mapsManager.executeCommand(key, "office", { commandId: "noop", execute: () => Promise.resolve() });
        await vi.advanceTimersByTimeAsync(15000);
        expect(update).toHaveBeenCalledExactlyOnceWith(
            "office",
            key,
            expect.objectContaining({ areas: [expect.objectContaining({ properties: [] })] }),
        );
    });
});

describe("deletion and editor writes", () => {
    it("excludes edits under a reserved directory and releases the reservation", async () => {
        const release = mapsManager.reserveDeletion("office/");
        expect(release).toBeDefined();
        const run = vi.fn().mockResolvedValue(undefined);
        await expect(mapsManager.waitForLock(key, run)).rejects.toThrow("deletion");
        expect(run).not.toHaveBeenCalled();
        await mapsManager.waitForLock("office2/a.wam", run);
        release?.();
        await mapsManager.waitForLock(key, run);
        expect(run).toHaveBeenCalledTimes(2);
    });

    it("waits for the newest save, including an edit accepted during a delayed write", async () => {
        vi.useFakeTimers();
        const wam = { version: "1.0.0", mapUrl: "./a.tmj", areas: [], entities: {}, entityCollections: [] };
        vi.spyOn(fileSystem, "readFileAsString").mockResolvedValue(JSON.stringify(wam));
        await mapsManager.loadWAMToMemory(key);
        let finish!: () => void;
        const first = new Promise<void>((resolve) => {
            finish = resolve;
        });
        const write = vi.spyOn(fileSystem, "writeStringAsFile").mockReturnValueOnce(first).mockResolvedValue(undefined);
        const edit = () =>
            mapsManager.executeCommand(key, "test", {
                execute: vi.fn().mockResolvedValue(undefined),
            } as unknown as Command);
        await edit();
        expect(mapsManager.reserveDeletion("office")).toBeUndefined();
        await vi.advanceTimersByTimeAsync(15000);
        expect(write).toHaveBeenCalledOnce();
        await edit();
        finish();
        await vi.advanceTimersByTimeAsync(1);
        expect(mapsManager.reserveDeletion("")).toBeUndefined();
        await vi.advanceTimersByTimeAsync(15000);
        expect(write).toHaveBeenCalledTimes(2);
        const release = mapsManager.reserveDeletion(key);
        expect(release).toBeDefined();
        release?.();
    });
});

describe("Matrix room references during autosave", () => {
    it.each(["stored", "in memory"])("preserves a reference %s until the last successful save", async (reference) => {
        vi.useFakeTimers();
        const { HookManager } = await import("../Modules/HookManager");
        const { ResourceUrlModule } = await import("../Modules/ResourceUrlModule");
        const { DeleteAreaMapStorageCommand } = await import("../Commands/Area/DeleteAreaMapStorageCommand");
        const { UpdateAreaMapStorageCommand } = await import("../Commands/Area/UpdateAreaMapStorageCommand");
        const { _axios } = await import("../Services/axiosInstance");
        const hooks = new HookManager();
        new ResourceUrlModule().init(hooks);
        const cleanup = vi.spyOn(_axios, "delete").mockResolvedValue(undefined);
        const copy = "office/copy.wam";
        const property = {
            id: "chat",
            type: "matrixRoomPropertyData",
            displayName: "Chat",
            shouldOpenAutomatically: false,
            resourceUrl: "https://play.test/roomArea",
            serverData: { matrixRoomId: "!shared:d" },
        };
        const content = JSON.stringify({
            version: "1.0.0",
            mapUrl: "./a.tmj",
            entities: {},
            entityCollections: [],
            areas: [
                { id: "area", name: "Lobby", x: 0, y: 0, width: 1, height: 1, visible: true, properties: [property] },
            ],
        });
        const disk = new Map([
            [key, content],
            [copy, content],
        ]);
        vi.spyOn(fileSystem, "readFileAsString").mockImplementation((path) => Promise.resolve(disk.get(path) ?? ""));
        vi.spyOn(fileSystem, "listFiles").mockResolvedValue([key, copy]);
        const write = vi.spyOn(fileSystem, "writeStringAsFile").mockImplementation((path, data) => {
            disk.set(path, data);
            return Promise.resolve();
        });
        const copied = await mapsManager.loadWAMToMemory(copy);
        const source = await mapsManager.loadWAMToMemory(key);
        if (reference === "in memory") {
            disk.set(key, JSON.stringify({ ...source.getWam(), areas: [] }));
        } else {
            mapsManager.clearAfterUpload(key);
        }
        const removeProperty = new UpdateAreaMapStorageCommand(
            copied,
            { id: "area", properties: [] },
            "edit",
            undefined,
            hooks,
            "test",
        );
        await mapsManager.executeCommand(copy, "test", removeProperty);
        expect(cleanup).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(15000);
        expect(disk.get(copy)).not.toContain("!shared:d");
        expect(cleanup).not.toHaveBeenCalled();
        await mapsManager.executeCommand(
            key,
            "test",
            new DeleteAreaMapStorageCommand(
                reference === "stored" ? await mapsManager.loadWAMToMemory(key) : source,
                "area",
                "delete",
                "test",
                hooks,
            ),
        );
        expect(cleanup).not.toHaveBeenCalled();
        write.mockRejectedValueOnce(new Error("disk offline"));
        await vi.advanceTimersByTimeAsync(15000);
        expect(cleanup).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(15000);
        expect(cleanup).toHaveBeenCalledOnce();
        expect(cleanup.mock.calls[0][0]).toBe(property.resourceUrl);
        expect(cleanup.mock.calls[0][1]).toMatchObject({ data: { serverData: property.serverData } });
        mapsManager.clearAfterUpload(copy);
    });
});
