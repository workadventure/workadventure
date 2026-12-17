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
vi.mock("../../Services/UploadDetector", () => ({ uploadDetector: {} }));
vi.mock("../../MapsManager", () => ({ mapsManager: {} }));
vi.mock("../../Services/axiosInstance", () => ({ _axios: {} }));
vi.mock("p-limit", () => ({
    default: () => Object.assign(vi.fn(), { activeCount: 0, pendingCount: 0 }),
}));

describe("UploadController", () => {
    it.each(["put", "patch"] as const)(
        "keys the %s limiter by storage path throughout its lifetime",
        async (method) => {
            const register = () => vi.fn<(_path: string | RegExp, ...handlers: RequestHandler[]) => void>();
            const app = { put: register(), patch: register(), post: register(), get: register(), delete: register() };
            const controller = new UploadController(
                app as unknown as Express,
                {} as FileSystemInterface,
                {} as MapListService,
            );
            const limiters = controller["uploadLimiter"];
            const lookup = vi.spyOn(limiters, "get");
            const insert = vi.spyOn(limiters, "set");
            const remove = vi.spyOn(limiters, "delete");
            const handler = app[method].mock.calls[0].at(-1) as RequestHandler;
            const req = {
                path: "/map.wam",
                hostname: "world.test",
                headers: {},
                is: () => false,
            } as unknown as Request;

            handler(req, {} as Response, vi.fn());
            await vi.waitFor(() => expect(remove).toHaveBeenCalledWith("world.test/map.wam"));
            expect(insert).toHaveBeenCalledWith("world.test/map.wam", expect.any(Function));
            expect(lookup).toHaveBeenCalledWith("world.test/map.wam");
        },
    );
});
