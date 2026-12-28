import type { AddressInfo } from "node:net";
import express, { type NextFunction, type Request, type Response } from "express";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { MapListService } from "../../Services/MapListService";
import type { FileSystemInterface, PrepareWamDeletion } from "../FileSystemInterface";

const services = vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
    process.env.USE_DOMAIN_NAME_IN_PATH = "true";
    return {
        notify: vi.fn(),
        cleanup: vi.fn<(url: string, options: { data: { serverData: { matrixRoomId: string } } }) => Promise<void>>(),
        cache: vi.fn(),
    };
});
vi.mock("../../Services/Authentication", () => ({
    passportAuthenticator: (_req: Request, _res: Response, next: NextFunction) => next(),
}));
vi.mock("../../Services/UploadDetector", () => ({ uploadDetector: { delete: services.notify } }));
vi.mock("../../Services/axiosInstance", () => ({ _axios: { delete: services.cleanup } }));
import { mapsManager } from "../../MapsManager";
import { UploadController } from "../UploadController";

const folder = "tenant.test/My maps/";
const first = folder + "floor/a #1.wam";
const second = folder + "b.wam";

function wam(...rooms: string[]) {
    return JSON.stringify({
        version: "1.0.0",
        mapUrl: "./a.tmj",
        entities: {},
        entityCollections: [],
        areas: [
            {
                id: "area",
                name: "Area",
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                visible: true,
                properties: rooms.map((id, index) => ({
                    id: String(index),
                    type: "matrixRoomPropertyData",
                    displayName: id,
                    shouldOpenAutomatically: false,
                    resourceUrl: "https://play.test/roomArea",
                    serverData: { matrixRoomId: id },
                })),
            },
        ],
    });
}

async function request(deleteFiles: FileSystemInterface["deleteFiles"], survivingMap = wam("!shared:d")) {
    const app = express();
    const files = {
        deleteFiles,
        readFileAsString: vi.fn((key: string) =>
            Promise.resolve(
                key === first ? wam("!a:d", "!shared:d") : key === second ? wam("!a:d", "!b:d") : survivingMap,
            ),
        ),
        listFiles: vi.fn().mockResolvedValue(["copy.wam"]),
    } as unknown as FileSystemInterface;
    new UploadController(app, files, { generateCacheFile: services.cache } as unknown as MapListService);
    const server = app.listen(0, "127.0.0.1");
    try {
        await new Promise<void>((resolve) => {
            server.once("listening", resolve);
        });
        const url = "http://127.0.0.1:" + (server.address() as AddressInfo).port + "/My%20maps/?ignored=yes";
        const response = await fetch(url, {
            method: "DELETE",
            headers: { "x-map-storage-host": "tenant.test", "x-forwarded-prefix": "/maps" },
        });
        return response.status;
    } finally {
        server.close();
    }
}

afterEach(() => {
    vi.restoreAllMocks();
    vi.resetAllMocks();
});

describe("directory DELETE", () => {
    it("notifies exact public WAM URLs and cleans up only unreferenced rooms despite a failed hook", async () => {
        services.cleanup.mockRejectedValueOnce(new Error("unavailable")).mockResolvedValue(undefined);
        const clear = vi.spyOn(mapsManager, "clearAfterUpload");
        const status = await request(async (path, prepare?: PrepareWamDeletion) => {
            expect(path).toBe(folder);
            (await prepare?.(first))?.();
            (await prepare?.(second))?.();
        });
        expect(status).toBe(204);
        expect(clear.mock.calls).toEqual([[first], [second]]);
        expect(services.cache).toHaveBeenCalledWith("tenant.test");
        expect(services.notify.mock.calls).toEqual([
            ["http://tenant.test/maps/My%20maps/floor/a%20%231.wam"],
            ["http://tenant.test/maps/My%20maps/b.wam"],
        ]);
        expect(services.cleanup.mock.calls.map(([, options]) => options.data.serverData.matrixRoomId)).toEqual([
            "!a:d",
            "!b:d",
        ]);
    });

    it("finalizes only confirmed files on partial failure and releases the reservation", async () => {
        const status = await request(async (_path, prepare) => {
            (await prepare?.(first))?.();
            await prepare?.(second);
            throw new Error("partial");
        });
        expect(status).toBe(500);
        expect(services.notify).toHaveBeenCalledOnce();
        expect(services.cleanup).toHaveBeenCalledOnce();
        const release = mapsManager.reserveDeletion(folder);
        expect(release).toBeDefined();
        release?.();
    });

    it("keeps Matrix rooms when a surviving map cannot be checked", async () => {
        const status = await request(async (_path, prepare) => {
            (await prepare?.(first))?.();
        }, "{");
        expect(status).toBe(204);
        expect(services.notify).toHaveBeenCalledOnce();
        expect(services.cleanup).not.toHaveBeenCalled();
    });

    it("returns conflict before touching storage for overlapping operations", async () => {
        const release = mapsManager.reserveDeletion(first);
        try {
            const remove = vi.fn().mockResolvedValue(undefined);
            expect(await request(remove)).toBe(409);
            expect(remove).not.toHaveBeenCalled();
        } finally {
            release?.();
        }
    });
});
