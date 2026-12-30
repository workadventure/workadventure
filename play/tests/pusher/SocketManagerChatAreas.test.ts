import { beforeEach, describe, expect, it, vi } from "vitest";
import { mock } from "vitest-mock-extended";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));
const matrix = vi.hoisted(() => ({
    requireAreaRoom: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
    inviteUserToRoom: vi.fn<() => Promise<void>>(),
    promoteUserToModerator: vi.fn<() => Promise<(() => Promise<void>) | undefined>>(),
    kickUserFromRoom: vi.fn<() => Promise<void>>(),
    membershipState: vi.fn<() => Promise<string | undefined>>(),
}));
vi.mock("../../src/pusher/services/MatrixProvider", () => ({ matrixProvider: matrix }));
type Reply = (error: { code: number } | null, answer?: { opens: boolean }) => void;
const back = vi.hoisted(() => ({
    opensChatRoom: vi.fn<(query: unknown, metadata: unknown, options: unknown, reply: Reply) => void>(),
}));
vi.mock("../../src/pusher/services/ApiClientRepository", () => ({
    apiClientRepository: { getClient: () => Promise.resolve(back) },
}));

import { UnconfirmedInvitationError } from "../../src/pusher/services/MatrixAreaRooms";
import { SocketManager } from "../../src/pusher/services/SocketManager";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";

function setup() {
    const data = { chatID: "@alice:d", tags: ["admin"], canEdit: false, roomId: "https://play.test/~/here.wam" };
    const socket = mock<PusherWebSocket>({ getUserData: vi.fn().mockReturnValue(data) });
    return { manager: new SocketManager(), socket, data };
}

describe("Matrix area membership", () => {
    beforeEach(() => {
        for (const action of Object.values(matrix)) {
            action.mockReset().mockResolvedValue(undefined);
        }
        back.opensChatRoom
            .mockReset()
            .mockImplementation((_query, _metadata, _options, reply) => reply(null, { opens: true }));
    });

    it("enters only the chat rooms that the back opens to the player on their map", async () => {
        const { manager, socket } = setup();
        back.opensChatRoom.mockImplementation((_query, _metadata, _options, reply) => reply(null, { opens: false }));
        await expect(manager.handleEnterChatRoomAreaQuery(socket, "!elsewhere:d")).rejects.toThrow("No area");
        expect(back.opensChatRoom.mock.lastCall?.[0]).toEqual({
            roomUrl: "https://play.test/~/here.wam",
            chatRoomId: "!elsewhere:d",
            tags: ["admin"],
            canEdit: false,
        });
        expect(matrix.inviteUserToRoom).not.toHaveBeenCalled();
        expect(matrix.promoteUserToModerator).not.toHaveBeenCalled();
    });

    it("ends a visit when the player enters again without access", async () => {
        const { manager, socket } = setup();
        await manager.handleEnterChatRoomAreaQuery(socket, "!closed:d");
        back.opensChatRoom.mockImplementation((_query, _metadata, _options, reply) => reply(null, { opens: false }));
        await expect(manager.handleEnterChatRoomAreaQuery(socket, "!closed:d")).rejects.toThrow("No area");
        expect(matrix.kickUserFromRoom).toHaveBeenCalledExactlyOnceWith("@alice:d", "!closed:d");
    });

    it("keeps the current visit when the back cannot answer", async () => {
        const { manager, socket } = setup();
        await manager.handleEnterChatRoomAreaQuery(socket, "!busy:d");
        back.opensChatRoom.mockImplementation((_query, _metadata, _options, reply) =>
            reply(Object.assign(new Error("unavailable"), { code: 14 })),
        );
        await expect(manager.handleEnterChatRoomAreaQuery(socket, "!busy:d")).rejects.toThrow("unavailable");
        expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
        await manager.leaveChatRoomArea(socket);
        expect(matrix.kickUserFromRoom).toHaveBeenCalledOnce();
    });

    it("still enters through a back that predates the question", async () => {
        const { manager, socket } = setup();
        back.opensChatRoom.mockImplementation((_query, _metadata, _options, reply) =>
            reply(Object.assign(new Error("unimplemented"), { code: 12 })),
        );
        await manager.handleEnterChatRoomAreaQuery(socket, "!upgrade:d");
        expect(matrix.inviteUserToRoom).toHaveBeenCalledOnce();
        await manager.leaveChatRoomArea(socket);
    });

    it("never invites or removes the server account as a visitor", async () => {
        const { manager, socket, data } = setup();
        data.chatID = "@test-matrix-user:matrix.test";
        await expect(manager.handleEnterChatRoomAreaQuery(socket, "!bot:d")).rejects.toThrow("server account");
        await manager.leaveChatRoomArea(socket);
        expect(matrix.inviteUserToRoom).not.toHaveBeenCalled();
        expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
    });

    it("withdraws an invitation whose reply was lost, unless the account returns", async () => {
        vi.useFakeTimers();
        const { manager, socket } = setup();
        const lost = new UnconfirmedInvitationError("reply lost");
        try {
            matrix.inviteUserToRoom.mockRejectedValueOnce(lost);
            await expect(manager.handleEnterChatRoomAreaQuery(socket, "!lost:d")).rejects.toBe(lost);
            await vi.advanceTimersByTimeAsync(1500);
            expect(matrix.kickUserFromRoom).toHaveBeenCalledExactlyOnceWith("@alice:d", "!lost:d");

            matrix.inviteUserToRoom.mockRejectedValueOnce(lost);
            await expect(manager.handleEnterChatRoomAreaQuery(socket, "!lost:d")).rejects.toBe(lost);
            await manager.handleEnterChatRoomAreaQuery(socket, "!lost:d");
            await vi.advanceTimersByTimeAsync(5000);
            expect(matrix.kickUserFromRoom).toHaveBeenCalledOnce();
        } finally {
            await manager.leaveChatRoomArea(socket);
            vi.useRealTimers();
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

    it("retries the final restore without repeating a successful kick", async () => {
        vi.useFakeTimers();
        const tab = setup();
        const restore = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue(undefined);
        matrix.promoteUserToModerator.mockResolvedValueOnce(restore);
        try {
            await tab.manager.handleEnterChatRoomAreaQuery(tab.socket, "!last:d");
            await tab.manager.leaveChatRoomArea(tab.socket);
            await vi.advanceTimersByTimeAsync(1500);
            expect(restore).toHaveBeenCalledTimes(2);
            expect(matrix.kickUserFromRoom).toHaveBeenCalledOnce();
        } finally {
            vi.useRealTimers();
        }
    });

    it.each(["join", "leave", "ban"])("checks %s membership after a failed final kick", async (state) => {
        vi.useFakeTimers();
        const tab = setup();
        matrix.kickUserFromRoom.mockRejectedValueOnce(new Error("offline"));
        matrix.membershipState.mockResolvedValueOnce(state);
        try {
            await tab.manager.handleEnterChatRoomAreaQuery(tab.socket, "!pending:d");
            await tab.manager.leaveChatRoomArea(tab.socket);
            await vi.advanceTimersByTimeAsync(1500);
            expect(matrix.membershipState).toHaveBeenCalledOnce();
            expect(matrix.kickUserFromRoom).toHaveBeenCalledTimes(state === "join" ? 2 : 1);
        } finally {
            vi.useRealTimers();
        }
    });

    it("does not retry a previous departure after the account returns", async () => {
        vi.useFakeTimers();
        const old = setup();
        const next = setup();
        matrix.kickUserFromRoom.mockRejectedValueOnce(new Error("offline"));
        matrix.membershipState.mockResolvedValueOnce("join");
        try {
            await old.manager.handleEnterChatRoomAreaQuery(old.socket, "!again:d");
            await old.manager.leaveChatRoomArea(old.socket);
            await next.manager.handleEnterChatRoomAreaQuery(next.socket, "!again:d");
            await vi.advanceTimersByTimeAsync(2500);
            expect(matrix.kickUserFromRoom).toHaveBeenCalledOnce();
        } finally {
            await next.manager.leaveChatRoomArea(next.socket);
            vi.useRealTimers();
        }
        expect(matrix.kickUserFromRoom).toHaveBeenCalledTimes(2);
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
