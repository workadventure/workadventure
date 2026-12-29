import { once } from "node:events";
import express from "express";
import { expect, it, vi } from "vitest";
import { AdminController } from "../../src/pusher/controllers/AdminController";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => ({ ADMIN_API_TOKEN: "fixture" }));
const getClient = vi.hoisted(() => vi.fn());
vi.mock("../../src/pusher/services/ApiClientRepository", () => ({ apiClientRepository: { getClient } }));

it.each(["message", "capacity"])("delivers a %s once per room in each POST", async (type) => {
    getClient.mockClear();
    const deliveries: string[] = [];
    const record =
        (kind: string) =>
        ({ roomId }: { roomId: string }, done: () => void) => {
            deliveries.push(kind + ":" + roomId);
            done();
        };
    getClient.mockResolvedValue({
        sendAdminMessageToRoom: record("message"),
        sendWorldFullWarningToRoom: record("capacity"),
    });
    const app = express();
    app.use(express.json());
    new AdminController(app, 1024);
    const server = app.listen(0, "127.0.0.1");
    try {
        await once(server, "listening");
        const address = server.address();
        if (!address || typeof address === "string") throw new Error("Missing HTTP listener");
        const post = (body: unknown) =>
            fetch(`http://127.0.0.1:${address.port}/message`, {
                method: "POST",
                headers: { authorization: "fixture", "content-type": "application/json" },
                body: JSON.stringify(body),
            });
        const notice = { type, text: "Notice", targets: ["lobby", "hall", "lobby"] };
        const invalid = [{ targets: ["lobby", null] }, { type: "unknown" }, { text: 1 }];
        const responses = await Promise.all(invalid.map((fields) => post({ ...notice, ...fields })));
        expect(responses.map((response) => response.status)).toEqual([400, 400, 400]);
        expect(getClient).not.toHaveBeenCalled();
        const deliver = async () => {
            expect((await post(notice)).status).toBe(200);
            expect(deliveries.splice(0)).toEqual([type + ":lobby", type + ":hall"]);
        };
        await deliver();
        await deliver();
    } finally {
        server.close();
    }
});
