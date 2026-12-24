import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { runDrains } from "@workadventure/shared-utils/src/ShutdownDrains";
import type { Command } from "@workadventure/map-editor";
import { fileSystem } from "../fileSystem";
import { mapsManager } from "../MapsManager";

vi.mock("../Enum/EnvironmentVariable", () => ({
    WEB_HOOK_URL: undefined,
    MAX_SIMULTANEOUS_FS_READS: 5,
}));

vi.mock("../fileSystem", () => ({
    fileSystem: {
        exist: vi.fn().mockResolvedValue(true),
        readFileAsString: vi.fn().mockResolvedValue(
            JSON.stringify({
                version: "2.0.0",
                mapUrl: "https://example.com/map.tmj",
                entities: {},
                entityCollections: [],
                areas: [],
                metadata: {},
            }),
        ),
        writeStringAsFile: vi.fn().mockResolvedValue(undefined),
        listFiles: vi.fn().mockResolvedValue([]),
    },
}));

const noopCommand = {
    execute: vi.fn().mockResolvedValue(undefined),
} as unknown as Command;

describe("MapsManager shutdown drain", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.clearAllMocks();
    });

    afterEach(() => {
        mapsManager.stopAllSaveIntervals();
        vi.useRealTimers();
    });

    it("flushes dirty maps immediately on drain and clears intervals", async () => {
        await mapsManager.getOrLoadWamFile("dirty.wam");
        await mapsManager.executeCommand("dirty.wam", "example.com", noopCommand);

        expect(fileSystem.writeStringAsFile).not.toHaveBeenCalled();

        await runDrains(5000);

        expect(fileSystem.writeStringAsFile).toHaveBeenCalledTimes(1);
        expect(fileSystem.writeStringAsFile).toHaveBeenCalledWith("dirty.wam", expect.any(String));

        // Advancing past the 15s auto-save interval must not trigger another write.
        await vi.advanceTimersByTimeAsync(20_000);
        expect(fileSystem.writeStringAsFile).toHaveBeenCalledTimes(1);
    });

    it("skips already-clean maps on drain", async () => {
        await mapsManager.getOrLoadWamFile("clean.wam");

        await runDrains(5000);

        expect(fileSystem.writeStringAsFile).not.toHaveBeenCalled();
    });

    it("resolves drain even when saving a dirty map fails", async () => {
        vi.mocked(fileSystem.writeStringAsFile).mockRejectedValueOnce(new Error("S3 write failed"));

        await mapsManager.getOrLoadWamFile("failing.wam");
        await mapsManager.executeCommand("failing.wam", "example.com", noopCommand);

        await expect(runDrains(5000)).resolves.toBeUndefined();
        expect(fileSystem.writeStringAsFile).toHaveBeenCalledTimes(1);
    });

    it("flushes trailing edits that arrive while an in-flight save is running", async () => {
        let resolveFirstWrite!: () => void;
        vi.mocked(fileSystem.writeStringAsFile)
            .mockImplementationOnce(
                () =>
                    new Promise<void>((resolve) => {
                        resolveFirstWrite = resolve;
                    }),
            )
            .mockResolvedValueOnce(undefined);

        await mapsManager.getOrLoadWamFile("trailing.wam");
        await mapsManager.executeCommand("trailing.wam", "example.com", noopCommand);

        // Trigger the 15s interval save so write #1 is in flight.
        await vi.advanceTimersByTimeAsync(15_000);
        expect(fileSystem.writeStringAsFile).toHaveBeenCalledTimes(1);

        // Mutate the map while write #1 is still in flight, then start drain().
        const mutateCommand = {
            execute: vi.fn(() => {
                const wam = mapsManager.getWamFile("trailing.wam")?.getWam();
                if (wam) {
                    wam.metadata = { name: "mutated-during-save" };
                }
                return Promise.resolve();
            }),
        } as unknown as Command;
        await mapsManager.executeCommand("trailing.wam", "example.com", mutateCommand);
        const drainPromise = runDrains(5000);

        resolveFirstWrite();
        await drainPromise;

        expect(fileSystem.writeStringAsFile).toHaveBeenCalledTimes(2);
        expect(fileSystem.writeStringAsFile).toHaveBeenNthCalledWith(
            2,
            "trailing.wam",
            expect.stringContaining("mutated-during-save"),
        );
    });
});
