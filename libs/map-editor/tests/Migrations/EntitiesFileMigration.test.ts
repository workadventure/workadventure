import { entitiesFileMigration } from "@workadventure/map-editor/src/Migrations/EntitiesFileMigration";
import { describe, expect, it } from "vitest";

const chair = { name: "Chair", tags: ["seat"], imagePath: "chair.png", direction: "Down", color: "red" };

function migrateV0(...collection: object[]) {
    return entitiesFileMigration.migrate({ collectionName: "Office", tags: ["Modern"], collection });
}

function migrateV1(...collection: object[]) {
    return entitiesFileMigration.migrate({ version: "1.0", collectionName: "Office", tags: [], collection });
}

describe("entitiesFileMigration", () => {
    it("migrates a file without version, grouping the entities of the same name into one item", () => {
        const collection = entitiesFileMigration.migrate({
            collectionName: "Office",
            creator: "Jane Doe",
            tags: ["Modern"],
            collection: [
                { ...chair, collisionGrid: [[1]], depthOffset: -32 },
                { ...chair, name: "Lamp", tags: ["Light"] },
                { ...chair, color: "blue", tags: ["seat", "blue"], imagePath: "blue.png" },
            ],
        });

        expect(collection).toEqual({
            version: "2.0",
            id: "Office",
            name: "Office",
            author: "Jane Doe",
            items: [
                {
                    name: "Chair",
                    category: "seating",
                    tags: ["seat", "blue"],
                    variants: [
                        {
                            id: "Office:Chair:red:Down",
                            direction: "Down",
                            color: "red",
                            imagePath: "chair.png",
                            collisionGrid: [[1]],
                            depthOffset: -32,
                        },
                        { id: "Office:Chair:blue:Down", direction: "Down", color: "blue", imagePath: "blue.png" },
                    ],
                },
                {
                    name: "Lamp",
                    category: "lighting",
                    tags: ["Light"],
                    variants: [{ id: "Office:Lamp:red:Down", direction: "Down", color: "red", imagePath: "chair.png" }],
                },
            ],
        });
    });

    it("ignores the ids of a file without version: maps refer to the generated ones", () => {
        const { items } = migrateV0({ ...chair, id: "an-id" });

        expect(items[0].variants[0].id).toBe("Office:Chair:red:Down");
    });

    it("keeps the last entity when several have the same generated id", () => {
        const { items } = migrateV0(chair, { ...chair, imagePath: "last.png" });

        expect(items).toHaveLength(1);
        expect(items[0].variants).toHaveLength(1);
        expect(items[0].variants[0].imagePath).toBe("last.png");
    });

    it("keeps the ids of a version 1.0 file", () => {
        const { items } = migrateV1({ ...chair, name: "Renamed chair", id: "Office:Chair:red:Down" });

        expect(items[0].name).toBe("Renamed chair");
        expect(items[0].variants[0].id).toBe("Office:Chair:red:Down");
    });

    it("gives its own item to an entity whose name, color and direction are taken", () => {
        const { items } = migrateV1(
            { ...chair, id: "1", ownerId: "alice" },
            { ...chair, id: "2", ownerId: "bob" },
            { ...chair, id: "3", direction: "Up" },
        );

        expect(items.map(({ ownerId, variants }) => [ownerId, variants.map(({ id }) => id)])).toEqual([
            ["alice", ["1", "3"]],
            ["bob", ["2"]],
        ]);
    });

    it.each([
        ["the category of the entity", { category: "games", tags: ["seat"] }, "games"],
        ["the tags when the category is unknown", { category: "Mobilier", tags: ["Desk"] }, "tables"],
        ["the first category in order when several tags match", { tags: ["lamp", "table"] }, "tables"],
        ["other when nothing matches", { tags: ["Modern"] }, "other"],
    ])("uses %s", (_, fields, category) => {
        expect(migrateV1({ ...chair, id: "1", ...fields }).items[0].category).toBe(category);
    });

    it("reads a category added by a newer version as other", () => {
        const variant = { id: "1", direction: "Down", color: "red", imagePath: "a.png" };
        const item = { name: "Rocket", category: "space", tags: [], variants: [variant] };
        const collection = entitiesFileMigration.migrate({ version: "2.0", id: "a", name: "A", items: [item] });

        expect(collection.items).toEqual([{ ...item, category: "other" }]);
    });

    it("keeps an item without its properties when it does not know one of them", () => {
        const item = {
            name: "Rocket",
            category: "games",
            tags: [],
            properties: [{ type: "launch" }],
            variants: [{ id: "1", direction: "Down", color: "red", imagePath: "a.png" }],
        };
        const collection = entitiesFileMigration.migrate({ version: "2.0", id: "a", name: "A", items: [item] });

        expect(collection.items).toEqual([{ ...item, properties: undefined }]);
    });

    it("rejects a file with an invalid entity", () => {
        expect(() => migrateV0({ ...chair, direction: "front" })).toThrow();
    });
});
