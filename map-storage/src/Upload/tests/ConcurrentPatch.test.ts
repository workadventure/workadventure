import { once } from "node:events";
import type { AddressInfo } from "node:net";
import express, { type NextFunction, type Request, type Response } from "express";
import { expect, it, vi } from "vitest";
import type { MapListService } from "../../Services/MapListService";
import type { FileSystemInterface } from "../FileSystemInterface";

vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
    process.env.USE_DOMAIN_NAME_IN_PATH = "true";
});
vi.mock("../../Services/Authentication", () => ({
    passportAuthenticator: (_req: Request, _res: Response, next: NextFunction) => next(),
}));
vi.mock("../../Services/UploadDetector", () => ({ uploadDetector: { refresh: vi.fn().mockResolvedValue(undefined) } }));
import { UploadController } from "../UploadController";

it("serializes patches to the same tenant map across encoded path aliases", async () => {
    const app = express();
    app.use(express.json());
    let unblockRead: () => void;
    const secondDispatched = new Promise<void>((resolve) => {
        unblockRead = resolve;
    });
    app.use((req, _res, next) => {
        next();
        if (req.path === "/floor.wam") {
            setImmediate(unblockRead);
        }
    });

    let content = JSON.stringify({
        version: "2.1.0",
        mapUrl: "./floor.tmj",
        areas: [],
        entities: {},
        entityCollections: [],
    });
    let firstRead: () => void;
    const reading = new Promise<void>((resolve) => {
        firstRead = resolve;
    });
    const files = {
        readFileAsString: async (key: string) => {
            expect(key).toBe("tenant.test/floor.wam");
            const snapshot = content;
            firstRead();
            await secondDispatched;
            return snapshot;
        },
        writeStringAsFile: (_key: string, value: string) => {
            content = value;
            return Promise.resolve();
        },
    } as unknown as FileSystemInterface;
    new UploadController(app, files, { updateWAMFileInCache: vi.fn() } as unknown as MapListService);
    const server = app.listen(0, "127.0.0.1");
    try {
        await once(server, "listening");
        const base = "http://127.0.0.1:" + (server.address() as AddressInfo).port;
        const patch = (path: string, field: string) =>
            fetch(base + path, {
                method: "PATCH",
                headers: { "content-type": "application/json", "x-map-storage-host": "tenant.test" },
                body: JSON.stringify([{ op: "add", path: "/vendor/" + field, value: true }]),
            });
        const left = patch("/%66loor.wam", "left");
        await reading;
        const responses = await Promise.all([left, patch("/floor.wam", "right")]);
        expect(responses.map(({ status }) => status)).toEqual([200, 200]);
        expect(JSON.parse(content)).toMatchObject({ vendor: { left: true, right: true } });
    } finally {
        server.close();
    }
});
