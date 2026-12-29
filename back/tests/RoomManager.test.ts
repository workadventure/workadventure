import { setImmediate } from "node:timers/promises";
import { EventEmitter } from "events";
import { asError } from "catch-unknown";
import { describe, expect, it, vi } from "vitest";
import type { PusherToBackMessage } from "@workadventure/messages";
import { ConnectToRoomMessage, JoinRoomMessage, VariableMessage } from "@workadventure/messages";
import type { UserSocket } from "../src/Model/User";

const { socketManagerMock } = vi.hoisted(() => ({
    socketManagerMock: {
        handleConnectToRoom: vi.fn(),
        handleJoinRoom: vi.fn(),
        handleVariableEvent: vi.fn(),
        addVariableListener: vi.fn(),
        addEventListener: vi.fn(),
        readVariable: vi.fn(),
        saveVariable: vi.fn(),
        leaveRoom: vi.fn(),
        getWorlds: vi.fn(),
        forceRemoveRoom: vi.fn(),
    },
}));
vi.mock("../src/Services/SocketManager", () => ({ socketManager: socketManagerMock }));
vi.mock("../src/Services/MapStorageClient", () => ({
    getMapStorageClient: () => ({
        handleClearAfterUpload: (_request: unknown, done: () => void) => done(),
    }),
}));

import { roomManager } from "../src/RoomManager";

describe.each([
    { method: "listenVariable", register: socketManagerMock.addVariableListener },
    { method: "listenEvent", register: socketManagerMock.addEventListener },
] as const)("RoomManager.$method", ({ method, register }) => {
    function start() {
        const stream = Object.assign(new EventEmitter(), { cancelled: false, end: vi.fn() });
        const call = stream as unknown as Parameters<typeof roomManager.listenVariable>[0] &
            Parameters<typeof roomManager.listenEvent>[0];
        roomManager[method](call);
        return stream;
    }

    it("reports a failed registration as an RPC error", async () => {
        register.mockRejectedValueOnce(new Error("room load failed"));
        const stream = start();
        const onError = vi.fn();
        stream.once("error", onError);
        await setImmediate();
        expect(onError).toHaveBeenCalledWith(expect.objectContaining({ details: "Could not subscribe to room" }));
        expect(stream.end).not.toHaveBeenCalled();
    });
});

describe("RoomManager variables", () => {
    it.each([
        { value: undefined, stored: "" },
        { value: null, stored: "null" },
        { value: "", stored: '""' },
    ])("round-trips $value through the room storage format", async ({ value, stored }) => {
        const request = { room: "room", name: "state" };
        const saveCall = { request: { ...request, value } } as Parameters<typeof roomManager.saveVariable>[0];
        socketManagerMock.saveVariable.mockResolvedValue(undefined);
        await new Promise<void>((resolve, reject) => {
            roomManager.saveVariable(saveCall, (error) => (error ? reject(asError(error)) : resolve()));
        });
        expect(socketManagerMock.saveVariable).toHaveBeenLastCalledWith("room", "state", stored);
        socketManagerMock.readVariable.mockResolvedValue(stored);
        const result = await new Promise<unknown>((resolve, reject) => {
            roomManager.readVariable({ request } as Parameters<typeof roomManager.readVariable>[0], (error, data) =>
                error ? reject(asError(error)) : resolve(data),
            );
        });
        expect(result).toBe(value);
    });
});

describe("RoomManager map notifications", () => {
    it.each(["handleMapStorageUploadMapDetected", "handleMapStorageDeleteMapDetected"] as const)(
        "%s matches the WAM file across URL spellings and keeps other rooms open",
        async (method) => {
            const wamUrl = "https://maps.test/office/floor.wam";
            const rooms = [
                wamUrl,
                wamUrl + "?version=2#start",
                "https://MAPS.test:443/office/%66loor.wam",
                "https://other.test/office/floor.wam",
                "https://maps.test:8443/office/floor.wam",
                "https://maps.test/office%2Ffloor.wam",
                "https://maps.test/office/floor.wam.bak",
                undefined,
            ].map((url, index) => ({
                roomUrl: "room-" + index,
                wamUrl: url,
                sendRefreshRoomMessageToUsers: vi.fn(),
                sendMapDeletedMessageToUsers: vi.fn(),
                markWamReplaced: vi.fn(),
            }));
            socketManagerMock.getWorlds.mockReturnValue(
                new Map(rooms.map((room) => [room.roomUrl, Promise.resolve(room)])),
            );
            socketManagerMock.forceRemoveRoom.mockClear();
            const error = await new Promise<unknown>((resolve) => {
                const call = { request: { wamUrl } } as Parameters<(typeof roomManager)[typeof method]>[0];
                roomManager[method](call, resolve);
            });
            expect(error).toBeNull();
            const deleted = method === "handleMapStorageDeleteMapDetected";
            rooms.forEach((room, index) => {
                expect(room.sendRefreshRoomMessageToUsers).toHaveBeenCalledTimes(!deleted && index < 3 ? 1 : 0);
                expect(room.markWamReplaced).toHaveBeenCalledTimes(!deleted && index < 3 ? 1 : 0);
                expect(room.sendMapDeletedMessageToUsers).toHaveBeenCalledTimes(deleted && index < 3 ? 1 : 0);
            });
            expect(socketManagerMock.forceRemoveRoom.mock.calls).toEqual(
                deleted ? [["room-0"], ["room-1"], ["room-2"]] : [],
            );
        },
    );
});

describe("RoomManager.connectToRoom", () => {
    it("processes messages still queued when the stream ends before leaving the room", async () => {
        const room = { roomUrl: "room" };
        const user = { name: "user" };
        socketManagerMock.handleConnectToRoom.mockResolvedValue(room);
        socketManagerMock.handleJoinRoom.mockResolvedValue(user);
        let resolveVariable: () => void = () => {};
        const events: string[] = [];
        socketManagerMock.handleVariableEvent.mockImplementation(
            () =>
                new Promise<void>((resolve) => {
                    resolveVariable = () => {
                        events.push("variable");
                        resolve();
                    };
                }),
        );
        socketManagerMock.leaveRoom.mockImplementation(() => events.push("leaveRoom"));

        const call = Object.assign(new EventEmitter(), {
            writable: true,
            write: vi.fn(),
            end: vi.fn(() => {
                call.writable = false;
            }),
        });
        roomManager.connectToRoom(call as unknown as UserSocket);

        const send = (message: PusherToBackMessage["message"]) => call.emit("data", { message });
        send({ $case: "connectToRoomMessage", connectToRoomMessage: ConnectToRoomMessage.fromPartial({}) });
        send({ $case: "joinRoomMessage", joinRoomMessage: JoinRoomMessage.fromPartial({}) });
        send({ $case: "variableMessage", variableMessage: VariableMessage.fromPartial({ name: "foo" }) });
        call.emit("end");

        await vi.waitFor(() => expect(socketManagerMock.handleVariableEvent).toHaveBeenCalled());
        expect(socketManagerMock.handleVariableEvent).toHaveBeenCalledWith(room, user, expect.anything());
        expect(socketManagerMock.leaveRoom).not.toHaveBeenCalled();

        resolveVariable();
        await vi.waitFor(() => expect(socketManagerMock.leaveRoom).toHaveBeenCalledWith(room, user));
        expect(events).toEqual(["variable", "leaveRoom"]);
        expect(call.end).toHaveBeenCalledOnce();
    });
});
