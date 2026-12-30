import { once } from "node:events";
import type { Server } from "node:http";
import express from "express";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { MatrixRoomAreaController } from "../../src/pusher/controllers/MatrixRoomAreaController";
import { SwaggerController } from "../../src/pusher/controllers/SwaggerController";

const matrix = vi.hoisted(() => ({
    requireAreaRoom: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
    createRoomForArea: vi.fn(),
    changeRoomName: vi.fn(),
    deleteRoom: vi.fn(),
}));
vi.mock("../../src/pusher/enums/EnvironmentVariable", () => ({ MAP_STORAGE_API_TOKEN: "fixture" }));
vi.mock("../../src/pusher/services/MatrixProvider", () => ({ matrixProvider: matrix }));
vi.mock("../../src/pusher/services/SwaggerGenerator", () => ({ default: { definitions: () => ({}) } }));

const property = { type: "matrixRoomPropertyData", id: "area", displayName: "Office", shouldOpenAutomatically: false };
let server: Server;
let base: string;
const errors = vi.fn();

beforeEach(async () => {
    vi.clearAllMocks();
    const app = express();
    app.use(express.json());
    new MatrixRoomAreaController(app);
    new SwaggerController(app);
    app.use((error: Error, _req: express.Request, res: express.Response, _next: express.NextFunction) => {
        errors(error);
        if (!res.headersSent) res.sendStatus(500);
    });
    server = app.listen(0, "127.0.0.1");
    await once(server, "listening");
    const address = server.address();
    if (!address || typeof address === "string") throw new Error("Missing HTTP listener");
    base = `http://127.0.0.1:${address.port}`;
});

afterEach(() => {
    server.close();
});

function change(method: string, body: unknown) {
    return fetch(base + "/roomArea", {
        method,
        headers: { authorization: "fixture", "content-type": "application/json" },
        body: JSON.stringify(body),
    });
}

it.each(["POST", "PATCH", "DELETE"])("answers an invalid %s once without a Matrix call", async (method) => {
    const response = await change(method, { ...property, serverData: { matrixRoomId: null } });
    expect(response.status).toBe(400);
    expect(await response.text()).toBe(method === "POST" ? "Invalid Request Body" : "Invalid request body");
    expect(errors).not.toHaveBeenCalled();
    expect(matrix.createRoomForArea).not.toHaveBeenCalled();
    expect(matrix.changeRoomName).not.toHaveBeenCalled();
    expect(matrix.deleteRoom).not.toHaveBeenCalled();
});

it.each(["PATCH", "DELETE"])("rejects an unregistered room before %s", async (method) => {
    matrix.requireAreaRoom.mockRejectedValueOnce(new Error("Missing registration"));
    const response = await change(method, { ...property, serverData: { matrixRoomId: "!unknown:test" } });
    expect(response.status).toBe(500);
    expect(matrix.changeRoomName).not.toHaveBeenCalled();
    expect(matrix.deleteRoom).not.toHaveBeenCalled();
});

it("creates, renames and removes the provisioned room only", async () => {
    matrix.createRoomForArea.mockResolvedValue("!office:test");
    const response = await change("POST", { ...property, extra: 1 });
    expect(response.status).toBe(201);
    const room = await response.json();
    expect(room).toEqual({ ...property, serverData: { matrixRoomId: "!office:test" } });
    expect((await change("PATCH", property)).status).toBe(200);
    expect((await change("DELETE", property)).status).toBe(204);
    expect((await change("PATCH", { ...room, displayName: "Lobby" })).status).toBe(200);
    expect((await change("DELETE", room)).status).toBe(204);
    expect(matrix.changeRoomName.mock.calls).toEqual([["!office:test", "Lobby"]]);
    expect(matrix.deleteRoom.mock.calls).toEqual([["!office:test"]]);
});

it("publishes the room property schema and the three operations", async () => {
    const spec = await (await fetch(base + "/openapi/pusher")).json();
    const operations = spec.paths["/roomArea"];
    expect(operations.post.responses["201"]).toBeDefined();
    expect(operations.patch.responses["200"]).toBeDefined();
    expect(operations.delete.responses["204"]).toBeDefined();
    expect(spec.components.schemas.MatrixRoomPropertyData.required).toContain("shouldOpenAutomatically");
});
