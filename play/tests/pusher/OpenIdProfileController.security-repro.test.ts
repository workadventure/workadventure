import http from "http";
import type { AddressInfo } from "net";
import express from "express";
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const envState = vi.hoisted(() => ({
    issuer: "https://idp.example",
}));

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => ({
    get OPID_CLIENT_ISSUER() {
        return envState.issuer;
    },
}));

const checkTokenAuth = vi.fn();
vi.mock("../../src/pusher/services/OpenIDClient", () => ({
    openIDClient: { checkTokenAuth: (...args: unknown[]) => checkTokenAuth(...args) },
}));

import { OpenIdProfileController } from "../../src/pusher/controllers/OpenIdProfileController";

// Security repro (local only): real Express app + real controller. Only the identity provider call is stubbed: it
// returns the profile an attacker-controlled account would have (markup in name/email, javascript:/data: picture URL).

describe("OpenIdProfileController (security repro)", () => {
    let server: http.Server;
    let port: number;

    beforeAll(async () => {
        const app = express();
        new OpenIdProfileController(app);
        server = http.createServer(app);
        await new Promise<void>((resolve) => {
            server.listen(0, "127.0.0.1", () => resolve());
        });
        port = (server.address() as AddressInfo).port;
    });

    afterAll(async () => {
        await new Promise<void>((resolve) => {
            server.close(() => resolve());
        });
    });

    beforeEach(() => {
        envState.issuer = "https://idp.example";
        checkTokenAuth.mockReset();
    });

    async function getProfileResponse(query = "accessToken=throwaway"): Promise<{ status: number; body: string }> {
        const res = await fetch(`http://127.0.0.1:${port}/profile?${query}`);
        return { status: res.status, body: await res.text() };
    }

    it("escapes markup in name and email", async () => {
        checkTokenAuth.mockResolvedValue({
            name: "<img src=x onerror=alert(1)>",
            email: "</p><script>alert(2)</script>",
            profile: undefined,
            tags: undefined,
        });
        const { body: html } = await getProfileResponse();
        console.log(
            `[repro:C01-4a] rawImgTag=${html.includes("<img src=x onerror=alert(1)>")} rawScript=${html.includes("<script>alert(2)</script>")}`,
        );
        expect(html).not.toContain("<img src=x onerror=alert(1)>");
        expect(html).not.toContain("<script>alert(2)</script>");
        expect(html).toContain("&lt;img src=x onerror=alert(1)&gt;");
    });

    it("escapes markup in tags", async () => {
        checkTokenAuth.mockResolvedValue({
            name: "n",
            email: "e",
            profile: undefined,
            tags: ["<b onmouseover=alert(3)>"],
        });
        const { body: html } = await getProfileResponse();
        expect(html).not.toContain("<b onmouseover=alert(3)>");
    });

    it.each([
        ["lowercase javascript:", "javascript:alert(4)"],
        ["uppercase JAVASCRIPT:", "JAVASCRIPT:alert(1)"],
        ["leading whitespace+control chars", "\t\n javascript:alert(1)"],
        ["embedded tab in scheme", "java\tscript:alert(1)"],
        ["data:text/html", "data:text/html,<script>alert(1)</script>"],
    ])("refuses unsafe picture URL (%s)", async (_label, profileUrl) => {
        checkTokenAuth.mockResolvedValue({ name: "n", email: "e", profile: profileUrl, tags: undefined });
        const { body: html } = await getProfileResponse();
        const hasFallback = html.includes('src="/static/images/logo-WA-min.png"');
        console.log(`[repro:C01-4b ${_label}] fallbackUsed=${hasFallback} hasJavascript=${/javascript:/i.test(html)} hasData=${/data:text\/html/i.test(html)}`);
        expect(hasFallback).toBe(true);
        expect(html).not.toMatch(/javascript:/i);
        expect(html).not.toMatch(/data:text\/html/i);
    });

    it.each([
        ["double-quote", 'https://x.example/a.png" onerror="alert(5)'],
        ["single-quote", "https://x.example/a.png' onerror='alert(5)"],
        ["backtick", "/static/a.png` onerror=`alert(5)"],
    ])("does not let a picture URL break out of the src attribute (%s)", async (_label, profileUrl) => {
        checkTokenAuth.mockResolvedValue({
            name: "n",
            email: "e",
            profile: profileUrl,
            tags: undefined,
        });
        const { body: html } = await getProfileResponse();
        const rawBacktickAttr = html.includes("` onerror=`");
        const rawQuoteAttr = html.includes('" onerror="') || html.includes("' onerror='");
        console.log(`[repro:C01-4c ${_label}] rawQuoteAttr=${rawQuoteAttr} rawBacktickAttr=${rawBacktickAttr}`);
        expect(rawQuoteAttr).toBe(false);
        expect(rawBacktickAttr).toBe(false);
    });

    it("fails closed without invoking OpenIDClient when no OpenID provider is configured", async () => {
        envState.issuer = "";
        checkTokenAuth.mockRejectedValue(new TypeError("Invalid URL"));
        const { status, body } = await getProfileResponse();
        console.log(`[repro:C01-4 unconfigured] status=${status} checkTokenAuthCalls=${checkTokenAuth.mock.calls.length} body=${JSON.stringify(body)}`);
        expect(checkTokenAuth).not.toHaveBeenCalled();
        expect(status).toBe(404);
    });
});
