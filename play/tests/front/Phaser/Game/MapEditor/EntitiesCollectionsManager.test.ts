import fs from "fs";
import path from "path";
import { EntityCollection, EntityRawPrefab } from "@workadventure/map-editor";
import { get } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EntitiesCollectionsManager } from "../../../../../src/front/Phaser/Game/MapEditor/EntitiesCollectionsManager";

const variant = { id: "chair", direction: "Down", color: "red", imagePath: "img/chair.png" };

function collectionV2(id: string, imagePath: string, variantId = "chair") {
    const variants = [{ ...variant, id: variantId, imagePath }];
    return { version: "2.0", id, name: id, items: [{ name: "Chair", category: "seating", tags: ["wood"], variants }] };
}

const upload = EntityRawPrefab.parse({
    id: "upload-1",
    name: "cat.png",
    tags: [],
    imagePath: "cat.png",
    direction: "Down",
    color: "",
    ownerId: "alice",
});
const customUrl = "https://maps.test/entities/entities.json";

describe("EntitiesCollectionsManager", () => {
    let files: Record<string, object>;

    beforeEach(() => {
        files = {};
        vi.spyOn(console, "error").mockImplementation(() => {});
        vi.stubGlobal("fetch", (url: string) =>
            Promise.resolve(files[url] ? Response.json(files[url]) : new Response(null, { status: 404 })),
        );
    });

    afterEach(() => {
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
    });

    function load(): EntitiesCollectionsManager {
        const manager = new EntitiesCollectionsManager();
        manager.loadCollections(
            Object.keys(files).map((url) => ({ url, type: url === customUrl ? "Custom" : "Default" })),
        );
        return manager;
    }

    async function getItems(manager: EntitiesCollectionsManager) {
        // Waits for the pending updates.
        await manager.getEntityPrefab("", "");
        return get(manager.getEntitiesPrefabsVariantStore()).map(({ defaultPrefab, prefabIds }) => ({
            name: defaultPrefab.name,
            category: defaultPrefab.category,
            prefabIds,
        }));
    }

    it("finds an entity in its collection first, then in the last collection that has it", async () => {
        files["https://a.test/a.json"] = collectionV2("a", "a.png");
        files["https://b.test/b.json"] = collectionV2("b", "b.png");
        const manager = load();

        expect((await manager.getEntityPrefab("a", "chair"))?.imagePath).toBe("https://a.test/a.png");
        expect((await manager.getEntityPrefab("renamed", "chair"))?.imagePath).toBe("https://b.test/b.png");
        expect(await manager.getEntityPrefab("a", "table")).toBeUndefined();
    });

    it("loads the other collections when one is missing or invalid", async () => {
        files["https://a.test/a.json"] = { version: "2.0", id: "a" };
        files["https://b.test/b.json"] = collectionV2("b", "b.png");
        const manager = new EntitiesCollectionsManager();
        manager.loadCollections(
            [...Object.keys(files), "https://c.test/404.json"].map((url) => ({ url, type: "Default" })),
        );

        expect(await getItems(manager)).toEqual([{ name: "Chair", category: "seating", prefabIds: ["chair"] }]);
    });

    it("gives an item its properties, with links relative to the collection file", async () => {
        const collection = collectionV2("a", "a.png");
        const properties = [{ type: "playAudio", audioLink: "sounds/gong.mp3" }];
        files["https://a.test/dir/a.json"] = { ...collection, items: [{ ...collection.items[0], properties }] };

        expect((await load().getEntityPrefab("a", "chair"))?.properties).toEqual([
            { type: "playAudio", audioLink: "https://a.test/dir/sounds/gong.mp3" },
        ]);
    });

    it("adds, modifies and deletes a custom entity, whatever the moment", async () => {
        files["https://a.test/a.json"] = collectionV2("a", "a.png");
        files[customUrl] = { version: "1.0", collectionName: "custom entities", tags: [], collection: [upload] };
        const manager = load();

        // The file already has this entity: the message of the upload may come before the file is loaded.
        manager.addUploadedEntity(upload, customUrl);
        manager.addUploadedEntity({ ...upload, id: "upload-2" }, customUrl);
        expect(await getItems(manager)).toEqual([
            { name: "Chair", category: "seating", prefabIds: ["chair"] },
            { name: "cat.png", category: "other", prefabIds: ["upload-1"] },
            { name: "cat.png", category: "other", prefabIds: ["upload-2"] },
        ]);

        manager.modifyCustomEntity("upload-1", "Cat sofa", ["Sofa"], -32, [[1]]);
        manager.deleteCustomEntity("upload-2");
        expect(await getItems(manager)).toEqual([
            { name: "Chair", category: "seating", prefabIds: ["chair"] },
            { name: "Cat sofa", category: "seating", prefabIds: ["upload-1"] },
        ]);
        expect(await manager.getEntityPrefab("custom entities", "upload-1")).toMatchObject({
            type: "Custom",
            ownerId: "alice",
            imagePath: "https://maps.test/entities/cat.png",
            depthOffset: -32,
            collisionGrid: [[1]],
        });
        expect(await manager.getEntityPrefab("custom entities", "upload-2")).toBeUndefined();
    });
});

describe.each(["FurnitureCollection.json", "OfficeCollection.json"])("the default collection %s", (file) => {
    const folder = path.resolve(__dirname, "../../../../../public/collections");
    const { items } = EntityCollection.parse(JSON.parse(fs.readFileSync(path.join(folder, file), "utf8")));
    const variants = items.flatMap((item) => item.variants);

    it("has one image per variant, and no duplicate", () => {
        expect(variants.filter(({ imagePath }) => !fs.existsSync(path.join(folder, imagePath)))).toEqual([]);
        expect(new Set(variants.map(({ id }) => id)).size).toBe(variants.length);
        for (const { variants } of items) {
            expect(new Set(variants.map(({ color, direction }) => `${color} ${direction}`)).size).toBe(variants.length);
        }
    });

    it("has the sounds of its items", () => {
        const sounds = items
            .flatMap(({ properties }) => properties ?? [])
            .flatMap((property) => (property.type === "playAudio" ? property.audioLink : []));
        expect(sounds.filter((sound) => !fs.existsSync(path.join(folder, sound)))).toEqual([]);
    });

    it("has a category for every item", () => {
        expect(items.filter(({ category }) => category === "other")).toEqual([]);
    });
});
