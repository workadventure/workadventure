import { setImmediate } from "node:timers/promises";
import type { Express, Request, RequestHandler, Response } from "express";
import { describe, expect, it, vi } from "vitest";
import type { MapListService } from "../../Services/MapListService";
import type { FileSystemInterface } from "../FileSystemInterface";
import { UploadController } from "../UploadController";

vi.mock("../../Enum/EnvironmentVariable", () => ({
    MAX_UNCOMPRESSED_SIZE: 1024,
    USE_DOMAIN_NAME_IN_PATH: true,
}));
vi.mock("../../Services/Authentication", () => ({ passportAuthenticator: vi.fn() }));
vi.mock("../../Services/UploadDetector", () => ({ uploadDetector: { refresh: vi.fn().mockResolvedValue(undefined) } }));
vi.mock("../../MapsManager", () => ({ mapsManager: {} }));
vi.mock("../../Services/axiosInstance", () => ({ _axios: {} }));

describe("UploadController", () => {
    it.each([
        { method: "put", path: "/file.txt", body: { ok: true } },
        {
            method: "patch",
            path: "/map.wam",
            body: [
                { op: "add", path: "/metadata/test", value: 0 },
                { op: "replace", path: "/metadata/test", value: 1 },
            ],
        },
    ] as const)("serializes overlapping $method requests to $path", async ({ method, path, body }) => {
        let active = 0;
        let maxConcurrent = 0;
        let release!: () => void;
        const blocked = new Promise<void>((resolve) => {
            release = resolve;
        });
        const operation = vi.fn(async () => {
            active++;
            maxConcurrent = Math.max(maxConcurrent, active);
            await blocked;
            active--;
        });
        const fileSystem = {
            writeStringAsFile: method === "put" ? operation : vi.fn().mockResolvedValue(undefined),
            readFileAsString: async () => {
                await operation();
                return JSON.stringify({
                    version: "1.0.0",
                    mapUrl: "map",
                    entities: {},
                    entityCollections: [],
                    areas: [],
                });
            },
        };
        const mapListService = { updateWAMFileInCache: vi.fn().mockResolvedValue(undefined) };
        const register = () => vi.fn<(_path: string | RegExp, ...handlers: RequestHandler[]) => void>();
        const app = { put: register(), patch: register(), post: register(), get: register(), delete: register() };
        new UploadController(
            app as unknown as Express,
            fileSystem as unknown as FileSystemInterface,
            mapListService as unknown as MapListService,
        );
        const handler = app[method].mock.calls[0].at(-1) as RequestHandler;
        const req = {
            path,
            hostname: "world.test",
            protocol: "http",
            originalUrl: path,
            url: `http://world.test${path}`,
            headers: {},
            header: () => undefined,
            body,
            is: () => false,
        } as unknown as Request;
        const res = { send: vi.fn(), json: vi.fn() };
        const next = vi.fn();
        const request = () => handler(req, res as unknown as Response, next);

        request();
        await vi.waitFor(() => expect(operation).toHaveBeenCalledTimes(1));
        request();
        await setImmediate();
        expect(operation).toHaveBeenCalledTimes(1);
        release();

        const respond = method === "put" ? res.send : res.json;
        await vi.waitFor(() => expect(respond).toHaveBeenCalledTimes(2));
        if (method === "patch") {
            expect(res.json.mock.calls).toEqual([[{ success: true }], [{ success: true }]]);
        }
        expect(next).not.toHaveBeenCalled();
        expect(operation).toHaveBeenCalledTimes(2);
        expect(maxConcurrent).toBe(1);
    });
});
