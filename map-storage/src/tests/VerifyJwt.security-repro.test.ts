import { createHmac } from "crypto";
import http from "http";
import type { AddressInfo } from "net";
import express from "express";
import { jwtVerify, SignJWT } from "jose";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "throwaway-token";
    process.env.PUSHER_URL = "http://play.test";
    delete process.env.SECRET_KEY; // the scenario: SECRET_KEY is unset
});

// Only the storage backend is stubbed (it would otherwise need a real storage directory). jose is the REAL library.
const wamState = vi.hoisted(() => ({ wam: "" }));
vi.mock("../fileSystem", () => ({
    fileSystem: { readFileAsString: () => Promise.resolve(wamState.wam) },
}));

import { verifyJWT } from "../Services/VerifyJwt";

// Security repro (local only): SECRET_KEY unset. An HS256 token "signed" with an empty key must be rejected.

function b64url(input: Buffer | string): string {
    return Buffer.from(input).toString("base64url");
}

/** Forges a token using plain HMAC-SHA256 over header.payload with an arbitrary key (including zero-length or whitespace). */
function forgeHmacToken(secretKey: string, payload: object): string {
    const signingInput = `${b64url(JSON.stringify({ alg: "HS256", typ: "JWT" }))}.${b64url(JSON.stringify(payload))}`;
    const signature = createHmac("sha256", Buffer.from(secretKey, "utf8")).update(signingInput).digest();
    return `${signingInput}.${b64url(signature)}`;
}

function forgeEmptyKeyToken(payload: object): string {
    return forgeHmacToken("", payload);
}

describe("map-storage verifyJWT with SECRET_KEY unset (security repro)", () => {
    let server: http.Server;
    let port: number;

    beforeAll(async () => {
        const app = express();
        app.get(
            "/private/files/{*splat}",
            (req, res, next) => {
                Promise.resolve(verifyJWT(req, res, next)).catch(next);
            },
            (_req, res) => {
                res.status(200).send("PROTECTED-FILE-CONTENT");
            },
        );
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

    it("diagnostic: does jose accept a zero-length HMAC key? (recorded, not asserted)", async () => {
        const emptyKey = new TextEncoder().encode("");
        let verifyResult: string;
        try {
            await jwtVerify(forgeEmptyKeyToken({ wamUrl: "http://x.test/a.wam" }), emptyKey);
            verifyResult = "ACCEPTED forged token";
        } catch (e) {
            verifyResult = `REJECTED (${(e as Error).name}: ${(e as Error).message})`;
        }
        let signResult: string;
        try {
            await new SignJWT({ a: 1 }).setProtectedHeader({ alg: "HS256" }).sign(emptyKey);
            signResult = "signing with empty key allowed";
        } catch (e) {
            signResult = `signing refused (${(e as Error).name}: ${(e as Error).message})`;
        }
        console.log(
            `[repro:C02a-5 diagnostic] node=${process.version} jwtVerify(empty key) -> ${verifyResult}; SignJWT -> ${signResult}`,
        );
        expect(true).toBe(true);
    });

    it("rejects a token signed with an empty key and does not serve the protected file", async () => {
        const wamUrl = `http://127.0.0.1:${port}/maps/map.wam`;
        const fileUrl = `http://127.0.0.1:${port}/private/files/secret.txt`;
        // An area without restrictions that references the file: this is the "attacker picks wamUrl" precondition.
        wamState.wam = JSON.stringify({
            version: "1.0.0",
            mapUrl: "./map.tmj",
            entities: {},
            areas: [
                {
                    id: "a1",
                    name: "area",
                    x: 0,
                    y: 0,
                    width: 10,
                    height: 10,
                    visible: true,
                    properties: [{ id: "p1", type: "openFile", link: fileUrl, name: null }],
                },
            ],
            entityCollections: [],
        });

        const token = forgeEmptyKeyToken({ wamUrl, tags: ["admin"] });
        const res = await fetch(`http://127.0.0.1:${port}/private/files/secret.txt?token=${token}`);
        const body = await res.text();
        console.log(
            `[repro:C02a-5] forged empty-key token -> status=${res.status} servedProtectedFile=${body.includes("PROTECTED-FILE-CONTENT")}`,
        );

        expect(body).not.toContain("PROTECTED-FILE-CONTENT");
        expect(res.status).toBe(403);
    });
});

// Positive control: proves the harness above would serve the file if a token were accepted. Same wiring, but with a
// real SECRET_KEY and a token legitimately signed with it. Without this, a green result above could hide a broken harness.
describe("harness positive control (SECRET_KEY set, legitimately signed token)", () => {
    it("serves the protected file for a correctly signed token", async () => {
        vi.resetModules();
        process.env.SECRET_KEY = "throwaway-control-secret-key-0123456789";
        const { verifyJWT: verifyWithKey } = await import("../Services/VerifyJwt");
        delete process.env.SECRET_KEY;

        const app = express();
        app.get(
            "/private/files/{*splat}",
            (req, res, next) => {
                Promise.resolve(verifyWithKey(req, res, next)).catch(next);
            },
            (_req, res) => {
                res.status(200).send("PROTECTED-FILE-CONTENT");
            },
        );
        const server = http.createServer(app);
        await new Promise<void>((resolve) => {
            server.listen(0, "127.0.0.1", () => resolve());
        });
        const port = (server.address() as AddressInfo).port;
        try {
            const fileUrl = `http://127.0.0.1:${port}/private/files/secret.txt`;
            wamState.wam = JSON.stringify({
                version: "1.0.0",
                mapUrl: "./map.tmj",
                entities: {},
                areas: [
                    {
                        id: "a1",
                        name: "area",
                        x: 0,
                        y: 0,
                        width: 10,
                        height: 10,
                        visible: true,
                        properties: [{ id: "p1", type: "openFile", link: fileUrl, name: null }],
                    },
                ],
                entityCollections: [],
            });
            const token = await new SignJWT({ wamUrl: `http://127.0.0.1:${port}/maps/map.wam` })
                .setProtectedHeader({ alg: "HS256" })
                .sign(new TextEncoder().encode("throwaway-control-secret-key-0123456789"));
            const res = await fetch(`${fileUrl}?token=${token}`);
            const body = await res.text();
            console.log(
                `[repro:C02a-5 control] legit token -> status=${res.status} served=${body.includes("PROTECTED-FILE-CONTENT")}`,
            );
            expect(res.status).toBe(200);
            expect(body).toContain("PROTECTED-FILE-CONTENT");
        } finally {
            await new Promise<void>((resolve) => {
                server.close(() => resolve());
            });
        }
    });
});

describe("verifyJWT SECRET_KEY edge cases (empty, whitespace-only, short keys)", () => {
    async function runWithConfiguredSecret(configuredKey: string, tokenSigningKey: string) {
        vi.resetModules();
        vi.stubEnv("SECRET_KEY", configuredKey);
        const { verifyJWT: verifyWithConfigured } = await import("../Services/VerifyJwt");
        vi.unstubAllEnvs();

        const app = express();
        app.get(
            "/private/files/{*splat}",
            (req, res, next) => {
                Promise.resolve(verifyWithConfigured(req, res, next)).catch(next);
            },
            (_req, res) => {
                res.status(200).send("PROTECTED-FILE-CONTENT");
            },
        );
        const server = http.createServer(app);
        await new Promise<void>((resolve) => {
            server.listen(0, "127.0.0.1", () => resolve());
        });
        const port = (server.address() as AddressInfo).port;
        try {
            const wamUrl = `http://127.0.0.1:${port}/maps/map.wam`;
            const fileUrl = `http://127.0.0.1:${port}/private/files/secret.txt`;
            wamState.wam = JSON.stringify({
                version: "1.0.0",
                mapUrl: "./map.tmj",
                entities: {},
                areas: [
                    {
                        id: "a1",
                        name: "area",
                        x: 0,
                        y: 0,
                        width: 10,
                        height: 10,
                        visible: true,
                        properties: [{ id: "p1", type: "openFile", link: fileUrl, name: null }],
                    },
                ],
                entityCollections: [],
            });
            const token = forgeHmacToken(tokenSigningKey, { wamUrl, tags: ["admin"] });
            const res = await fetch(`${fileUrl}?token=${token}`);
            const body = await res.text();
            return { status: res.status, servedProtectedFile: body.includes("PROTECTED-FILE-CONTENT") };
        } finally {
            await new Promise<void>((resolve) => {
                server.close(() => resolve());
            });
        }
    }

    it.each([
        ["empty string", ""],
        ["whitespace-only", "   "],
    ])("rejects (403) when SECRET_KEY is %s even if token is signed with that exact value", async (_label, key) => {
        const result = await runWithConfiguredSecret(key, key);
        console.log(
            `[repro:C02a-5 node=${process.version} configured=${JSON.stringify(key)} forgedWith=same] status=${result.status} servedProtectedFile=${result.servedProtectedFile}`,
        );
        expect(result.servedProtectedFile).toBe(false);
        expect(result.status).toBe(403);
    });

    it.each([
        ["1-char", "a"],
        ["short", "short"],
    ])("rejects forged empty-key token when SECRET_KEY is %s and records HMAC behavior", async (_label, key) => {
        const emptyForge = await runWithConfiguredSecret(key, "");
        const matchingKey = await runWithConfiguredSecret(key, key);
        console.log(
            `[repro:C02a-5 node=${process.version} configured=${JSON.stringify(key)}] emptyForgeStatus=${emptyForge.status} matchingKeyStatus=${matchingKey.status} matchingServed=${matchingKey.servedProtectedFile}`,
        );
        expect(emptyForge.servedProtectedFile).toBe(false);
        expect(emptyForge.status).toBe(403);
    });
});
