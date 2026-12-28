import { once } from "node:events";
import express from "express";
import { expect, it, vi } from "vitest";
import { SwaggerController } from "../../src/pusher/controllers/SwaggerController";

const config = vi.hoisted(() => ({ ADMIN_URL: "" }));
vi.mock("../../src/pusher/enums/EnvironmentVariable", () => config);
vi.mock("../../src/pusher/services/SwaggerGenerator", () => ({ default: { definitions: () => ({}) } }));

it.each([
    ["https://admin.example.com:8443/tenant/?foo=bar#view", "admin.example.com:8443", ["https"], "/tenant"],
    ["//admin.example.com/", "admin.example.com", undefined, undefined],
    ["/admin/", undefined, undefined, "/admin"],
    ["http://admin.workadventure.localhost", "admin.workadventure.localhost", ["http"], undefined],
] as const)("uses the public admin address %s in Swagger", async (adminUrl, host, schemes, basePath) => {
    config.ADMIN_URL = adminUrl;
    const app = express();
    new SwaggerController(app);
    const server = app.listen(0, "127.0.0.1");
    try {
        await once(server, "listening");
        const address = server.address();
        if (!address || typeof address === "string") throw new Error("Missing HTTP listener");
        const response = await fetch(`http://127.0.0.1:${address.port}/openapi/admin`);
        expect(response.status).toBe(200);
        const doc = await response.json();
        expect(doc.host).toEqual(host);
        expect(doc.schemes).toEqual(schemes);
        expect(doc.basePath).toEqual(basePath);
    } finally {
        server.close();
    }
});
