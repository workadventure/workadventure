import { once } from "events";
import http from "http";
import type { AddressInfo } from "net";
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

// Hoisted above the imports below: EnvironmentVariable exits the process when these are missing.
vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
    process.env.SECRET_KEY = "secret";
    // Several worlds share the storage, each in a folder named after its domain.
    process.env.USE_DOMAIN_NAME_IN_PATH = "true";
});

vi.mock("../../fileSystem", () => ({
    fileSystem: {
        readFileAsString: vi.fn(),
        serveStaticFile: vi.fn((virtualPath: string, res: { send: (body: string) => void }) => res.send(virtualPath)),
    },
}));

import express from "express";
import { SignJWT } from "jose";
import type { FileSystemInterface } from "../../Upload/FileSystemInterface";
import { fileSystem } from "../../fileSystem";
import { verifyJWT } from "../../Services/VerifyJwt";
import { isPrivatePath, notFound, proxyFiles } from "../FileFetcher";

const VICTIM_FILE = "http://victim.test/private/files/doc-0b8e3b9e-4f0a-4c1e-9d5b-2a6f1c7e8d90.pdf";

/** The map of a world, with an area opening a file. */
function wamLinking(link: string): string {
    return JSON.stringify({
        version: "1.0.0",
        mapUrl: "map.tmj",
        entities: {},
        entityCollections: [],
        areas: [
            {
                id: "area",
                name: "docs",
                x: 0,
                y: 0,
                width: 1,
                height: 1,
                visible: true,
                properties: [{ id: "prop", type: "openFile", link, name: "doc.pdf" }],
            },
        ],
    });
}

/** The token the pusher hands to a user of the world whose map is wamUrl. */
function tokenFor(wamUrl: string): Promise<string> {
    return new SignJWT({ wamUrl, tags: [] })
        .setProtectedHeader({ alg: "HS256" })
        .setExpirationTime("1h")
        .sign(new TextEncoder().encode("secret"));
}

describe("isPrivatePath", () => {
    it("sees private/ however the decoded path spells it", () => {
        for (const spelling of [
            "/private/files/x.png",
            "//private/files/x.png",
            "/PRIVATE/files/x.png",
            "/./private/files/x.png",
            "/maps/../private/files/x.png",
        ]) {
            expect(isPrivatePath(spelling), spelling).toBe(true);
        }
    });

    it("leaves the public files alone", () => {
        expect(isPrivatePath("/maps/office.wam")).toBe(false);
        expect(isPrivatePath("/maps/private/office.wam")).toBe(false);
        expect(isPrivatePath("/private-maps/office.wam")).toBe(false);
    });
});

describe("serving files", () => {
    let server: http.Server;
    let port: number;

    beforeAll(async () => {
        // Wired like index.ts.
        const app = express();
        app.get(
            "/private/files/{*splat}",
            (req, res, next) => {
                Promise.resolve(verifyJWT(req, res, next)).catch(next);
            },
            proxyFiles(fileSystem, { allowPrivate: true }),
        );
        app.use(proxyFiles(fileSystem));
        app.use(notFound);
        server = app.listen(0);
        await new Promise<void>((resolve) => {
            server.once("listening", () => resolve());
        });
        port = (server.address() as AddressInfo).port;
    });

    afterAll(() => {
        server.close();
    });

    beforeEach(() => {
        vi.mocked(fileSystem.serveStaticFile).mockClear();
    });

    /** Sends the path as-is (no client-side normalization), with the given headers (the world's host at least). */
    function request(
        method: string,
        path: string,
        headers: Record<string, string>,
    ): Promise<{ status: number; body: string }> {
        return new Promise((resolve, reject) => {
            const req = http.request({ port, method, path, headers }, (res) => {
                let body = "";
                res.on("data", (chunk: Buffer) => (body += chunk.toString()));
                res.on("end", () => resolve({ status: res.statusCode ?? 0, body }));
            });
            req.on("error", reject);
            req.end();
        });
    }

    it("serves a file linked by the map of the token's world", async () => {
        vi.mocked(fileSystem.readFileAsString).mockResolvedValue(wamLinking(VICTIM_FILE));
        const token = await tokenFor("http://victim.test/office.wam");

        const response = await request("GET", `${new URL(VICTIM_FILE).pathname}?token=${token}`, {
            host: "victim.test",
        });

        expect(response).toEqual({
            status: 200,
            body: "victim.test/private/files/doc-0b8e3b9e-4f0a-4c1e-9d5b-2a6f1c7e8d90.pdf",
        });
    });

    it("refuses a token of another world, even when that world's map links the file", async () => {
        vi.mocked(fileSystem.readFileAsString).mockResolvedValue(wamLinking(VICTIM_FILE));
        const token = await tokenFor("http://attacker.test/office.wam");

        const response = await request("GET", `${new URL(VICTIM_FILE).pathname}?token=${token}`, {
            host: "victim.test",
        });

        expect(response.status).toBe(403);
        expect(fileSystem.serveStaticFile).not.toHaveBeenCalled();
    });

    it("serves no private file without a token, however the request is made", async () => {
        const file = new URL(VICTIM_FILE).pathname.substring("/private/files/".length);
        const victim = { host: "victim.test" };
        const attacker = { host: "attacker.test" };
        for (const [method, path, headers] of [
            ["GET", `/private/files/${file}`, victim],
            ["POST", `/private/files/${file}`, victim],
            ["GET", `/%70rivate/files/${file}`, victim],
            ["GET", `//private/files/${file}`, victim],
            ["GET", `/./private/files/${file}`, victim],
            ["GET", `/x/%2e%2e/%2e%2e/victim.test/private/files/${file}`, attacker],
            ["GET", `/x%2f..%2f..%2fvictim.test/private/files/${file}`, attacker],
            // An empty or "." world would put the other world's folder in the path.
            ["GET", `/victim.test/private/files/${file}`, { ...attacker, "x-map-storage-host": "" }],
            ["GET", `/victim.test/private/files/${file}`, { ...attacker, "x-map-storage-host": "." }],
        ] as const) {
            // eslint-disable-next-line no-await-in-loop
            const response = await request(method, path, headers);
            expect(response.status, `${method} ${path}`).toBeGreaterThanOrEqual(400);
        }
        expect(fileSystem.serveStaticFile).not.toHaveBeenCalled();
    });

    it("still serves public files to anyone", async () => {
        const response = await request("GET", "/maps/tiles.png", { host: "victim.test" });

        expect(response).toEqual({ status: 200, body: "victim.test/maps/tiles.png" });
    });

    describe("caching an uploaded image", () => {
        const IMAGE = "0b8e3b9e-4f0a-4c1e-9d5b-2a6f1c7e8d90-chair.png";

        // The map editor shows a custom entity as soon as it is sent, so its image is requested before it is stored.
        it("does not let the 404 be cached while the image is not stored yet", async () => {
            const url = `http://localhost:${port}/entities/${IMAGE}`;
            vi.mocked(fileSystem.serveStaticFile).mockImplementationOnce((virtualPath, res, next) => next());

            const missing = await fetch(url);
            expect(missing.status).toBe(404);
            expect(missing.headers.get("cache-control")).toBe("no-store");

            const stored = await fetch(url);
            expect(stored.status).toBe(200);
            expect(stored.headers.get("cache-control")).toBe("public, max-age=31536000, immutable");
        });

        it("does not let the 404 of a private image be cached either", async () => {
            const url = `http://localhost:${port}/private/files/${IMAGE}`;
            vi.mocked(fileSystem.readFileAsString).mockResolvedValue(wamLinking(url));
            vi.mocked(fileSystem.serveStaticFile).mockImplementationOnce((virtualPath, res, next) => next());

            const missing = await fetch(`${url}?token=${await tokenFor("http://localhost/office.wam")}`);

            expect(fileSystem.serveStaticFile).toHaveBeenCalledOnce();
            expect(missing.status).toBe(404);
            expect(missing.headers.get("cache-control")).toBe("no-store");
        });
    });
});

function createStubFileSystem(): FileSystemInterface {
    return {
        serveStaticFile: vi.fn((_virtualPath: string, res: express.Response) => {
            res.status(200).send("ok");
        }),
    } as unknown as FileSystemInterface;
}

async function fetchCacheControl(
    fileSystem: FileSystemInterface,
    urlPath: string,
    overrideCacheControl?: string,
): Promise<string | undefined> {
    const app = express();
    app.use(
        proxyFiles(fileSystem, {
            allowPrivate: overrideCacheControl !== undefined,
            cacheControl: overrideCacheControl,
        }),
    );
    const server = app.listen(0);
    await once(server, "listening");
    try {
        const { port } = server.address() as AddressInfo;
        const response = await new Promise<http.IncomingMessage>((resolve, reject) => {
            const req = http.get(`http://127.0.0.1:${port}${urlPath}`, resolve);
            req.on("error", reject);
        });
        response.resume();
        return response.headers["cache-control"];
    } finally {
        server.close();
    }
}

describe("proxyFiles Cache-Control", () => {
    it("applies the explicit private override even for UUID-named static files", async () => {
        const fileSystem = createStubFileSystem();
        const uuid = "0b8e3b9e-4f0a-4c1e-9d5b-2a6f1c7e8d90";

        expect(await fetchCacheControl(fileSystem, `/private/files/doc-${uuid}.pdf`, "private, no-store")).toBe(
            "private, no-store",
        );
        expect(await fetchCacheControl(fileSystem, `/private/files/logo-${uuid}.png`, "private, no-store")).toBe(
            "private, no-store",
        );
        expect(await fetchCacheControl(fileSystem, `/private/files/diagram-${uuid}.svg`, "private, no-store")).toBe(
            "private, no-store",
        );
    });

    it("applies CACHE_CONTROL to normal public files and immutable to hashed/UUID assets", async () => {
        const fileSystem = createStubFileSystem();
        const uuid = "0b8e3b9e-4f0a-4c1e-9d5b-2a6f1c7e8d90";

        expect(await fetchCacheControl(fileSystem, "/normal-file.js")).toBe("public, s-maxage=10");
        expect(await fetchCacheControl(fileSystem, "/immutable.a45b7e8f.js")).toBe(
            "public, max-age=31536000, immutable",
        );
        expect(await fetchCacheControl(fileSystem, `/assets/logo-${uuid}.png`)).toBe(
            "public, max-age=31536000, immutable",
        );
    });
});
