import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Application, Request, Response } from "express";

const mocks = vi.hoisted(() => ({
    rpInitiatedLogout: true,
    endSessionUrl: vi.fn(),
    fetchMapDetails: vi.fn(),
    getUserInfo: vi.fn(),
}));

vi.mock("../../src/pusher/services/OpenIDClient", () => ({
    openIDClient: {
        logoutUser: vi.fn().mockResolvedValue(undefined),
        endSessionUrl: mocks.endSessionUrl,
        getUserInfo: mocks.getUserInfo,
    },
}));
vi.mock("../../src/pusher/services/JWTTokenManager", () => ({
    jwtTokenManager: {
        verifyJWTToken: vi.fn().mockResolvedValue({ accessToken: "access" }),
        createAuthToken: vi.fn().mockResolvedValue("wa-token"),
    },
}));
vi.mock("../../src/pusher/services/AdminService", () => ({
    adminService: { getCapabilities: vi.fn().mockResolvedValue({}), fetchMapDetails: mocks.fetchMapDetails },
}));
vi.mock("../../src/pusher/services/verifyDomain/VerifyDomainService", () => ({
    VerifyDomainService: { get: () => ({ verifyDomain: vi.fn().mockResolvedValue(true) }) },
}));
vi.mock("../../src/pusher/enums/EnvironmentVariable", async () => ({
    ...(await import("./mocks/pusherEnvironmentVariableMock")),
    OPID_CLIENT_ISSUER: "https://idp.example.com",
    get OPID_RP_INITIATED_LOGOUT() {
        return mocks.rpInitiatedLogout;
    },
}));

import { AuthenticateController } from "../../src/pusher/controllers/AuthenticateController";
import { FRONT_URL, OPID_CLIENT_REDIRECT_LOGOUT_URL } from "./mocks/pusherEnvironmentVariableMock";

type Handler = (req: Request, res: Response) => Promise<void>;

const PLAY_URI = "https://play.example.com/@/org/world/room";
const END_SESSION_URL = "https://idp.example.com/end-session?state=S";
const LOOPBACK = "http://127.0.0.1:4242/logout/callback/" + "a".repeat(64) + "?state=desktop-state";

function route(path: string): Handler {
    const routes = new Map<string, Handler>();
    const app = {
        get: (routePath: string, handler: Handler) => routes.set(routePath, handler),
        post: () => undefined,
        options: () => undefined,
    } as unknown as Application;
    new AuthenticateController(app);
    const handler = routes.get(path);
    if (!handler) throw new Error(`no ${path} route`);
    return handler;
}

function fakeResponse() {
    const res = {
        statusCode: 200,
        redirectedTo: undefined as string | undefined,
        cookies: new Map<string, { value: string; options: { path?: string } }>(),
        cleared: [] as string[],
        status(code: number) {
            res.statusCode = code;
            return res;
        },
        type: () => res,
        send: () => res,
        redirect(url: string) {
            res.redirectedTo = url;
        },
        cookie(name: string, value: string, options: { path?: string }) {
            res.cookies.set(name, { value, options });
            return res;
        },
        clearCookie(name: string) {
            res.cleared.push(name);
            return res;
        },
    };
    return res;
}

async function signOut(query: Record<string, string>, cookies: Record<string, string> = {}) {
    const res = fakeResponse();
    await route("/logout")(
        { query: { playUri: PLAY_URI, token: "wa-token", ...query }, cookies } as unknown as Request,
        res as unknown as Response,
    );
    return res;
}

async function backFromSignOut(query: Record<string, string>, cookies: Record<string, string>) {
    const res = fakeResponse();
    await route("/logout-callback")({ query, cookies } as unknown as Request, res as unknown as Response);
    return res;
}

describe("AuthenticateController RP-initiated logout", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        mocks.rpInitiatedLogout = true;
        mocks.endSessionUrl.mockResolvedValue(END_SESSION_URL);
        mocks.fetchMapDetails.mockResolvedValue({
            group: null,
            authenticationMandatory: true,
            opidLogoutRedirectUrl: null,
        });
    });

    it("keeps the ID token of the sign-in for the sign-out only", async () => {
        mocks.getUserInfo.mockResolvedValue({ email: "user@example.com", id_token: "id-token" });
        const res = fakeResponse();
        await route("/openid-callback")(
            { query: {}, cookies: { playUri: PLAY_URI } } as unknown as Request,
            res as unknown as Response,
        );

        expect(res.cookies.get("oidc_id_token")).toEqual({
            value: "id-token",
            options: expect.objectContaining({ path: "/logout", httpOnly: true }),
        });
    });

    it("sends the user to the provider's sign-out with the ID token and a state", async () => {
        const worldSignOutPage = "https://idp.example.com/oauth/logout?redirect=x";
        mocks.fetchMapDetails.mockResolvedValue({
            group: null,
            authenticationMandatory: true,
            opidLogoutRedirectUrl: worldSignOutPage,
        });
        const res = await signOut({ redirect: worldSignOutPage }, { oidc_id_token: "id-token" });

        expect(res.redirectedTo).toBe(END_SESSION_URL);
        const state = res.cookies.get("logoutState")?.value;
        expect(mocks.endSessionUrl).toHaveBeenCalledWith("id-token", state);
        expect(res.cookies.get("playUri")?.value).toBe(PLAY_URI);
        expect(res.cleared).toContain("oidc_id_token");
        // The administration's own sign-out page is what the provider's sign-out replaces.
        expect((await backFromSignOut({ state: "S" }, { playUri: PLAY_URI, logoutState: "S" })).redirectedTo).toBe(
            PLAY_URI,
        );
    });

    it("takes the user to the world's page after the sign-out, as the admin gives it", async () => {
        mocks.fetchMapDetails.mockResolvedValue({
            group: null,
            authenticationMandatory: true,
            opidLogoutRedirectUrl: "https://customer.example.com/bye",
        });
        const cookies = { playUri: PLAY_URI, logoutState: "S" };

        expect((await backFromSignOut({ state: "S" }, cookies)).redirectedTo).toBe("https://customer.example.com/bye");
        // Not on the way back from a world's own sign-out page (the setting off), nor to the desktop app.
        expect((await backFromSignOut({}, { playUri: PLAY_URI })).redirectedTo).toBe(PLAY_URI);
        expect(
            (await backFromSignOut({ state: "S" }, { ...cookies, desktopLogoutCallbackUrl: LOOPBACK })).redirectedTo,
        ).toMatch(/^http:\/\/127\.0\.0\.1:4242\//);
    });

    it("falls back to the world's own sign-out page when the provider has no end_session_endpoint", async () => {
        mocks.endSessionUrl.mockResolvedValue(undefined);
        const res = await signOut({ redirect: "https://idp.example.com/oauth/logout" });

        const redirect = new URL(res.redirectedTo ?? "");
        expect(redirect.pathname).toBe("/oauth/logout");
        expect(redirect.searchParams.get("post_logout_redirect_uri")).toBe(OPID_CLIENT_REDIRECT_LOGOUT_URL);
    });

    it("leaves the provider's session alone when the setting is off", async () => {
        mocks.rpInitiatedLogout = false;
        const res = await signOut({});

        expect(mocks.endSessionUrl).not.toHaveBeenCalled();
        expect(res.redirectedTo).toBe(PLAY_URI);
    });

    it("comes back to the world, the desktop app, or nowhere on a wrong state", async () => {
        const cookies = { playUri: PLAY_URI, logoutState: "S" };

        expect((await backFromSignOut({ state: "S" }, cookies)).redirectedTo).toBe(PLAY_URI);
        expect((await backFromSignOut({ state: "other" }, cookies)).redirectedTo).toBe(FRONT_URL);
        const desktop = new URL(
            (await backFromSignOut({ state: "S" }, { ...cookies, desktopLogoutCallbackUrl: LOOPBACK })).redirectedTo ??
                "",
        );
        expect(desktop.origin).toBe("http://127.0.0.1:4242");
        expect(desktop.searchParams.get("url")).toBe(PLAY_URI);
    });
});
