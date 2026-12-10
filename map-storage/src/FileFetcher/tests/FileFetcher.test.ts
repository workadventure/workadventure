import { once } from "events";
import * as http from "http";
import type { AddressInfo } from "net";
import express from "express";
import { describe, expect, it, vi } from "vitest";
import type { FileSystemInterface } from "../../Upload/FileSystemInterface";

const env = vi.hoisted(() => ({
    PATH_PREFIX: "",
    USE_DOMAIN_NAME_IN_PATH: false,
    CACHE_CONTROL: "public, s-maxage=10",
}));
vi.mock("../../Enum/EnvironmentVariable", () => env);

const { proxyFiles } = await import("../FileFetcher");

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
    app.use(proxyFiles(fileSystem, overrideCacheControl));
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
