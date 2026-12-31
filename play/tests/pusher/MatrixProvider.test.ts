import { inspect } from "node:util";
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

function authorizationHeaders(): unknown[] {
    return axiosMocks.create.mock.calls.map(
        ([config]) => (config as { headers: { Authorization: string } }).headers.Authorization,
    );
}

function unauthorizedError() {
    return new AxiosError("Unauthorized", "401", { headers: new AxiosHeaders() }, undefined, {
        status: 401,
        statusText: "Unauthorized",
        headers: {},
        config: { headers: new AxiosHeaders() },
        data: { errcode: "M_UNKNOWN_TOKEN" },
    });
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

        const unauthorized = unauthorizedError();

        await expect(errorHandlers[0](unauthorized)).rejects.toBe(unauthorized);
        expect(axiosMocks.post).not.toHaveBeenCalled();
        expect(consoleError).toHaveBeenCalledWith(expect.stringContaining("MATRIX_ADMIN_ACCESS_TOKEN"));
    });
});

describe("MatrixProvider with the MAS Admin API", () => {
    const masEnv = {
        MAS_ADMIN_API_URI: "http://mas.test/",
        MAS_ADMIN_CLIENT_ID: "client",
        MAS_ADMIN_CLIENT_SECRET: "s3cret/+",
    };
    const fetchMock = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>();
    let issuedTokens: number;

    function masAnswer(url: string): Response {
        if (url.endsWith("oauth2/token")) {
            return Response.json({ access_token: "admin-api-token" });
        }
        if (url.endsWith("by-username/test-matrix-user")) {
            return Response.json({ data: { id: "01USER" } });
        }
        if (url.endsWith("personal-sessions")) {
            issuedTokens += 1;
            return Response.json(
                { data: { attributes: { access_token: `mas-token-${issuedTokens}` } } },
                { status: 201 },
            );
        }
        return new Response("Not found", { status: 404 });
    }

    beforeEach(() => {
        errorHandlers = [];
        issuedTokens = 0;
        axiosMocks.create.mockReset().mockImplementation(fakeAxiosInstance);
        axiosMocks.post.mockReset();
        fetchMock.mockReset().mockImplementation((url) => Promise.resolve(masAnswer(url)));
        vi.stubGlobal("fetch", fetchMock);
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
        vi.doUnmock("../../src/pusher/enums/EnvironmentVariable");
    });

    it("issues its own token, even when a password and a token are configured", async () => {
        const matrixProvider = await loadMatrixProvider("configured-token", masEnv);

        await matrixProvider.kickUserFromRoom("@user:matrix.test", "!room");

        expect(new Set(authorizationHeaders())).toEqual(new Set(["Bearer mas-token-1"]));
        expect(axiosMocks.post).not.toHaveBeenCalled();
        expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
            "http://mas.test/oauth2/token",
            "http://mas.test/api/admin/v1/users/by-username/test-matrix-user",
            "http://mas.test/api/admin/v1/personal-sessions",
        ]);
        expect(fetchMock.mock.calls[0][1]?.headers).toEqual({
            Authorization: `Basic ${Buffer.from("client:s3cret/+").toString("base64")}`,
        });
        expect(fetchMock.mock.calls[2][1]?.body).toBe(
            JSON.stringify({
                actor_user_id: "01USER",
                human_name: "WorkAdventure pusher",
                scope: "urn:matrix:client:api:* urn:matrix:client:device:WORKADVENTURE_PUSHER urn:synapse:admin:*",
                expires_in: 86400,
            }),
        );
    });

    it("issues a new token and sends the request again when its token has expired", async () => {
        const matrixProvider = await loadMatrixProvider(undefined, masEnv);
        await matrixProvider.kickUserFromRoom("@user:matrix.test", "!room");

        await expect(errorHandlers[0](unauthorizedError())).resolves.toEqual({ status: 200, data: {} });

        expect(issuedTokens).toBe(2);
        expect(authorizationHeaders().at(-1)).toBe("Bearer mas-token-1");
        await matrixProvider.kickUserFromRoom("@user:matrix.test", "!room");
        expect(authorizationHeaders().at(-1)).toBe("Bearer mas-token-2");
    });

    it("waits for MAS to be up", async () => {
        vi.useFakeTimers();
        fetchMock
            .mockRejectedValueOnce(new TypeError("fetch failed"))
            .mockResolvedValueOnce(new Response("starting", { status: 503 }));
        const matrixProvider = await loadMatrixProvider(undefined, masEnv);

        const kick = matrixProvider.kickUserFromRoom("@user:matrix.test", "!room");
        await vi.advanceTimersByTimeAsync(3_000);
        await kick;

        expect(authorizationHeaders().at(-1)).toBe("Bearer mas-token-1");
    });

    it("does not retry when MAS refuses the client, and keeps the secret out of the error", async () => {
        vi.spyOn(console, "error").mockImplementation(() => undefined);
        fetchMock.mockImplementation(() => Promise.resolve(new Response("invalid_client", { status: 401 })));
        const matrixProvider = await loadMatrixProvider(undefined, masEnv);

        const error: unknown = await matrixProvider.kickUserFromRoom("@user:matrix.test", "!room").catch((e) => e);

        expect(error).toMatchObject({ status: 401, message: expect.stringContaining("invalid_client") });
        const logged = inspect(error, { depth: 10 });
        expect(logged).not.toContain("s3cret");
        expect(logged).not.toContain(Buffer.from("client:s3cret/+").toString("base64"));
        expect(fetchMock.mock.calls.length).toBeLessThanOrEqual(2);
    });
});
