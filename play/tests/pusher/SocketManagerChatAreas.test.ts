import { beforeEach, describe, expect, it, vi } from "vitest";
import { mock } from "vitest-mock-extended";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));
const matrix = vi.hoisted(() => ({
    inviteUserToRoom: vi.fn<() => Promise<void>>(),
    promoteUserToModerator: vi.fn<() => Promise<(() => Promise<void>) | undefined>>(),
    kickUserFromRoom: vi.fn<() => Promise<void>>(),
}));
vi.mock("../../src/pusher/services/MatrixProvider", () => ({ matrixProvider: matrix }));

import { SocketManager } from "../../src/pusher/services/SocketManager";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";

function setup() {
    const data = { chatID: "@alice:d", tags: ["admin"] };
    const socket = mock<PusherWebSocket>({ getUserData: vi.fn().mockReturnValue(data) });
    return { manager: new SocketManager(), socket, data };
}

describe("Matrix area membership", () => {
    beforeEach(() => {
        for (const action of Object.values(matrix)) {
            action.mockReset().mockResolvedValue(undefined);
        }
    });

    it("restores a failed temporary grant before inviting the account again", async () => {
        const { manager, socket } = setup();
        const restore = vi
            .fn()
            .mockRejectedValueOnce(new Error("offline"))
            .mockRejectedValueOnce(new Error("offline"))
            .mockResolvedValue(undefined);
        matrix.promoteUserToModerator.mockResolvedValueOnce(restore);
        await manager.handleEnterChatRoomAreaQuery(socket, "!retry:d");
        await manager.leaveChatRoomArea(socket);
        expect(matrix.kickUserFromRoom).toHaveBeenCalledOnce();

        const next = setup();
        next.data.tags = [];
        await expect(manager.handleEnterChatRoomAreaQuery(next.socket, "!retry:d")).rejects.toThrow("offline");
        expect(matrix.inviteUserToRoom).toHaveBeenCalledOnce();
        await manager.handleEnterChatRoomAreaQuery(next.socket, "!retry:d");
        expect(restore).toHaveBeenCalledTimes(3);
        expect(matrix.inviteUserToRoom).toHaveBeenCalledTimes(2);
        await manager.leaveChatRoomArea(next.socket);
        expect(matrix.kickUserFromRoom).toHaveBeenCalledTimes(2);
    });

    it("retries a failed demotion while a regular tab stays open", async () => {
        vi.useFakeTimers();
        const admin = setup();
        const regular = setup();
        regular.data.tags = [];
        const restore = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue(undefined);
        matrix.promoteUserToModerator.mockResolvedValueOnce(restore);
        try {
            await admin.manager.handleEnterChatRoomAreaQuery(admin.socket, "!stay:d");
            await regular.manager.handleEnterChatRoomAreaQuery(regular.socket, "!stay:d");
            await admin.manager.leaveChatRoomArea(admin.socket);
            expect(restore).toHaveBeenCalledOnce();
            await vi.advanceTimersByTimeAsync(1000);
            expect(restore).toHaveBeenCalledTimes(2);
            expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
        } finally {
            await regular.manager.leaveChatRoomArea(regular.socket);
            vi.useRealTimers();
        }
        expect(restore).toHaveBeenCalledTimes(2);
    });

    it("never applies a delayed restore to a new moderator visit", async () => {
        vi.useFakeTimers();
        const admin = setup();
        const regular = setup();
        regular.data.tags = [];
        const previous = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue(undefined);
        const current = vi.fn().mockResolvedValue(undefined);
        matrix.promoteUserToModerator.mockResolvedValueOnce(previous).mockResolvedValueOnce(current);
        try {
            await admin.manager.handleEnterChatRoomAreaQuery(admin.socket, "!return:d");
            await regular.manager.handleEnterChatRoomAreaQuery(regular.socket, "!return:d");
            await admin.manager.handleLeaveChatRoomArea(admin.socket, "!return:d");
            await admin.manager.handleEnterChatRoomAreaQuery(admin.socket, "!return:d");
            await vi.advanceTimersByTimeAsync(2000);
            expect(previous).toHaveBeenCalledTimes(2);
            expect(current).not.toHaveBeenCalled();
        } finally {
            await admin.manager.leaveChatRoomArea(admin.socket);
            await regular.manager.leaveChatRoomArea(regular.socket);
            vi.useRealTimers();
        }
        expect(current).toHaveBeenCalledOnce();
    });

    it("keeps the account joined until the last tab leaves", async () => {
        const { manager, socket } = setup();
        const restore = vi.fn().mockResolvedValue(undefined);
        matrix.promoteUserToModerator.mockResolvedValueOnce(restore);
        const second = setup();
        second.data.tags = [];
        await manager.handleEnterChatRoomAreaQuery(socket, "!area:d");
        await manager.handleEnterChatRoomAreaQuery(second.socket, "!area:d");
        await manager.leaveChatRoomArea(socket);
        expect(restore).toHaveBeenCalledOnce();
        expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
        await manager.handleLeaveChatRoomArea(second.socket, "!area:d");
        expect(matrix.inviteUserToRoom).toHaveBeenCalledOnce();
        expect(matrix.kickUserFromRoom).toHaveBeenCalledExactlyOnceWith("@alice:d", "!area:d");
    });

    it("removes only the invited account after an account switch and repeated leave", async () => {
        const { manager, socket, data } = setup();
        await manager.handleEnterChatRoomAreaQuery(socket, "!area:d");
        await manager.handleEnterChatRoomAreaQuery(socket, "!area:d");
        expect(matrix.promoteUserToModerator).toHaveBeenCalledExactlyOnceWith("@alice:d", "!area:d");
        data.chatID = "@other:d";
        await manager.handleLeaveChatRoomArea(socket, "!area:d");
        await manager.handleLeaveChatRoomArea(socket, "!area:d");
        expect(matrix.inviteUserToRoom).toHaveBeenCalledOnce();
        expect(matrix.kickUserFromRoom).toHaveBeenCalledExactlyOnceWith("@alice:d", "!area:d");
    });

    it("finishes an in-flight invite before cleaning up the original account", async () => {
        const { manager, socket, data } = setup();
        let finish!: () => void;
        const pending = new Promise<void>((resolve) => {
            finish = resolve;
        });
        matrix.inviteUserToRoom.mockReturnValueOnce(pending);
        const entering = manager.handleEnterChatRoomAreaQuery(socket, "!area:d");
        await vi.waitFor(() => expect(matrix.inviteUserToRoom).toHaveBeenCalledOnce());
        data.chatID = "@other:d";
        const closing = manager.leaveChatRoomArea(socket);
        expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
        finish();
        await Promise.all([entering, closing]);
        expect(matrix.promoteUserToModerator).not.toHaveBeenCalled();
        expect(matrix.kickUserFromRoom).toHaveBeenCalledExactlyOnceWith("@alice:d", "!area:d");
    });

    it("rejects a failed invitation without promoting or removing anyone", async () => {
        const { manager, socket } = setup();
        matrix.inviteUserToRoom.mockRejectedValueOnce(new Error("refused"));
        await expect(manager.handleEnterChatRoomAreaQuery(socket, "!area:d")).rejects.toThrow("refused");
        await manager.leaveChatRoomArea(socket);
        expect(matrix.promoteUserToModerator).not.toHaveBeenCalled();
        expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
    });
});
