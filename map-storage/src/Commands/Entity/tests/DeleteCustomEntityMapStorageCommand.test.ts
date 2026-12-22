import { WamFile } from "@workadventure/map-editor";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CustomEntityCollectionService } from "../../../Services/CustomEntityCollectionService";
import { DeleteCustomEntityMapStorageCommand } from "../DeleteCustomEntityMapStorageCommand";

// PathMapper and fileSystem pull in EnvironmentVariable, which validates process.env and exits the process.
vi.mock("../../../Services/PathMapper", () => ({}));
vi.mock("../../../fileSystem", () => ({ fileSystem: {} }));

describe("DeleteCustomEntityMapStorageCommand", () => {
    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("keeps the entities placed on the map when the collection cannot be written", async () => {
        const wamFile = new WamFile({
            version: "2.0.0",
            mapUrl: "https://example.com/map.tmj",
            entities: {
                placed: { x: 0, y: 0, prefabRef: { id: "chair", collectionName: "custom entities" }, properties: [] },
            },
            areas: [],
            entityCollections: [],
        });
        vi.spyOn(CustomEntityCollectionService.prototype, "deleteEntity").mockRejectedValue(new Error("Disk full"));

        const command = new DeleteCustomEntityMapStorageCommand({ id: "chair" }, wamFile, "play.example.com");

        await expect(command.execute()).rejects.toThrow("Disk full");
        expect(wamFile.getWam().entities.placed).toBeDefined();
    });
});
