import { afterEach, describe, expect, it, vi } from "vitest";
import { mock } from "vitest-mock-extended";
import type { AdminRoomMessage, RoomsList } from "@workadventure/messages";
import * as environment from "../../src/pusher/enums/EnvironmentVariable";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

vi.mock("../../src/pusher/services/MatrixProvider", () => ({ matrixProvider: {} }));

const getAllClients = vi.hoisted(() => vi.fn());
function back(...ids: string[]) {
    return {
        getRooms: (
            _request: unknown,
            _metadata: unknown,
            _options: unknown,
            done: (err: null, rooms: RoomsList) => void,
        ) => done(null, { roomDescription: ids.map((roomId) => ({ roomId, nbUsers: 1 })) }),
    };
}

const sent = vi.hoisted(() => ({ messages: [] as AdminRoomMessage[] }));
const getUrlRoomsFromSameWorld = vi.hoisted(() => vi.fn());
vi.mock("../../src/pusher/services/ApiClientRepository", () => ({
    apiClientRepository: {
        getAllClients,
        getClient: () =>
            Promise.resolve({
                sendAdminMessageToRoom: (message: AdminRoomMessage) => {
                    sent.messages.push(message);
                },
            }),
    },
}));
vi.mock("../../src/pusher/services/AdminService", () => ({
    adminService: { getUrlRoomsFromSameWorld },
}));

import { SocketManager, sameOriginJoinUrl } from "../../src/pusher/services/SocketManager";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";

const ROOM = "https://play.test/~/office.wam";

const admin = () =>
    mock<PusherWebSocket>({
        getUserData: vi.fn().mockReturnValue({
            tags: ["admin"],
            roomId: ROOM,
            name: "Claire",
            characterTextures: [{ id: "body1", url: "body1.png" }],
        }),
    });

const sendToWorld = () =>
    new SocketManager().emitPlayGlobalMessage(admin(), {
        content: "hello world",
        type: "message",
        broadcastToWorld: true,
        joinUrl: "",
    });

describe("SocketManager.emitPlayGlobalMessage", () => {
    afterEach(() => {
        vi.restoreAllMocks();
        vi.clearAllMocks();
        sent.messages = [];
    });

    it("sends a world broadcast to the absolute URL of rooms listed as relative paths", async () => {
        getAllClients.mockResolvedValue([back(ROOM), back("https://play.test/~/lobby.wam")]);
        getUrlRoomsFromSameWorld.mockResolvedValue([
            { name: "office", roomUrl: "/~/office.wam" },
            { name: "lobby", roomUrl: "/~/lobby.wam" },
        ]);

        await sendToWorld();

        expect(sent.messages.map((message) => message.roomId)).toEqual([
            "https://play.test/~/office.wam",
            "https://play.test/~/lobby.wam",
        ]);
    });

    it("addresses each active local alias once across backs without crossing origins or map boundaries", async () => {
        const literal = "https://play.test/~/Lobby(2).wam";
        const encoded = "https://play.test/~/Lobby%282%29.wam";
        const plus = "https://play.test/~/Team+1.wam";
        getAllClients.mockResolvedValue([
            back(literal, "https://other.test/~/Lobby(2).wam", "https://play.test/_/global/maps.test/~/Lobby(2).wam"),
            back("https://play.test/~/maps%2Fsecret.wam", "malformed", "https://play.test:8000/~/Team+1.wam"),
            back(
                encoded,
                literal,
                plus,
                "https://play.test/~/Team%201.wam",
                "https://play.test/~/Lobby%25282%2529.wam",
            ),
        ]);
        getUrlRoomsFromSameWorld.mockResolvedValue([
            { roomUrl: "/~/Lobby%282%29.wam" },
            { roomUrl: "/~/Team%2B1.wam" },
            { roomUrl: "/~/empty.wam" },
            { roomUrl: "/~/maps/secret.wam" },
        ]);

        await sendToWorld();

        expect(sent.messages.map((message) => message.roomId)).toEqual([literal, encoded, plus]);
    });

    it("keeps rooms on responsive backs available when another back fails", async () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const failure = new Error("back unavailable");
        getAllClients.mockResolvedValue([
            {
                getRooms: () => {
                    throw failure;
                },
            },
            back(ROOM),
        ]);
        getUrlRoomsFromSameWorld.mockResolvedValue([{ roomUrl: "/~/office.wam" }]);

        await sendToWorld();

        expect(sent.messages.map((message) => message.roomId)).toEqual([ROOM]);
        expect(warn).toHaveBeenCalledWith(expect.any(String), failure);
    });

    it("sends one message per resolved admin room URL", async () => {
        vi.spyOn(environment, "ADMIN_API_URL", "get").mockReturnValue("https://admin.test");
        getUrlRoomsFromSameWorld.mockResolvedValue([
            { name: "room2", roomUrl: "https://play.test/@/team/world/room2" },
            { name: "alias", roomUrl: "/@/team/world/room2" },
        ]);

        await sendToWorld();

        expect(getAllClients).not.toHaveBeenCalled();
        expect(sent.messages.map((message) => message.roomId)).toEqual(["https://play.test/@/team/world/room2"]);
    });

    it("sends a room message to the sender's room", async () => {
        await new SocketManager().emitPlayGlobalMessage(admin(), {
            content: "hello",
            type: "message",
            broadcastToWorld: false,
            joinUrl: "/~/office.wam#moveTo=Auditorium",
        });

        expect(getUrlRoomsFromSameWorld).not.toHaveBeenCalled();
        expect(sent.messages.map((message) => message.roomId)).toEqual([ROOM]);
        expect(sent.messages[0]).toMatchObject({
            senderName: "Claire",
            senderTextures: [{ id: "body1", url: "body1.png" }],
            broadcastToWorld: false,
            joinUrl: "https://play.test/~/office.wam#moveTo=Auditorium",
        });
    });

    it("only keeps places on the sender's origin", () => {
        expect(sameOriginJoinUrl("https://play.test/~/hall.wam#moveTo=A", ROOM)).toBe(
            "https://play.test/~/hall.wam#moveTo=A",
        );
        expect(sameOriginJoinUrl("https://evil.test/~/hall.wam", ROOM)).toBe("");
        expect(sameOriginJoinUrl("javascript:alert(1)", ROOM)).toBe("");
        expect(sameOriginJoinUrl("", ROOM)).toBe("");
    });
});
