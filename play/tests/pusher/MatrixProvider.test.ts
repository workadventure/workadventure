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
