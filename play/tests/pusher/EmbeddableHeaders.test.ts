import { describe, expect, it } from "vitest";

import { frontOrigin, isFrameable } from "../../src/pusher/services/EmbeddableHeaders";

const OWN = "https://play.workadventure.localhost";

describe("isFrameable", () => {
    it("uses the room origin for a relative front and respects an absolute front", () => {
        const room = "https://tenant.test:8443/~/office.wam";
        expect(frontOrigin("", room)).toBe("https://tenant.test:8443");
        expect(frontOrigin("/play", room)).toBe("https://tenant.test:8443");
        expect(frontOrigin(OWN, room)).toBe(OWN);
    });

    it.each([{ "x-frame-options": "SAMEORIGIN" }, { "content-security-policy": "frame-ancestors 'self'" }])(
        "checks the final page origin for %o",
        (headers) => {
            expect(isFrameable(headers, OWN, OWN + "/page")).toBe(true);
            expect(isFrameable(headers, OWN, OWN + ":8443/page")).toBe(false);
        },
    );

    it("requires every framing policy to allow the front", () => {
        const policy = "frame-ancestors *, frame-ancestors https://other.test";
        expect(isFrameable({ "content-security-policy": policy }, OWN)).toBe(false);
        expect(isFrameable({ "content-security-policy": policy.split(", ") }, OWN)).toBe(false);
        expect(isFrameable({ "content-security-policy": "default-src 'none', frame-ancestors *" }, OWN)).toBe(true);
    });

    it.each([
        ["https://play.test:8443", "https://play.test:8443", true],
        ["https://play.test:8444", "https://play.test:8443", false],
        ["https://play.test", "https://play.test:8443", false],
        ["https://play.test:443", "https://play.test", true],
        ["https://*.test:8443", "https://play.test:8443", true],
        ["https://play.test:*", "https://play.test:8443", true],
        ["https://play.test", "http://play.test", false],
        ["http://play.test", "https://play.test", true],
        ["https:", "http://play.test", false],
        ["play.test:8443", "https://play.test:8443", true],
    ])("matches frame-ancestors %s against %s", (source, origin, allowed) => {
        expect(isFrameable({ "content-security-policy": `frame-ancestors ${source}` }, origin)).toBe(allowed);
    });

    it("should allow a site that sends no framing header", () => {
        expect(isFrameable({}, OWN)).toBe(true);
    });

    it("should refuse X-Frame-Options deny and sameorigin, case-insensitively", () => {
        expect(isFrameable({ "x-frame-options": "DENY" }, OWN)).toBe(false);
        expect(isFrameable({ "x-frame-options": "SameOrigin" }, OWN)).toBe(false);
    });

    it("should refuse a CSP frame-ancestors that does not name us (claude.ai regression)", () => {
        const headers = {
            "content-security-policy":
                "frame-ancestors 'self' chrome-extension://abc; frame-src https://x.frame.claudeusercontent.com; script-src 'self'",
        };

        expect(isFrameable(headers, OWN)).toBe(false);
    });

    it("should refuse frame-ancestors 'none'", () => {
        expect(isFrameable({ "content-security-policy": "frame-ancestors 'none'" }, OWN)).toBe(false);
    });

    it("should allow frame-ancestors that opens to everyone", () => {
        expect(isFrameable({ "content-security-policy": "default-src 'self'; frame-ancestors *" }, OWN)).toBe(true);
        expect(isFrameable({ "content-security-policy": "frame-ancestors https:" }, OWN)).toBe(true);
    });

    it("should allow frame-ancestors that names our host, exactly or by wildcard", () => {
        expect(
            isFrameable(
                { "content-security-policy": "frame-ancestors 'self' https://play.workadventure.localhost" },
                OWN,
            ),
        ).toBe(true);
        expect(isFrameable({ "content-security-policy": "frame-ancestors *.workadventure.localhost" }, OWN)).toBe(true);
        expect(isFrameable({ "content-security-policy": "frame-ancestors https://other.example" }, OWN)).toBe(false);
    });

    it("should let CSP override a permissive X-Frame-Options", () => {
        const headers = { "x-frame-options": "ALLOWALL", "content-security-policy": "frame-ancestors 'self'" };

        expect(isFrameable(headers, OWN)).toBe(false);
    });
});
