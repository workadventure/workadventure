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

async function loadMatrixProvider(adminAccessToken: string | undefined, env: Record<string, string> = {}) {
    vi.resetModules();
    vi.doMock("../../src/pusher/enums/EnvironmentVariable", async () => ({
        ...(await import("./mocks/pusherEnvironmentVariableMock")),
        MATRIX_API_URI: "http://matrix.test/",
        MATRIX_ADMIN_ACCESS_TOKEN: adminAccessToken,
        ...env,
    }));
    const { matrixProvider } = await import("../../src/pusher/services/MatrixProvider");
    return matrixProvider;
}

describe("MatrixProvider.deleteRoom", () => {
    const post = vi.fn();

    beforeEach(() => {
        errorHandlers = [];
        post.mockReset().mockResolvedValue({ status: 200, data: {} });
        const members = {
            admin: "join",
            joined: "join",
            other: "join",
            invited: "invite",
            gone: "leave",
            banned: "ban",
        };
        axiosMocks.create.mockReset().mockImplementation(() => ({
            ...fakeAxiosInstance(),
            post,
            get: vi.fn().mockResolvedValue({
                status: 200,
                data: {
                    chunk: Object.entries(members).map(([name, membership]) => ({
                        state_key: `@${name}:matrix.test`,
                        content: { membership },
                    })),
                },
            }),
        }));
    });

    afterEach(() => {
        vi.restoreAllMocks();
        vi.doUnmock("../../src/pusher/enums/EnvironmentVariable");
    });

    function kickedUsers(): string[] {
        return post.mock.calls
            .filter(([url]) => url === "_matrix/client/r0/rooms/!room/kick")
            .map(([, body]) => (body as { user_id: string }).user_id);
    }

    async function loadProvider() {
        return loadMatrixProvider("configured-token", { MATRIX_ADMIN_USER: "admin", MATRIX_DOMAIN: "matrix.test" });
    }

    it("removes the joined and invited members, then the administrator", async () => {
        const matrixProvider = await loadProvider();

        await matrixProvider.deleteRoom("!room");

        expect(kickedUsers()).toEqual([
            "@joined:matrix.test",
            "@other:matrix.test",
            "@invited:matrix.test",
            "@admin:matrix.test",
        ]);
    });

    it("still removes the other members before the administrator when one cannot be removed", async () => {
        const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
        const matrixProvider = await loadProvider();
        const removed: string[] = [];
        post.mockImplementation(async (url: string, body: { user_id: string }) => {
            if (!url.endsWith("/kick")) {
                return { status: 200, data: {} };
            }
            if (body.user_id === "@joined:matrix.test") {
                throw new Error("Forbidden");
            }
            await new Promise((resolve) => {
                setTimeout(resolve, 5);
            });
            removed.push(body.user_id);
            return { status: 200, data: {} };
        });

        await matrixProvider.deleteRoom("!room");

        expect(removed).toEqual(["@other:matrix.test", "@invited:matrix.test", "@admin:matrix.test"]);
        expect(consoleError).toHaveBeenCalledWith(expect.stringContaining("@joined:matrix.test"), expect.any(Error));
    });
});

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
