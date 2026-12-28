import { EventEmitter } from "events";
import { describe, expect, it, vi } from "vitest";
import type { PusherToBackMessage } from "@workadventure/messages";
import { ConnectToRoomMessage, JoinRoomMessage, VariableMessage } from "@workadventure/messages";
import type { UserSocket } from "../src/Model/User";

const { socketManagerMock } = vi.hoisted(() => ({
    socketManagerMock: {
        handleConnectToRoom: vi.fn(),
        handleJoinRoom: vi.fn(),
        handleVariableEvent: vi.fn(),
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
