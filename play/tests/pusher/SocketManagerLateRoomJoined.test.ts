import { EventEmitter } from "events";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mock } from "vitest-mock-extended";

const { captureExceptionMock } = vi.hoisted(() => ({
    captureExceptionMock: vi.fn(),
}));

vi.mock("@sentry/node", () => ({
    captureException: captureExceptionMock,
}));

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

import { SocketManager } from "../../src/pusher/services/SocketManager";
import { apiClientRepository } from "../../src/pusher/services/ApiClientRepository";
import { analyticsTimedEventTracker } from "../../src/pusher/services/AnalyticsTimedEventTracker";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";
import type { PusherRoom } from "../../src/pusher/models/PusherRoom";

describe("SocketManager late roomJoinedMessage after disconnect", () => {
    afterEach(() => {
        vi.restoreAllMocks();
        captureExceptionMock.mockReset();
    });

    it.each([
        { label: "disconnecting", isDisconnecting: true, isPermanentlyDisconnected: false },
        { label: "permanently disconnected", isDisconnecting: false, isPermanentlyDisconnected: true },
    ])(
        "does not open analytics session when roomJoinedMessage arrives while $label",
        async ({ isDisconnecting, isPermanentlyDisconnected }) => {
            const stream = new EventEmitter() as EventEmitter & { write: ReturnType<typeof vi.fn>; end: ReturnType<typeof vi.fn> };
            stream.write = vi.fn();
            stream.end = vi.fn();

            vi.spyOn(apiClientRepository, "getClient").mockResolvedValue({
                connectToRoom: () => stream,
            } as unknown as Awaited<ReturnType<typeof apiClientRepository.getClient>>);

            const openSpy = vi.spyOn(analyticsTimedEventTracker, "open").mockImplementation(() => true);

            const manager = new SocketManager();
            vi.spyOn(manager, "getOrCreateRoom").mockResolvedValue(mock<PusherRoom>());
            const handleViewportSpy = vi.spyOn(manager, "handleViewport");

            const socketData = {
                roomId: "https://play.test/@/org/world/room",
                userUuid: "user",
                tabId: "tab-1",
                joinedRoom: false,
                spaces: new Set<string>(),
                currentChatRoomArea: [],
                viewport: { top: 0, bottom: 100, left: 0, right: 100 },
                userId: undefined as number | undefined,
                spaceUserId: undefined as string | undefined,
            };

            const sendSpy = vi.fn();
            const socket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue(socketData),
                isDisconnecting: vi.fn().mockReturnValue(false),
                isPermanentlyDisconnected: vi.fn().mockReturnValue(false),
                send: sendSpy,
            });

            await manager.handleConnectToRoom(socket);

            socket.isDisconnecting.mockReturnValue(isDisconnecting);
            socket.isPermanentlyDisconnected.mockReturnValue(isPermanentlyDisconnected);

            stream.emit("data", {
                message: {
                    $case: "roomJoinedMessage",
                    roomJoinedMessage: { currentUserId: 1 },
                },
            });

            expect(openSpy).not.toHaveBeenCalled();
            expect(handleViewportSpy).not.toHaveBeenCalled();
            expect(captureExceptionMock).not.toHaveBeenCalled();
            expect(sendSpy).not.toHaveBeenCalled();
            expect(socketData.userId).toBeUndefined();
            expect(socketData.spaceUserId).toBeUndefined();
        },
    );
});
