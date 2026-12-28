import type { Command } from "@workadventure/map-editor";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
});
import { fileSystem } from "../fileSystem";
import { mapsManager } from "../MapsManager";

const key = "office/a.wam";

afterEach(() => {
    mapsManager.clearAfterUpload(key);
    vi.useRealTimers();
    vi.restoreAllMocks();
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
