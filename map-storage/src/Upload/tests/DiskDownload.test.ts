import { chmod, mkdir, mkdtemp, open, readdir, rm, stat } from "node:fs/promises";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import express from "express";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DiskFileSystem } from "../DiskFileSystem";

vi.mock("../../Services/MapListService", () => ({ MapListService: { CACHE_NAME: "__cache.json" } }));

describe("disk downloads", () => {
    let root: string;
    let files: DiskFileSystem;
    let server: ReturnType<express.Application["listen"]>;
    let url: string;

    beforeEach(async () => {
        root = await mkdtemp(join(tmpdir(), "wa-range-"));
        files = new DiskFileSystem(root);
        await files.writeStringAsFile("clip.mp3", "0123456789");
        const app = express();
        app.use((req, res, next) => files.serveStaticFile(req.path.slice(1), res, next));
        server = app.listen(0);
        url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/clip.mp3`;
    });

    afterEach(async () => {
        server.close();
        await rm(root, { recursive: true, force: true });
    });

    it("only resumes from an exact file date", async () => {
        const head = await fetch(url, { method: "HEAD" });
        const modified = head.headers.get("last-modified")!;
        const tag = head.headers.get("etag")!;
        expect(tag).toMatch(/^W\//);
        const resume = (validator: string) => fetch(url, { headers: { Range: "bytes=3-5", "If-Range": validator } });
        const part = await resume(modified);
        expect(part.status).toBe(206);
        expect(part.headers.get("content-range")).toBe("bytes 3-5/10");
        expect(await part.text()).toBe("345");
        await Promise.all(
            [tag, tag.slice(2), "Fri, 01 Jan 2100 00:00:00 GMT"].map(async (validator) => {
                const full = await resume(validator);
                expect(full.status).toBe(200);
                expect(full.headers.has("content-range")).toBe(false);
                expect(await full.text()).toBe("0123456789");
            }),
        );
    });

    it("combines adjacent ranges, clamps long suffixes and rejects out-of-bounds requests without caching", async () => {
        const get = (range: string, method = "GET") => fetch(url, { method, headers: { Range: range } });
        const suffix = await get("bytes=-99");
        expect(suffix.status).toBe(206);
        expect(await suffix.text()).toBe("0123456789");
        const head = await get("bytes=5-6,2-4", "HEAD");
        expect(head.headers.get("content-range")).toBe("bytes 2-6/10");
        expect(head.headers.get("content-length")).toBe("5");
        expect(await head.text()).toBe("");
        const invalid = await get("bytes=10-");
        expect(invalid.status).toBe(416);
        expect(invalid.headers.get("content-range")).toBe("bytes */10");
        expect(invalid.headers.get("cache-control")).toBe("no-store");
    });

    it("checks cache validators before ranges and keeps hidden files private", async () => {
        const head = await fetch(url, { method: "HEAD" });
        const tag = head.headers.get("etag")!;
        const cached = await fetch(url, { headers: { Range: "bytes=99-", "If-None-Match": tag.slice(2) } });
        expect(cached.status).toBe(304);
        const failed = await fetch(url, { headers: { Range: "bytes=1-2", "If-Match": '"old"' } });
        expect(failed.status).toBe(412);
        await files.writeStringAsFile(".hidden", "hidden");
        expect((await fetch(new URL("/.hidden", url))).status).toBe(404);
    });

    it("requires a strong match before checking freshness or a range", async () => {
        const head = await fetch(url, { method: "HEAD" });
        const tag = head.headers.get("etag")!;
        const old = "Wed, 21 Oct 2015 07:28:00 GMT";
        const failed = await fetch(url, { headers: { "If-Match": tag, "If-None-Match": "*", Range: "bytes=99-" } });
        expect(failed.status).toBe(412);
        expect(failed.headers.get("cache-control")).toBe("no-store");
        const stale = await fetch(url, { method: "HEAD", headers: { "If-Unmodified-Since": old } });
        expect(stale.status).toBe(412);
        const current = await fetch(url, {
            headers: { "If-Match": "*", "If-Unmodified-Since": old, Range: "bytes=2-3" },
        });
        expect(current.status).toBe(206);
        expect(await current.text()).toBe("23");
    });

    it("preserves restricted file permissions and removes failed staging files", async () => {
        const path = join(root, "clip.mp3");
        await chmod(path, 0o600);
        await files.writeStringAsFile("clip.mp3", "replaced");
        expect((await stat(path)).mode & 0o777).toBe(0o600);
        await mkdir(join(root, "directory"));
        await expect(files.writeStringAsFile("directory", "invalid")).rejects.toThrow();
        expect((await readdir(root)).sort()).toEqual(["clip.mp3", "directory"]);
    });

    it("keeps active readers on the old version when a file is overwritten", async () => {
        const reader = await open(join(root, "clip.mp3"), "r");
        try {
            await files.writeByteArrayAsFile("clip.mp3", Buffer.from("new"));
            expect(await reader.readFile("utf8")).toBe("0123456789");
            expect(await (await fetch(url)).text()).toBe("new");
        } finally {
            await reader.close();
        }
    });
});
