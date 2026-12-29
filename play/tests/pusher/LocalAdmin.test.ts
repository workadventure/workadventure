import { once } from "node:events";
import { createServer } from "node:http";
import { describe, expect, it, vi } from "vitest";
import axios from "axios";
import { localAdmin } from "../../src/pusher/services/LocalAdmin";

const internalBase = vi.hoisted(() => vi.fn((): string | undefined => "http://internal.test"));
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
    get INTERNAL_MAP_STORAGE_URL() {
        return internalBase();
    },
}));

describe("local map routing", () => {
    it("reads the public storage tenant through the internal map service", async () => {
        const server = createServer((req, res) => {
            const matches = req.url === "/private/maps" && req.headers["x-forwarded-host"] === "storage.test:8443";
            res.setHeader("Content-Type", "application/json");
            res.end(JSON.stringify({ version: "1", maps: matches ? { "lobby.wam": { mapUrl: "./lobby.tmj" } } : {} }));
        });
        server.listen(0, "127.0.0.1");
        try {
            await once(server, "listening");
            const address = server.address();
            if (!address || typeof address === "string") throw new Error("Missing test server address");
            internalBase.mockReturnValue(`http://127.0.0.1:${address.port}/private/`);
            storageBase.mockReturnValue("https://storage.test:8443/files/");
            const rooms = await localAdmin.getUrlRoomsFromSameWorld("https://play.test/~/lobby.wam");
            expect(rooms).toMatchObject([
                { roomUrl: "/~/lobby.wam", wamUrl: "https://storage.test:8443/files/lobby.wam" },
            ]);
        } finally {
            server.close();
            internalBase.mockReset();
            storageBase.mockReset();
        }
    });

    it.each([
        [undefined, "https://storage.test/files/maps"],
        ["/internal/", "https://storage.test/internal/maps"],
    ])("resolves the map list against configured storage with internal base %s", async (internal, expected) => {
        internalBase.mockReturnValue(internal);
        const get = vi.spyOn(axios, "get").mockResolvedValue({ data: { version: "1", maps: {} } });
        try {
            await localAdmin.getUrlRoomsFromSameWorld("https://play.test/~/lobby.wam");
            expect(get).toHaveBeenCalledWith(expected, { headers: { "X-Forwarded-Host": "storage.test" } });
        } finally {
            internalBase.mockReset();
            get.mockRestore();
        }
    });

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
            expect(get).toHaveBeenCalledWith("http://internal.test/maps", { headers: {} });
            await localAdmin.getUrlRoomsFromSameWorld("http://pusher.test/~/entry.wam");
            expect(get).toHaveBeenLastCalledWith("http://internal.test/maps", {
                headers: { "X-Forwarded-Host": "pusher.test" },
            });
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
