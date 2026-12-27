import type { Server } from "node:http";
import type { AddressInfo } from "node:net";
import express from "express";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));
vi.mock("../../src/pusher/services/AdminService", () => ({
    adminService: { getCapabilities: () => Promise.resolve({}) },
}));

import { FrontController } from "../../src/pusher/controllers/FrontController";

describe("FrontController room URLs", () => {
    let server: Server;
    let origin: string;

    beforeAll(() => {
        const app = express();
        app.use(express.urlencoded());
        new FrontController(app, {
            getIndexTemplate: () => "url={{{url}}} authToken={{{authToken}}}",
            registerStaticRoutes: () => {},
        });
        server = app.listen(0);
        origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    });

    afterAll(() => {
        server.close();
    });

    it.each([
        ["/%40/org/world/room", "/@/org/world/room"],
        ["/%7E/maps/areas.wam", "/~/maps/areas.wam"],
        ["/%7e/maps/areas.wam", "/~/maps/areas.wam"],
        // The rest of the URL is neither decoded nor encoded again
        [
            "/%40/a%20b/%C3%A9%2Fc/%40/%2540?x=%40&y=a+b%26&z={50%}",
            "/@/a%20b/%C3%A9%2Fc/%40/%2540?x=%40&y=a+b%26&z={50%}",
        ],
        // The redirect stays on this server
        ["/%40//evil.example/a", "/@//evil.example/a"],
        ["/%40/%2F%2Fevil.example", "/@/%2F%2Fevil.example"],
    ])("redirects %s to %s", async (path, location) => {
        const response = await fetch(origin + path, { redirect: "manual" });

        expect(response.status).toBe(307);
        expect(response.headers.get("location")).toBe(location);
        // No redirect loop
        expect((await fetch(origin + location, { redirect: "manual" })).status).toBe(200);
    });

    it("keeps the auth token posted to an encoded room URL", async () => {
        const response = await fetch(`${origin}/%40/org/world/room?a=1`, {
            method: "POST",
            body: new URLSearchParams({ authToken: "secret" }),
        });

        expect(response.status).toBe(200);
        expect(await response.text()).toBe(`url=${origin}/@/org/world/room?a=1 authToken=secret`);
    });

    it.each(["/%2540/org/world/room", "//%40/org/world/room"])("does not redirect %s", async (path) => {
        expect((await fetch(origin + path, { redirect: "manual" })).status).toBe(404);
    });
});
