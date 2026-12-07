import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Application, Request, Response } from "express";

const mocks = vi.hoisted(() => ({
    exchangeDesktopOidcTransaction: vi.fn(),
    getUserInfo: vi.fn(),
    checkTokenAuth: vi.fn(),
    verifyJWTToken: vi.fn(),
    verifyDomain: vi.fn(),
}));

vi.mock("../../src/pusher/services/DesktopOidcTransactionService", () => ({
    desktopOidcTransactionService: { exchangeDesktopOidcTransaction: mocks.exchangeDesktopOidcTransaction },
}));
vi.mock("../../src/pusher/services/OpenIDClient", () => ({
    openIDClient: { getUserInfo: mocks.getUserInfo, checkTokenAuth: mocks.checkTokenAuth },
}));
vi.mock("../../src/pusher/services/JWTTokenManager", () => ({
    jwtTokenManager: { createAuthToken: vi.fn().mockResolvedValue("wa-token"), verifyJWTToken: mocks.verifyJWTToken },
}));
vi.mock("../../src/pusher/services/AdminService", () => ({
    adminService: { getCapabilities: vi.fn().mockResolvedValue({}) },
}));
vi.mock("../../src/pusher/services/verifyDomain/VerifyDomainService", () => ({
    VerifyDomainService: { get: () => ({ verifyDomain: mocks.verifyDomain }) },
}));
vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

import { AuthenticateController } from "../../src/pusher/controllers/AuthenticateController";

type Handler = (req: Request, res: Response) => Promise<void>;

function setup() {
    const routes = new Map<string, Handler>();
    const app = {
        get: (path: string, handler: Handler) => routes.set(path, handler),
        post: (path: string, handler: Handler) => routes.set(path, handler),
        options: () => undefined,
    } as unknown as Application;
    new AuthenticateController(app);
    return (path: string) => {
        const route = routes.get(path);
        if (!route) throw new Error(`no ${path} route`);
        return route;
    };
}

function fakeResponse() {
    const res = {
        statusCode: 200,
        body: "",
        redirectedTo: undefined as string | undefined,
        cookies: {} as Record<string, string>,
        status(code: number) {
            res.statusCode = code;
            return res;
        },
        type: () => res,
        send(body: string) {
            res.body = body;
            return res;
        },
        redirect(url: string) {
            res.redirectedTo = url;
        },
        cookie(name: string, value: string) {
            res.cookies[name] = value;
            return res;
        },
        clearCookie: () => res,
    };
    return res;
}

const PLAY_URI = "https://play.example.com/_/global/map.json";

describe("Matrix login on demand", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mocks.exchangeDesktopOidcTransaction.mockResolvedValue(undefined);
        mocks.verifyDomain.mockResolvedValue(true);
        mocks.verifyJWTToken.mockResolvedValue({ identifier: "john@example.com", accessToken: "access" });
        mocks.checkTokenAuth.mockResolvedValue({
            matrix_url: "https://matrix.example.com",
            matrix_identity_provider: "oidc-world",
        });
    });

    it("/openid-callback stores the authToken and goes back to the map, without the Matrix login", async () => {
        mocks.getUserInfo.mockResolvedValue({ email: "john@example.com", matrix_url: "https://matrix.example.com" });
        const res = fakeResponse();

        await setup()("/openid-callback")(
            { query: {}, cookies: { playUri: PLAY_URI } } as unknown as Request,
            res as unknown as Response,
        );

        expect(res.body).toContain('localStorage.setItem("authToken", "wa-token")');
        expect(res.body).toContain(`window.location.href = "${PLAY_URI}"`);
        expect(res.body).not.toContain("sso/redirect");
    });

    it("/openid-callback cannot be made to close the script with a forged playUri", async () => {
        mocks.getUserInfo.mockResolvedValue({ email: "john@example.com", matrix_url: "https://matrix.example.com" });
        const res = fakeResponse();

        await setup()("/openid-callback")(
            { query: {}, cookies: { playUri: 'https://play.example.com/"</script><script>alert(1)//' } } as never,
            res as unknown as Response,
        );

        expect(res.body).not.toContain("</script><script>");
        expect(res.body).toContain('\\"\\u003c/script>');
    });

    it("/login-matrix sends the browser to the SSO login of the member's Matrix server", async () => {
        const res = fakeResponse();

        await setup()("/login-matrix")(
            { body: { token: "wa-token", playUri: PLAY_URI } } as unknown as Request,
            res as unknown as Response,
        );

        expect(mocks.checkTokenAuth).toHaveBeenCalledWith("access");
        const redirect = new URL(res.redirectedTo ?? "");
        expect(redirect.origin + redirect.pathname).toBe(
            "https://matrix.example.com/_matrix/client/v3/login/sso/redirect/oidc-world",
        );
        expect(redirect.searchParams.get("redirectUrl")).toBe("http://pusher.test/matrix-callback");
        // /matrix-callback reads it to come back to the map.
        expect(res.cookies.playUri).toBe(PLAY_URI);
    });

    it("/login-matrix refuses a playUri on another domain", async () => {
        mocks.verifyDomain.mockResolvedValue(false);
        const res = fakeResponse();

        await setup()("/login-matrix")(
            { body: { token: "wa-token", playUri: "https://evil.example.com/" } } as unknown as Request,
            res as unknown as Response,
        );

        expect(res.statusCode).toBe(400);
        expect(res.redirectedTo).toBeUndefined();
        expect(res.cookies.playUri).toBeUndefined();
    });

    it("/login-matrix refuses an invalid token", async () => {
        mocks.verifyJWTToken.mockRejectedValue(new Error("invalid"));
        const res = fakeResponse();

        await setup()("/login-matrix")(
            { body: { token: "forged", playUri: PLAY_URI } } as unknown as Request,
            res as unknown as Response,
        );

        expect(res.statusCode).toBe(401);
        expect(res.redirectedTo).toBeUndefined();
    });
});
