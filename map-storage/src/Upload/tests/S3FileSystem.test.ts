import type { AddressInfo } from "net";
import { PassThrough, Readable } from "stream";
import { GetObjectCommand, ListObjectsV2Command, S3ServiceException, S3 } from "@aws-sdk/client-s3";
import express, { type Response } from "express";
import type ZipStream from "zip-stream";
import { describe, expect, it, vi } from "vitest";
import { MapListService } from "../../Services/MapListService";
import { ClientDisconnectedError, S3FileSystem } from "../S3FileSystem";

vi.mock("../../Services/MapListService", () => ({
    MapListService: { CACHE_NAME: "__cache.json" },
}));
vi.mock("../../Services/S3Client", () => ({
    s3UploadConcurrencyLimit: vi.fn(),
}));

describe("S3FileSystem", () => {
    it("resumes only the selected S3 version and evaluates conditional HEAD without fetching the body", async () => {
        const bucket = express();
        const reads: string[] = [];
        const modified = "Mon, 01 Jan 2024 00:00:00 GMT";
        bucket.use((req, res) => {
            const ignoresMatch = req.path.endsWith("/ignores-match.mp3");
            const replaced = req.method === "GET" && (ignoresMatch || req.path.endsWith("/race.mp3"));
            const bytes = replaced ? (ignoresMatch ? "abcdefghij" : "new") : "0123456789";
            const tag = replaced ? '"v2"' : '"v1"';
            res.set({ ETag: tag, "Last-Modified": modified, "Content-Length": String(bytes.length) });
            if (req.method === "HEAD") {
                res.end();
                return;
            }
            reads.push(req.get("range") ?? "whole");
            if (!ignoresMatch && req.get("if-match") && req.get("if-match") !== tag) {
                res.status(412).set("Content-Length", "0").end();
                return;
            }
            const span = /^bytes=(\d+)-(\d+)$/.exec(req.get("range") ?? "");
            if (!span) {
                res.end(bytes);
                return;
            }
            const part = bytes.slice(Number(span[1]), Number(span[2]) + 1);
            res.status(206)
                .set("Content-Range", `bytes ${span[1]}-${span[2]}/${bytes.length}`)
                .set("Content-Length", String(part.length))
                .end(part);
        });
        const storage = bucket.listen(0);
        const endpoint = (server: typeof storage) => `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
        const s3 = new S3({
            endpoint: endpoint(storage),
            requestHandler: { httpAgent: { maxSockets: 1 } },
            forcePathStyle: true,
            region: "us-east-1",
            credentials: { accessKeyId: "fixture", secretAccessKey: "fixture" },
        });
        const files = new S3FileSystem(s3, "maps");
        const app = express();
        app.use((req, res, next) => files.serveStaticFile(req.path.slice(1), res, next));
        const web = app.listen(0);
        const request = (range: string, headers: Record<string, string> = {}, method = "GET", name = "sound.mp3") =>
            fetch(`${endpoint(web)}/${name}`, { method, headers: { Range: range, ...headers } });
        try {
            const head = await request("bytes=2-4", {}, "HEAD");
            expect(head.status).toBe(206);
            expect(head.headers.get("content-range")).toBe("bytes 2-4/10");
            expect(head.headers.get("content-length")).toBe("3");
            expect(head.headers.get("last-modified")).toBe(modified);
            expect(await head.text()).toBe("");
            const cached = await request("bytes=99-", { "If-None-Match": 'W/"v1"', "Cache-Control": "max-age=0" });
            expect(cached.status).toBe(304);
            const invalid = await request("bytes=10-");
            expect(invalid.status).toBe(416);
            expect(invalid.headers.get("content-range")).toBe("bytes */10");
            expect(invalid.headers.get("cache-control")).toBe("no-store");
            const rejected = await request("bytes=99-", { "If-Match": 'W/"v1"', "If-None-Match": '"v1"' });
            expect(rejected.status).toBe(412);
            expect(rejected.headers.get("cache-control")).toBe("no-store");
            const older = await request(
                "bytes=1-2",
                { "If-Unmodified-Since": "Sun, 31 Dec 2023 23:59:59 GMT" },
                "HEAD",
            );
            expect(older.status).toBe(412);
            const valid = await request(
                "bytes=1-2",
                { "If-Match": '"old", "v1"', "If-Unmodified-Since": "Sun, 31 Dec 2023 23:59:59 GMT" },
                "HEAD",
            );
            expect(valid.status).toBe(206);
            expect(reads).toEqual([]);
            await Promise.all(
                ['"v1"', modified].map(async (validator) => {
                    const part = await request("bytes=4-6,2-3", { "If-Range": validator });
                    expect(part.status).toBe(206);
                    expect(part.headers.get("accept-ranges")).toBe("bytes");
                    expect(part.headers.get("content-range")).toBe("bytes 2-6/10");
                    expect(await part.text()).toBe("23456");
                }),
            );
            expect(reads).toEqual(["bytes=2-6", "bytes=2-6"]);
            const suffix = await request("bytes=-99");
            expect(suffix.status).toBe(206);
            expect(await suffix.text()).toBe("0123456789");
            await Promise.all(
                ['W/"v1"', '"old"', "Fri, 01 Jan 2100 00:00:00 GMT"].map(async (validator) => {
                    const full = await request("bytes=99-", { "If-Range": validator });
                    expect(full.status).toBe(200);
                    expect(await full.text()).toBe("0123456789");
                }),
            );
            const disjoint = await request("bytes=0-1,8-9");
            expect(disjoint.status).toBe(200);
            expect(await disjoint.text()).toBe("0123456789");
            const raced = await request("bytes=5-", { "If-Match": '"v1"' }, "GET", "race.mp3");
            expect(raced.status).toBe(412);
            expect(await raced.text()).toBe("");
            const changed = await request("bytes=5-", { "If-Range": '"v1"' }, "GET", "race.mp3");
            expect(changed.status).toBe(200);
            expect(changed.headers.get("etag")).toBe('"v2"');
            expect(changed.headers.has("content-range")).toBe(false);
            expect(await changed.text()).toBe("new");
            expect(reads.slice(-2)).toEqual(["bytes=5-9", "whole"]);
            const ignored = await request("bytes=2-4", { "If-Range": '"v1"' }, "GET", "ignores-match.mp3");
            expect(ignored.status).toBe(200);
            expect(await ignored.text()).toBe("abcdefghij");
            expect(reads.slice(-2)).toEqual(["bytes=2-4", "whole"]);
        } finally {
            web.close();
            s3.destroy();
            storage.close();
        }
    });

    describe("serveStaticFile", () => {
        it("aborts the S3 request (releasing its socket) when the client disconnects", async () => {
            let signal: AbortSignal | undefined;
            const body = new PassThrough();
            const getObject = vi.fn((_input: unknown, opts?: { abortSignal?: AbortSignal }) => {
                signal = opts?.abortSignal;
                return Promise.resolve({ Body: body });
            });
            const fileSystem = new S3FileSystem({ getObject } as unknown as S3, "bucket");
            const response = Object.assign(new PassThrough(), {
                set: vi.fn(),
                req: { fresh: false, get: () => undefined },
            }) as unknown as Response;
            const next = vi.fn();

            fileSystem.serveStaticFile("map/file.png", response, next);
            await vi.waitFor(() => expect(getObject).toHaveBeenCalledOnce());

            response.destroy();

            // Releasing the socket = aborting the request (destroying the undrained body would leak it).
            await vi.waitFor(() => expect(signal?.aborted).toBe(true));
            expect(next).not.toHaveBeenCalled();
        });

        it("swallows the abort rejection (no next()) when the client disconnected mid-fetch", async () => {
            // The AWS SDK rejects an aborted request with an AbortError carrying our reason as `cause`.
            const abortError = Object.assign(new Error("Request aborted"), {
                name: "AbortError",
                cause: new ClientDisconnectedError(),
            });
            const getObject = vi.fn().mockRejectedValue(abortError);
            const fileSystem = new S3FileSystem({ getObject } as unknown as S3, "bucket");
            const response = Object.assign(new PassThrough(), {
                set: vi.fn(),
                req: { get: () => undefined },
            }) as unknown as Response;
            const next = vi.fn();

            fileSystem.serveStaticFile("map/file.png", response, next);

            await vi.waitFor(() => expect(getObject).toHaveBeenCalledOnce());
            await new Promise((resolve) => {
                setImmediate(resolve);
            });
            // A client disconnect is not an error to forward — no 500, no Sentry noise.
            expect(next).not.toHaveBeenCalled();
        });

        it("does not fetch from S3 at all when the client already disconnected before the read starts", async () => {
            const getObject = vi.fn().mockResolvedValue({ Body: new PassThrough() });
            const fileSystem = new S3FileSystem({ getObject } as unknown as S3, "bucket");
            const set = vi.fn();
            const response = Object.assign(new PassThrough(), { set }) as unknown as Response;
            const next = vi.fn();

            // The client is already gone: skip the S3 round-trip entirely.
            response.destroy();
            fileSystem.serveStaticFile("map/file.png", response, next);

            await new Promise((resolve) => {
                setImmediate(resolve);
            });
            expect(getObject).not.toHaveBeenCalled();
            expect(next).not.toHaveBeenCalled();
            expect(set).not.toHaveBeenCalled();
        });
        /** Serves `path` from a real Express app (its `req.fresh` decides the 304) backed by `getObject`. */
        async function fetchFromS3FileSystem(
            getObject: S3["getObject"],
            path: string,
            headers: Record<string, string> = {},
        ) {
            const fileSystem = new S3FileSystem({ getObject } as unknown as S3, "bucket");
            const app = express();
            app.use((req, res, next) => fileSystem.serveStaticFile(req.path.slice(1), res, next));
            const server = app.listen(0);
            try {
                const { port } = server.address() as AddressInfo;
                const response = await fetch(`http://127.0.0.1:${port}/${path}`, { headers });
                return { status: response.status, contentType: response.headers.get("Content-Type") };
            } finally {
                server.close();
            }
        }

        it("serves map files as JSON even when S3 stored them as application/octet-stream", async () => {
            const getObject = vi.fn().mockResolvedValue({
                Body: Readable.from(["{}"]),
                ContentType: "application/octet-stream",
                ETag: '"abc"',
            });

            const { status, contentType } = await fetchFromS3FileSystem(getObject, "map/office.tmj");

            // application/octet-stream is not compressed by CDNs; application/json is.
            expect(status).toBe(200);
            expect(contentType).toBe("application/json; charset=utf-8");
        });

        it("lets S3 answer 304 when the browser has the same version, even with a CDN's weak ETag", async () => {
            const getObject = vi.fn((input: { IfNoneMatch?: string }) =>
                input.IfNoneMatch === '"abc"'
                    ? Promise.reject(
                          new S3ServiceException({
                              name: "Unknown",
                              $fault: "client",
                              $metadata: { httpStatusCode: 304 },
                          }),
                      )
                    : Promise.resolve({ Body: Readable.from(["{}"]), ETag: '"abc"' }),
            );

            const { status } = await fetchFromS3FileSystem(getObject as unknown as S3["getObject"], "map/office.tmj", {
                "If-None-Match": 'W/"abc"',
            });

            // S3 compares ETags strictly, so the "W/" must be gone from what it receives.
            expect(getObject).toHaveBeenCalledWith(
                expect.objectContaining({ IfNoneMatch: '"abc"' }),
                expect.anything(),
            );
            expect(status).toBe(304);
        });

        it("handles a checksum stream reset when discarding an unmatched object", async () => {
            const body = new PassThrough();
            const getObject = vi.fn((_input: unknown, opts?: { abortSignal?: AbortSignal }) => {
                opts?.abortSignal?.addEventListener("abort", () => body.destroy(new Error("aborted")));
                return Promise.resolve({ Body: body, ETag: '"current"' });
            });
            const { status } = await fetchFromS3FileSystem(getObject as unknown as S3["getObject"], "asset.mp3", {
                "If-Match": '"old"',
            });
            expect(status).toBe(412);
            expect(body.destroyed).toBe(true);
        });

        it("answers 304 itself (without reading the body) when S3 ignores If-None-Match", async () => {
            let signal: AbortSignal | undefined;
            const getObject = vi.fn((_input: unknown, opts?: { abortSignal?: AbortSignal }) => {
                signal = opts?.abortSignal;
                return Promise.resolve({ Body: new PassThrough(), ETag: '"abc"' });
            });

            // A CDN that compressed the file hands out a weak ETag: it must still match. (Cache-Control is what a
            // browser sends when revalidating; without it, fetch() would add "no-cache", which forbids a 304.)
            const { status } = await fetchFromS3FileSystem(getObject as unknown as S3["getObject"], "map/office.tmj", {
                "If-None-Match": 'W/"abc"',
                "Cache-Control": "max-age=0",
            });

            expect(status).toBe(304);
            // The S3 body is never read: the request is aborted to release its socket.
            expect(signal?.aborted).toBe(true);
        });
    });

    describe("archiveDirectory", () => {
        it("does not fetch bodies for directories or the map list cache", async () => {
            const send = vi.fn().mockResolvedValue({
                Contents: [{ Key: "map/" }, { Key: `map/${MapListService.CACHE_NAME}` }],
                IsTruncated: false,
            });
            const fileSystem = new S3FileSystem({ send } as unknown as S3, "bucket");

            await fileSystem.archiveDirectory({} as ZipStream, "map");

            expect(send).toHaveBeenCalledOnce();
            expect(send.mock.calls[0]?.[0]).toBeInstanceOf(ListObjectsV2Command);
            expect(send.mock.calls.some(([command]) => command instanceof GetObjectCommand)).toBe(false);
        });

        it("aborts the fetch and stops when the archive is destroyed during the fetch", async () => {
            let signal: AbortSignal | undefined;
            const body = new PassThrough();
            const archive = new PassThrough();
            const entry = vi.fn();
            (archive as unknown as { entry: unknown }).entry = entry;

            const send = vi
                .fn()
                .mockResolvedValueOnce({ Contents: [{ Key: "map/a.png" }, { Key: "map/b.png" }], IsTruncated: false })
                // While the first object is being fetched, the client disconnects and the
                // archive is destroyed.
                .mockImplementationOnce((_cmd: unknown, opts?: { abortSignal?: AbortSignal }) => {
                    signal = opts?.abortSignal;
                    archive.destroy();
                    return Promise.resolve({ Body: body });
                });
            const fileSystem = new S3FileSystem({ send } as unknown as S3, "bucket");

            await fileSystem.archiveDirectory(archive as unknown as ZipStream, "map");

            expect(signal?.aborted).toBe(true);
            expect(entry).not.toHaveBeenCalled();
            // ListObjectsV2 + a single GetObject: the second object is never fetched.
            expect(send).toHaveBeenCalledTimes(2);
        });

        it("aborts the S3 request when writing the archive entry fails", async () => {
            let signal: AbortSignal | undefined;
            const body = new PassThrough();
            const archive = new PassThrough();
            (archive as unknown as { entry: unknown }).entry = vi.fn(
                (_source: unknown, _data: unknown, cb: (err: Error | null) => void) => {
                    cb(new Error("boom"));
                    return archive;
                },
            );

            const send = vi
                .fn()
                .mockResolvedValueOnce({ Contents: [{ Key: "map/a.png" }], IsTruncated: false })
                .mockImplementationOnce((_cmd: unknown, opts?: { abortSignal?: AbortSignal }) => {
                    signal = opts?.abortSignal;
                    return Promise.resolve({ Body: body });
                });
            const fileSystem = new S3FileSystem({ send } as unknown as S3, "bucket");

            await expect(fileSystem.archiveDirectory(archive as unknown as ZipStream, "map")).rejects.toThrow("boom");
            expect(signal?.aborted).toBe(true);
        });

        it("aborts the S3 request and resolves when the archive is torn down mid-entry", async () => {
            let signal: AbortSignal | undefined;
            const body = new PassThrough();
            const archive = new PassThrough();
            // entry() never calls back (archiver stalled because its output was destroyed).
            const entry = vi.fn();
            (archive as unknown as { entry: unknown }).entry = entry;

            const send = vi
                .fn()
                .mockResolvedValueOnce({ Contents: [{ Key: "map/a.png" }], IsTruncated: false })
                .mockImplementationOnce((_cmd: unknown, opts?: { abortSignal?: AbortSignal }) => {
                    signal = opts?.abortSignal;
                    return Promise.resolve({ Body: body });
                });
            const fileSystem = new S3FileSystem({ send } as unknown as S3, "bucket");

            const promise = fileSystem.archiveDirectory(archive as unknown as ZipStream, "map");
            await vi.waitFor(() => expect(entry).toHaveBeenCalledOnce());

            // Client disconnects: the archive (piped to the response) is destroyed.
            archive.destroy();

            // archiveDirectory must not hang, and must release the in-flight S3 request.
            await promise;
            expect(signal?.aborted).toBe(true);
        });

        it("rejects and aborts the S3 request when the archive emits a real error mid-entry", async () => {
            let signal: AbortSignal | undefined;
            const body = new PassThrough();
            const archive = new PassThrough();
            // entry() never calls back; the failure surfaces via the archive "error" event.
            const entry = vi.fn();
            (archive as unknown as { entry: unknown }).entry = entry;

            const send = vi
                .fn()
                .mockResolvedValueOnce({ Contents: [{ Key: "map/a.png" }], IsTruncated: false })
                .mockImplementationOnce((_cmd: unknown, opts?: { abortSignal?: AbortSignal }) => {
                    signal = opts?.abortSignal;
                    return Promise.resolve({ Body: body });
                });
            const fileSystem = new S3FileSystem({ send } as unknown as S3, "bucket");

            const promise = fileSystem.archiveDirectory(archive as unknown as ZipStream, "map");
            await vi.waitFor(() => expect(entry).toHaveBeenCalledOnce());

            // A genuine archiving error (not a teardown) must be propagated, not swallowed.
            archive.emit("error", new Error("zip boom"));

            await expect(promise).rejects.toThrow("zip boom");
            expect(signal?.aborted).toBe(true);
        });
    });
});
