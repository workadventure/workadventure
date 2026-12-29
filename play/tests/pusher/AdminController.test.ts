import { once } from "node:events";
import type { Server } from "node:http";
import { ExternalModuleMessage } from "@workadventure/messages";
import express from "express";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AdminController } from "../../src/pusher/controllers/AdminController";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => ({ ADMIN_API_TOKEN: "fixture" }));
const getClient = vi.hoisted(() => vi.fn());
vi.mock("../../src/pusher/services/ApiClientRepository", () => ({ apiClientRepository: { getClient } }));

let server: Server;
let base: string;

beforeEach(async () => {
    getClient.mockReset();
    const app = express();
    app.use(express.json());
    new AdminController(app, 1024);
    server = app.listen(0, "127.0.0.1");
    await once(server, "listening");
    const address = server.address();
    if (!address || typeof address === "string") throw new Error("Missing HTTP listener");
    base = `http://127.0.0.1:${address.port}`;
});

afterEach(() => {
    server.close();
});

function post(path: string, body: unknown) {
    return fetch(base + path, {
        method: "POST",
        headers: { authorization: "fixture", "content-type": "application/json" },
        body: JSON.stringify(body),
    });
}

it("validates room refresh before selecting a back", async () => {
    const refresh = vi.fn((_message, done) => done(null));
    getClient.mockResolvedValue({ sendRefreshRoomPrompt: refresh });
    const responses = await Promise.all([{}, { roomId: 5 }, { roomId: "" }].map((body) => post("/room/refresh", body)));
    expect(responses.every((response) => response.status === 400)).toBe(true);
    expect(getClient).not.toHaveBeenCalled();
    expect((await post("/room/refresh", { roomId: "lobby" })).status).toBe(200);
    expect(refresh).toHaveBeenCalledWith({ roomId: "lobby" }, expect.any(Function));
});

const event = { roomId: "lobby", moduleId: "calendar", recipientUuid: "alice" };
const external = (data: unknown) => post("/external-module/event", { data });

it("rejects incomplete external module events before dispatch", async () => {
    getClient.mockResolvedValue({ dispatchExternalModuleMessage: (_message: unknown, done: () => void) => done() });
    const invalid = [null, { ...event, message: "text" }];
    const missing = await external(event);
    expect(missing.status).toBe(400);
    expect(await missing.json()).toEqual({ cause: "Incorrect message parameter" });
    const badIds = Object.keys(event).flatMap((key) =>
        [undefined, 42, ""].map((value) => ({ ...event, [key]: value, message: null })),
    );
    const responses = await Promise.all([...invalid, ...badIds].map(external));
    expect(responses.every((response) => response.status === 400)).toBe(true);
    expect(getClient).not.toHaveBeenCalled();
});

it.each([{ message: { title: "draft" } }, { message: [1, { flags: [true, null] }] }, { message: null }])(
    "preserves external module payload $message through protobuf",
    async ({ message }) => {
        const data = { ...event, message };
        const dispatch = vi.fn((request: ExternalModuleMessage, done: () => void) => {
            expect(ExternalModuleMessage.decode(ExternalModuleMessage.encode(request).finish())).toEqual(data);
            done();
        });
        getClient.mockResolvedValue({ dispatchExternalModuleMessage: dispatch });
        expect((await external(data)).status).toBe(200);
        expect(getClient).toHaveBeenCalledWith("lobby", 1024);
        expect(dispatch).toHaveBeenCalledOnce();
    },
);

it("distinguishes delivery failures from invalid requests", async () => {
    getClient.mockRejectedValue(new Error("back unavailable"));
    expect((await post("/room/refresh", { roomId: "lobby" })).status).toBe(503);
    const response = await external({ ...event, message: null });
    expect(response.status).toBe(500);
    expect(await response.json()).toEqual({ cause: "External module delivery incomplete" });
});

it.each(["message", "capacity"])("delivers a %s once per room in each POST", async (type) => {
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
    const notice = { type, text: "Notice", targets: ["lobby", "hall", "lobby"] };
    const invalid = [{ targets: ["lobby", ""] }, { targets: ["lobby", null] }, { type: "unknown" }, { text: 1 }];
    const responses = await Promise.all(invalid.map((fields) => post("/message", { ...notice, ...fields })));
    expect(responses.every((response) => response.status === 400)).toBe(true);
    expect(getClient).not.toHaveBeenCalled();
    const deliver = async () => {
        expect((await post("/message", notice)).status).toBe(200);
        expect(deliveries.splice(0)).toEqual([type + ":lobby", type + ":hall"]);
    };
    await deliver();
    await deliver();
});
