import type { AddressInfo } from "node:net";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import express from "express";
import { describe, expect, it, vi } from "vitest";
import { assetsProxy } from "./AssetsProxy";

describe("assetsProxy", () => {
    it("streams byte ranges and lets the front evaluate If-Range", async () => {
        const root = await mkdtemp(join(tmpdir(), "wa-front-"));
        const front = express().set("env", "test").use(express.static(root)).listen(0, "127.0.0.1");
        const proxy = express();
        const server = proxy.listen(0, "127.0.0.1");
        try {
            await Promise.all([once(front, "listening"), once(server, "listening")]);
            await writeFile(join(root, "clip.mp4"), "fixture");
            proxy.use(assetsProxy("http://127.0.0.1:" + (front.address() as AddressInfo).port));
            const url = "http://127.0.0.1:" + (server.address() as AddressInfo).port + "/clip.mp4";
            const head = await fetch(url, { method: "HEAD" });
            expect(head.headers.get("accept-ranges")).toBe("bytes");
            const modified = head.headers.get("last-modified");
            if (!modified) throw new Error("Missing Last-Modified header");
            const get = (range: string, validator: string) => fetch(url, { headers: { range, "if-range": validator } });
            const partial = await get("bytes=1-3", modified);
            expect(partial.status).toBe(206);
            expect(partial.headers.get("content-range")).toBe("bytes 1-3/7");
            expect(partial.headers.get("accept-ranges")).toBe("bytes");
            expect(await partial.text()).toBe("ixt");
            const invalid = await get("bytes=9-", modified);
            expect(invalid.status).toBe(416);
            expect(invalid.headers.get("content-range")).toBe("bytes */7");
            await invalid.body?.cancel();
            const stale = await get("bytes=1-3", new Date(0).toUTCString());
            expect(stale.status).toBe(200);
            expect(await stale.text()).toBe("fixture");
        } finally {
            server.close();
            front.close();
            await rm(root, { recursive: true, force: true });
        }
    });

    it("streams the front's file with its caching headers and forwards revalidation headers", async () => {
        const fetchFn = vi.fn<typeof fetch>().mockResolvedValue(
            new Response("self.addEventListener('fetch', () => {});", {
                status: 200,
                headers: { "content-type": "text/javascript", etag: '"abc"', "x-internal": "secret" },
            }),
        );
        const app = express();
        app.get("/service-worker-prod.js", assetsProxy("http://front.internal", fetchFn));
        const server = app.listen(0);
        try {
            const { port } = server.address() as AddressInfo;
            const response = await fetch(`http://127.0.0.1:${port}/service-worker-prod.js?v=1`, {
                headers: { "If-None-Match": '"old"' },
            });

            expect(response.status).toBe(200);
            expect(await response.text()).toBe("self.addEventListener('fetch', () => {});");
            expect(response.headers.get("content-type")).toBe("text/javascript");
            expect(response.headers.get("etag")).toBe('"abc"');
            expect(response.headers.get("x-internal")).toBeNull();
            expect(fetchFn).toHaveBeenCalledWith("http://front.internal/service-worker-prod.js?v=1", {
                method: "GET",
                headers: { "if-none-match": '"old"' },
            });
        } finally {
            server.close();
        }
    });
});
