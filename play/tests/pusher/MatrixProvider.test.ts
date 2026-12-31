import type * as AxiosModule from "axios";
import { AxiosError, AxiosHeaders } from "axios";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type ErrorHandler = (error: unknown) => Promise<unknown>;

const axiosMocks = vi.hoisted(() => ({
    create: vi.fn(),
    post: vi.fn(),
}));

vi.mock("axios", async (importOriginal) => {
    const actual = await importOriginal<typeof AxiosModule>();
    return {
        ...actual,
        default: { ...actual.default, create: axiosMocks.create, post: axiosMocks.post },
    };
});

vi.mock("../../src/pusher/services/RedisClient", () => ({
    getRedisClient: () => Promise.resolve(null),
}));

let errorHandlers: ErrorHandler[];

function fakeAxiosInstance() {
    return {
        post: vi.fn().mockResolvedValue({ status: 200, data: {} }),
        get: vi.fn().mockResolvedValue({ status: 200, data: {} }),
        put: vi.fn().mockResolvedValue({ status: 200, data: {} }),
        request: vi.fn().mockResolvedValue({ status: 200, data: {} }),
        interceptors: {
            response: {
                use: (_onFulfilled: unknown, onRejected: ErrorHandler) => {
                    errorHandlers.push(onRejected);
                },
            },
        },
    };
}

async function loadMatrixProvider(adminAccessToken: string | undefined) {
    vi.resetModules();
    vi.doMock("../../src/pusher/enums/EnvironmentVariable", async () => ({
        ...(await import("./mocks/pusherEnvironmentVariableMock")),
        MATRIX_API_URI: "http://matrix.test/",
        MATRIX_ADMIN_ACCESS_TOKEN: adminAccessToken,
    }));
    const { matrixProvider } = await import("../../src/pusher/services/MatrixProvider");
    return matrixProvider;
}

function authorizationHeaders(): unknown[] {
    return axiosMocks.create.mock.calls.map(
        ([config]) => (config as { headers: { Authorization: string } }).headers.Authorization,
    );
}

describe("MatrixProvider admin access token", () => {
    beforeEach(() => {
        errorHandlers = [];
        axiosMocks.create.mockReset().mockImplementation(fakeAxiosInstance);
        axiosMocks.post.mockReset().mockResolvedValue({ status: 200, data: { access_token: "password-login-token" } });
    });

    afterEach(() => {
        vi.restoreAllMocks();
        vi.doUnmock("../../src/pusher/enums/EnvironmentVariable");
    });

    it("only accepts current area folder links from the server account", async () => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        const sender = "@test-matrix-user:matrix.test";
        const content = { via: ["matrix.test"] };
        client.get
            .mockResolvedValueOnce({ status: 200, data: { room_id: "!folder:d" } })
            .mockResolvedValueOnce({ data: { sender, content } })
            .mockResolvedValueOnce({ data: { sender, content: {} } })
            .mockResolvedValueOnce({ data: { sender: "@other:matrix.test", content } });
        await provider.requireAreaRoom("!area:d");
        const missing = "Missing Matrix area room registration";
        await expect(provider.requireAreaRoom("!removed:d")).rejects.toThrow(missing);
        await expect(provider.requireAreaRoom("!foreign:d")).rejects.toThrow(missing);
    });

    it.each([400, 409])("uses the winning folder after a concurrent creation (%s)", async (status) => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        client.get.mockResolvedValueOnce({ status: 404 }).mockResolvedValueOnce({
            status: 200,
            data: { room_id: "!winner:d" },
        });
        client.post.mockImplementation((path: string, body: { room_alias_name?: string }) =>
            Promise.resolve(
                path.endsWith("/createRoom") && body.room_alias_name
                    ? { status }
                    : { status: 200, data: { room_id: "!area:d" } },
            ),
        );
        await expect(provider.createRoomForArea()).resolves.toBe("!area:d");
        expect(client.put).toHaveBeenCalledWith("_matrix/client/r0/rooms/!winner:d/state/m.space.child/!area:d", {
            via: ["matrix.test"],
        });
    });

    it("does not create a folder when the directory is unavailable", async () => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        client.get.mockRejectedValueOnce(new Error("directory unavailable"));
        await expect(provider.createRoomForArea()).rejects.toThrow("directory unavailable");
        expect(client.post.mock.calls.some(([path]) => path.endsWith("/createRoom"))).toBe(false);
    });

    it.each(["join", "leave"])("checks membership after a refused invitation (%s)", async (membership) => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        client.post.mockImplementation((path: string) =>
            Promise.resolve({ status: path.endsWith("/invite") ? 403 : 200, data: {} }),
        );
        client.get.mockResolvedValue({ status: 200, data: { membership } });
        const result = provider.inviteUserToRoom("@alice:d", "!area:d");
        if (membership === "join") {
            await expect(result).resolves.toBeUndefined();
        } else {
            await expect(result).rejects.toThrow("invitation refused");
        }
        expect(client.get).toHaveBeenCalledWith("_matrix/client/r0/rooms/!area:d/state/m.room.member/%40alice%3Ad");
    });

    it.each([
        ["the reply is lost", undefined, true],
        ["the server fails", 502, true],
        ["the request times out", 408, true],
        ["the server refuses", 429, false],
    ])("tells whether an invitation may exist when %s", async (_case, status, unconfirmed) => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        const { UnconfirmedInvitationError } = await import("../../src/pusher/services/MatrixAreaRooms");
        const failure = Object.assign(new AxiosError("failed"), { response: status ? { status } : undefined });
        client.post.mockImplementation((path: string) =>
            path.endsWith("/invite") ? Promise.reject(failure) : Promise.resolve({ status: 200, data: {} }),
        );
        const error = await provider.inviteUserToRoom("@alice:d", "!area:d").catch((reason: unknown) => reason);
        expect(error).toBeInstanceOf(Error);
        expect(error instanceof UnconfirmedInvitationError).toBe(unconfirmed);
    });

    it("counts a user without a membership as gone, but not one whose membership is unreadable", async () => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        client.get.mockRejectedValueOnce(Object.assign(new AxiosError("missing"), { response: { status: 404 } }));
        await expect(provider.membershipState("@alice:d", "!area:d")).resolves.toBe("leave");
        client.get.mockRejectedValueOnce(Object.assign(new AxiosError("down"), { response: { status: 502 } }));
        await expect(provider.membershipState("@alice:d", "!area:d")).rejects.toThrow("down");
    });

    it.each([
        "",
        "!",
        "area:d",
        "#alias:d",
        "../x",
        "!r:d/ban?x=",
        "!r:d/../x",
        "!r:d\\x",
        "!r:d?x",
        "!r:d#x",
        "!r:d%2Fx",
        "!r\n:d",
        "!" + "a".repeat(255),
    ])("sends nothing for an identifier that is not one room (%j)", async (room) => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        const actions = [
            () => provider.inviteUserToRoom("@u:d", room),
            () => provider.kickUserFromRoom("@u:d", room),
            () => provider.changeRoomName(room, "Hall"),
            () => provider.kickAllUsersFromRoom(room),
            () => provider.membershipState("@u:d", room),
            () => provider.preparePromotion("@u:d", room),
            () => provider.restorePower("@u:d", room, null),
        ];
        const results = await Promise.allSettled(actions.map((action) => action()));
        expect(results.map(({ status }) => status)).toEqual(actions.map(() => "rejected"));
        const paths = [client.get, client.post, client.put].flatMap((method) =>
            method.mock.calls.map(([path]) => path),
        );
        expect(paths.filter((path) => path.includes("/rooms/"))).toEqual([]);
    });

    it.each([
        ["!area:d", "!area:d"],
        ["!31hneApxJ_1o-63DmFrpeqnkFfWppnzWso1JvH3ogLM", "!31hneApxJ_1o-63DmFrpeqnkFfWppnzWso1JvH3ogLM"],
        ["!caf\u00e9 1:d", "!caf%C3%A9%201:d"],
    ])("addresses a room by one path segment (%s)", async (room, segment) => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        await provider.inviteUserToRoom("@u:d", room);
        expect(client.post).toHaveBeenLastCalledWith(
            `_matrix/client/r0/rooms/${segment}/invite`,
            { user_id: "@u:d" },
            expect.anything(),
        );
    });

    it("reconciles a promotion whose reply was lost without overriding a later change", async () => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        client.get.mockResolvedValueOnce({ data: { users: { alice: 15 } } });
        client.put.mockRejectedValueOnce(new AxiosError("connection reset", "ECONNRESET"));
        const restore = await provider.promoteUserToModerator("alice", "!lost:d");
        client.get.mockResolvedValueOnce({ data: "incomplete response" });
        await expect(restore?.()).rejects.toThrow("Invalid Matrix power levels");
        client.get.mockResolvedValueOnce({ data: { users: { alice: 50 } } });
        await restore?.();
        expect(client.put).toHaveBeenLastCalledWith(expect.any(String), { users: { alice: 15 } });
        client.get.mockResolvedValueOnce({ data: { users: { alice: 75 } } });
        await restore?.();
        expect(client.put).toHaveBeenCalledTimes(2);
    });

    it("propagates a definite refusal to grant moderation", async () => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        const refusal = Object.assign(new AxiosError("forbidden"), { response: { status: 403 } });
        client.put.mockRejectedValueOnce(refusal);
        await expect(provider.promoteUserToModerator("alice", "!refused:d")).rejects.toBe(refusal);
    });

    it("restores only the temporary power level and preserves other users", async () => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        client.get.mockResolvedValueOnce({ data: { users: { alice: 10, bob: 20 } } });
        const restore = await provider.promoteUserToModerator("alice", "!area:d");
        expect(client.put).toHaveBeenCalledWith(expect.any(String), { users: { alice: 50, bob: 20 } });
        client.get.mockResolvedValueOnce({ data: { users: { alice: 50, bob: 75 } } });
        await restore?.();
        expect(client.put).toHaveBeenLastCalledWith(expect.any(String), { users: { alice: 10, bob: 75 } });
        client.get.mockResolvedValueOnce({ data: { users: { alice: 100 } } });
        expect(await provider.promoteUserToModerator("alice", "!area:d")).toBeUndefined();
        expect(client.put).toHaveBeenCalledTimes(2);
    });

    it("keeps the room admin until all active members are removed", async () => {
        const client = fakeAxiosInstance();
        axiosMocks.create.mockReturnValue(client);
        const provider = await loadMatrixProvider("configured-token");
        const kick = vi.spyOn(provider, "kickUserFromRoom").mockResolvedValue(undefined);
        const admin = "@test-matrix-user:matrix.test";
        const chunk = ["join", "invite", "knock", "leave", "ban"].map((membership) => ({
            state_key: membership,
            content: { membership },
        }));
        chunk.push({ state_key: admin, content: { membership: "join" } });
        client.get.mockResolvedValue({ status: 200, data: { chunk } });
        kick.mockRejectedValueOnce(new Error("busy"));
        await expect(provider.deleteRoom("!area:d")).rejects.toThrow("busy");
        expect(kick.mock.calls.map(([id]) => id)).toEqual(["join", "invite", "knock"]);
        kick.mockClear();
        await provider.deleteRoom("!area:d");
        expect(kick.mock.calls.map(([id]) => id)).toEqual(["join", "invite", "knock", admin]);
    });

    it("uses MATRIX_ADMIN_ACCESS_TOKEN as is, without logging in", async () => {
        const matrixProvider = await loadMatrixProvider("configured-token");

        await matrixProvider.kickUserFromRoom("@user:matrix.test", "!room");

        expect(axiosMocks.post).not.toHaveBeenCalled();
        expect(authorizationHeaders()).not.toHaveLength(0);
        expect(new Set(authorizationHeaders())).toEqual(new Set(["Bearer configured-token"]));
    });

    it("logs in with the password when no token is configured", async () => {
        const matrixProvider = await loadMatrixProvider(undefined);

        await matrixProvider.kickUserFromRoom("@user:matrix.test", "!room");

        expect(axiosMocks.post).toHaveBeenCalledWith(
            "http://matrix.test/_matrix/client/r0/login",
            expect.objectContaining({ type: "m.login.password", password: "test-matrix-password" }),
        );
        expect(new Set(authorizationHeaders())).toEqual(new Set(["Bearer password-login-token"]));
    });

    it("does not log in again when the configured token is rejected", async () => {
        const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
        const matrixProvider = await loadMatrixProvider("revoked-token");
        await matrixProvider.kickUserFromRoom("@user:matrix.test", "!room");

        const unauthorized = new AxiosError("Unauthorized", "401", { headers: new AxiosHeaders() }, undefined, {
            status: 401,
            statusText: "Unauthorized",
            headers: {},
            config: { headers: new AxiosHeaders() },
            data: { errcode: "M_UNKNOWN_TOKEN" },
        });

        await expect(errorHandlers[0](unauthorized)).rejects.toBe(unauthorized);
        expect(axiosMocks.post).not.toHaveBeenCalled();
        expect(consoleError).toHaveBeenCalledWith(expect.stringContaining("MATRIX_ADMIN_ACCESS_TOKEN"));
    });
});
