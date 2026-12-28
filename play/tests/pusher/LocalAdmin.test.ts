import { describe, expect, it, vi } from "vitest";
import axios from "axios";
import { localAdmin } from "../../src/pusher/services/LocalAdmin";

const storageBase = vi.hoisted(() => vi.fn(() => "https://storage.test/files/"));

vi.mock("../../src/pusher/enums/EnvironmentVariable", async () => ({
    ...(await import("./mocks/pusherEnvironmentVariableMock")),
    DEFAULT_CAMERA_PRIVACY_SETTINGS: undefined,
    DEFAULT_MICROPHONE_PRIVACY_SETTINGS: undefined,
    ONBOARDING_URL: undefined,
    ENABLE_MAP_EDITOR: true,
    get PUBLIC_MAP_STORAGE_URL() {
        return storageBase();
    },
    INTERNAL_MAP_STORAGE_URL: "http://storage.test",
}));

describe("local map routing", () => {
    it("redirects only the file extension and keeps the entry parameters", async () => {
        const room = "https://play.test/~/v.tmj/Office%20A.tmj?next=b.tmj#floor";
        expect(await localAdmin.fetchMapDetails(room)).toEqual({
            redirectUrl: "https://play.test/~/v.tmj/Office%20A.wam?next=b.tmj#floor",
        });
    });

    it("uses the play origin for both map details and room listings without a storage override", async () => {
        storageBase.mockReturnValue("");
        const get = vi.spyOn(axios, "get").mockResolvedValue({
            data: { version: "1", maps: { "maps/Café Hall.wam": { mapUrl: "./office.tmj" } } },
        });
        try {
            const play = "https://play.test:8443/~/maps/Caf%C3%A9%20Hall.wam?mode=test#start";
            const wamUrl = "https://play.test:8443/maps/Caf%C3%A9%20Hall.wam";
            expect(await localAdmin.fetchMapDetails(play)).toMatchObject({ wamUrl });
            expect(await localAdmin.getUrlRoomsFromSameWorld(play)).toMatchObject([{ wamUrl }]);
        } finally {
            storageBase.mockReset();
            get.mockRestore();
        }
    });

    it("encodes physical file names once for both the room and its WAM", async () => {
        const name = "floor/Café + #1%20 (A)!.wam";
        const encoded = "floor/Caf%C3%A9%20%2B%20%231%2520%20%28A%29%21.wam";
        const get = vi.spyOn(axios, "get").mockResolvedValue({
            data: { version: "1", maps: { [name]: { mapUrl: "./office.tmj" } } },
        });
        try {
            const rooms = await localAdmin.getUrlRoomsFromSameWorld("https://play.test/~/entry.wam");
            const wamUrl = "https://storage.test/files/" + encoded;
            expect(rooms).toEqual([{ name, roomUrl: "/~/" + encoded, wamUrl }]);
            const target = new URL(rooms[0].roomUrl, "https://play.test");
            expect(await localAdmin.fetchMapDetails(target.href)).toMatchObject({ wamUrl });
        } finally {
            get.mockRestore();
        }
    });

    it("keeps a storage marker in an external map URL outside the local world", async () => {
        const room = "https://play.test/_/global/maps.test/~/outside.wam";
        expect(await localAdmin.fetchMapDetails(room)).toMatchObject({
            mapUrl: "https://maps.test/~/outside.wam",
            group: null,
            canEdit: false,
        });
        await expect(localAdmin.getUrlRoomsFromSameWorld(room)).rejects.toThrow("No admin backoffice set!");
    });

    it("allows an underscore directory inside a local storage path", async () => {
        expect(await localAdmin.fetchMapDetails("https://play.test/base/~/maps/_/a.wam")).toMatchObject({
            wamUrl: expect.stringMatching(/\/maps\/_\/a\.wam$/),
            group: "default",
        });
    });
});
