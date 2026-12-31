import { WAMFileFormat } from "@workadventure/map-editor";
import { wamFileMigration } from "@workadventure/map-editor/src/Migrations/WamFileMigration";
import { describe, it, expect } from "vitest";

describe("wamMigration", () => {
    it.each(["1.0.0", "2.0.0"])("preserves validation paths in malformed %s maps", (version) => {
        const area = { id: "a", name: "A", x: 0, y: 0, width: 32, height: 32, visible: true };
        const input = { version, mapUrl: "./map.tmj", entities: {}, entityCollections: [] };
        for (const areas of [null, {}, [null], [{ ...area, properties: null }], [{ ...area, properties: [null] }]]) {
            const document = { ...input, areas };
            const expected = WAMFileFormat.safeParse(document);
            if (expected.success) throw new Error("Expected an invalid map fixture");
            expect(() => wamFileMigration.migrate(document)).toThrow(
                expect.objectContaining({ issues: expected.error.issues }),
            );
        }
    });

    it("should migrate the wam file from V1 to V2", () => {
        const wamFileContent = {
            version: "1.0.0",
            mapUrl: "https://example.com/map.tmj",
            entities: {},
            areas: [],
            entityCollections: [],
        };

        const wamFile = wamFileMigration.migrate(wamFileContent);

        expect(WAMFileFormat.parse(wamFile)).toEqual({
            version: "2.1.0",
            mapUrl: "https://example.com/map.tmj",
            entities: {},
            areas: [],
            entityCollections: [],
        });
    });

    it.each(["1.0.0", "2.0.0"])("keeps existing locks and moderator tags on %s maps", (version) => {
        const properties = [
            {
                id: "j",
                type: "jitsiRoomProperty",
                roomName: "meeting",
                jitsiRoomConfig: {},
                jitsiRoomAdminTag: "hosts",
            },
            { id: "custom-lock", type: "lockableAreaPropertyData", allowedTags: ["staff"] },
        ];
        const input = {
            version,
            mapUrl: "./room.tmj",
            entities: {},
            entityCollections: [],
            areas: [{ id: "a", name: "A", x: 0, y: 0, width: 32, height: 32, visible: true, properties }],
        };
        const migrated = wamFileMigration.migrate(input);
        expect(migrated.areas[0].properties).toEqual(properties);
        expect(wamFileMigration.migrate(migrated)).toEqual(migrated);
    });

    it("can migrate the same legacy input twice without losing the nested moderator tag", () => {
        const property = {
            id: "j",
            type: "jitsiRoomProperty",
            roomName: "meeting",
            jitsiRoomConfig: { jitsiRoomAdminTag: "hosts", startWithAudioMuted: true },
        };
        const input = {
            mapUrl: "./room.tmj",
            entities: {},
            entityCollections: [],
            areas: [{ id: "a", name: "A", x: 0, y: 0, width: 32, height: 32, visible: true, properties: [property] }],
        };
        const migrated = wamFileMigration.migrate(input);
        expect(wamFileMigration.migrate(input)).toEqual(migrated);
        expect(migrated.areas[0].properties).toEqual([
            { ...property, jitsiRoomConfig: { startWithAudioMuted: true }, jitsiRoomAdminTag: "hosts" },
            { id: "j-lock", type: "lockableAreaPropertyData" },
        ]);
    });

    it("uses the first free lock ID without renaming other properties", () => {
        const properties = [
            { id: "call-lock-2", type: "silent" },
            { id: "call", type: "livekitRoomProperty", roomName: "meeting" },
            { id: "call-lock", type: "start" },
        ];
        const migrated = wamFileMigration.migrate({
            version: "2.0.0",
            mapUrl: "./room.tmj",
            entities: {},
            entityCollections: [],
            areas: [{ id: "a", name: "A", x: 0, y: 0, width: 32, height: 32, visible: true, properties }],
        });
        expect(migrated.areas[0].properties).toEqual([
            ...properties,
            { id: "call-lock-3", type: "lockableAreaPropertyData" },
        ]);
    });

    it("should not modify the wam file if it is already up to date", () => {
        const wamFileContent: WAMFileFormat = {
            version: "2.1.0",
            mapUrl: "https://example.com/map.tmj",
            entities: {},
            areas: [],
            entityCollections: [],
        };
        const wamFile = wamFileMigration.migrate(wamFileContent);
        expect(WAMFileFormat.parse(wamFile)).toEqual(wamFileContent);
    });

    it("should throw an error if the wam file is not valid", () => {
        const invalidWamFileContent = {
            version: "1.0.0",
            mapUrl: "https://example.com/map.tmj",
            entities: {},
            areas: {},
        };

        expect(() => WAMFileFormat.parse(wamFileMigration.migrate(invalidWamFileContent))).toThrow();
    });
});
