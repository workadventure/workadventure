import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Account, VisitRoom } from "../../src/pusher/services/MatrixVisitStore";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

/** What Redis holds. Every update starts from it, so work that was not saved is lost as in a crash. */
const redis = vi.hoisted(() => ({ accounts: {} as Record<string, unknown> }));
vi.mock("../../src/pusher/services/MatrixVisitStore", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    MatrixVisitStore: class {
        due() {
            return Promise.resolve(Object.keys(redis.accounts).length ? ["!area:d"] : []);
        }
        async update(_room: string, change: (state: VisitRoom) => Promise<void>) {
            const accounts = new Map(Object.entries(structuredClone(redis.accounts) as Record<string, Account>));
            await change({
                accounts,
                now: Date.now(),
                check: () => Promise.resolve(),
                save: () => {
                    for (const [id, account] of accounts) {
                        if (!Object.keys(account.tabs).length && !account.joined && !account.grant) accounts.delete(id);
                    }
                    redis.accounts = structuredClone(Object.fromEntries(accounts));
                    return Promise.resolve();
                },
            });
        }
    },
}));

import { UnconfirmedInvitationError } from "../../src/pusher/services/MatrixAreaRooms";
import { SharedMatrixAreas } from "../../src/pusher/services/SharedMatrixAreas";

const room = "!area:d";
const user = "@alice:d";
const matrix = {
    inviteUserToRoom: vi.fn<(user: string, room: string) => Promise<void>>(),
    preparePromotion: vi.fn().mockResolvedValue(undefined),
    restorePower: vi.fn().mockResolvedValue(undefined),
    kickUserFromRoom: vi.fn<(user: string, room: string) => Promise<void>>(),
    membershipState: vi.fn().mockResolvedValue("join"),
};

describe("Entering a shared Matrix area", () => {
    beforeEach(() => {
        redis.accounts = {};
        matrix.inviteUserToRoom.mockReset().mockResolvedValue(undefined);
        matrix.kickUserFromRoom.mockReset().mockResolvedValue(undefined);
    });

    it("lets another replica withdraw an invitation when this one stops before finishing the entry", async () => {
        // The invitation is sent, then nothing else happens on this replica.
        matrix.inviteUserToRoom.mockReturnValueOnce(new Promise(() => {}));
        new SharedMatrixAreas("d", matrix).enter(room, user, false, () => false).catch(() => {});
        await vi.waitFor(() => expect(matrix.inviteUserToRoom).toHaveBeenCalledOnce());

        await new SharedMatrixAreas("d", matrix).sweep();
        expect(matrix.kickUserFromRoom).toHaveBeenCalledExactlyOnceWith(user, room);
        expect(redis.accounts).toEqual({});
    });

    it("withdraws an invitation whose reply was lost", async () => {
        const areas = new SharedMatrixAreas("d", matrix);
        matrix.inviteUserToRoom.mockRejectedValueOnce(new UnconfirmedInvitationError("reply lost"));
        await expect(areas.enter(room, user, false, () => false)).rejects.toThrow("reply lost");
        await areas.sweep();
        expect(matrix.kickUserFromRoom).toHaveBeenCalledExactlyOnceWith(user, room);
    });

    it("leaves nothing to clean up after a refused invitation", async () => {
        const areas = new SharedMatrixAreas("d", matrix);
        matrix.inviteUserToRoom.mockRejectedValueOnce(new Error("refused"));
        await expect(areas.enter(room, user, false, () => false)).rejects.toThrow("refused");
        expect(redis.accounts).toEqual({});
        await areas.sweep();
        expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
    });

    it("clears a recorded visit of the server account without removing it from the room", async () => {
        redis.accounts = { "@test-matrix-user:matrix.test": { tabs: {}, joined: true, grant: null } };
        await new SharedMatrixAreas("d", matrix).sweep();
        expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
        expect(redis.accounts).toEqual({});
    });
});
