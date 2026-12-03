import type { MatrixClient, MatrixEvent } from "matrix-js-sdk";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
    clearMediaCache,
    fetchMediaBlob,
    resolveAttachmentMediaFromEvent,
    resolveImageMediaFromEvent,
    resolveMediaUrl,
} from "../MatrixMediaResolver";

afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

describe("resolveAttachmentMediaFromEvent", () => {
    it("should return an HTTP URL for unencrypted m.file", async () => {
        const client = {
            mxcUrlToHttp: (mxc: string) => `https://example.com/media?mxc=${encodeURIComponent(mxc)}`,
        } as unknown as MatrixClient;

        const event = {
            getOriginalContent: () => ({
                msgtype: "m.file",
                body: "report.pdf",
                url: "mxc://example.org/abcdef",
                info: { mimetype: "application/pdf", size: 1024 },
            }),
        } as unknown as MatrixEvent;

        const result = await resolveAttachmentMediaFromEvent(event, client, new AbortController().signal);

        expect(result.error).toBeUndefined();
        expect(result.isEncrypted).toBe(false);
        expect(result.sourceUrl).toBe("https://example.com/media?mxc=mxc%3A%2F%2Fexample.org%2Fabcdef");
        result.cleanup();
    });

    it("should return an HTTP URL for unencrypted m.video", async () => {
        const client = {
            mxcUrlToHttp: (mxc: string) => `https://example.com/v/${encodeURIComponent(mxc)}`,
        } as unknown as MatrixClient;

        const event = {
            getOriginalContent: () => ({
                msgtype: "m.video",
                body: "clip.mp4",
                url: "mxc://example.org/video-id",
                info: { mimetype: "video/mp4" },
            }),
        } as unknown as MatrixEvent;

        const result = await resolveAttachmentMediaFromEvent(event, client, new AbortController().signal);

        expect(result.error).toBeUndefined();
        expect(result.sourceUrl).toContain("mxc%3A%2F%2Fexample.org%2Fvideo-id");
        result.cleanup();
    });

    it("should report download error when content is not a file attachment", async () => {
        const client = {} as unknown as MatrixClient;

        const event = {
            getOriginalContent: () => ({
                msgtype: "m.text",
                body: "hello",
            }),
        } as unknown as MatrixEvent;

        const result = await resolveAttachmentMediaFromEvent(event, client, new AbortController().signal);

        expect(result.error).toBe("download");
        expect(result.sourceUrl).toBeUndefined();
        result.cleanup();
    });

    it("should create a blob URL for encrypted attachments", async () => {
        const encryptedBuffer = new Uint8Array([1, 2, 3]).buffer;
        const decryptedBuffer = new Uint8Array([4, 5, 6]).buffer;
        const createObjectUrlSpy = vi.fn(() => "blob:attachment");
        const revokeObjectUrlSpy = vi.fn();

        vi.stubGlobal(
            "fetch",
            vi.fn(() =>
                Promise.resolve({
                    ok: true,
                    arrayBuffer: () => Promise.resolve(encryptedBuffer),
                }),
            ),
        );
        vi.stubGlobal("URL", {
            createObjectURL: createObjectUrlSpy,
            revokeObjectURL: revokeObjectUrlSpy,
        });
        vi.stubGlobal("crypto", {
            subtle: {
                digest: vi.fn(() => Promise.resolve(new Uint8Array([9, 8, 7]).buffer)),
                importKey: vi.fn(() => Promise.resolve("imported-key")),
                decrypt: vi.fn(() => Promise.resolve(decryptedBuffer)),
            },
        });

        const client = {
            mxcUrlToHttp: (mxc: string) => `https://example.com/media?mxc=${encodeURIComponent(mxc)}`,
        } as unknown as MatrixClient;

        const event = {
            getOriginalContent: () => ({
                msgtype: "m.file",
                body: "secret.pdf",
                file: {
                    url: "mxc://example.org/encrypted",
                    iv: "AA",
                    hashes: { sha256: "CQgH" },
                    key: { k: "AQIDBA", alg: "A256CTR", ext: true, key_ops: ["encrypt", "decrypt"], kty: "oct" },
                    v: "v2",
                },
                info: { mimetype: "application/pdf" },
            }),
        } as unknown as MatrixEvent;

        const result = await resolveAttachmentMediaFromEvent(event, client, new AbortController().signal);

        expect(result.error).toBeUndefined();
        expect(result.isEncrypted).toBe(true);
        expect(result.sourceUrl).toBe("blob:attachment");
        expect(createObjectUrlSpy).toHaveBeenCalledTimes(1);

        result.cleanup();
        expect(revokeObjectUrlSpy).toHaveBeenCalledWith("blob:attachment");
    });

    it("should not type an encrypted attachment blob with a mime type the chat cannot render inline", async () => {
        const createObjectUrlSpy = vi.fn((blob: Blob) => `blob:${blob.type}`);
        vi.stubGlobal(
            "fetch",
            vi.fn(() =>
                Promise.resolve({
                    ok: true,
                    arrayBuffer: () => Promise.resolve(new Uint8Array([1, 2, 3]).buffer),
                }),
            ),
        );
        vi.stubGlobal("URL", { createObjectURL: createObjectUrlSpy, revokeObjectURL: vi.fn() });
        vi.stubGlobal("crypto", {
            subtle: {
                digest: vi.fn(() => Promise.resolve(new Uint8Array([9, 8, 7]).buffer)),
                importKey: vi.fn(() => Promise.resolve("imported-key")),
                decrypt: vi.fn(() => Promise.resolve(new Uint8Array([4, 5, 6]).buffer)),
            },
        });
        const client = { mxcUrlToHttp: (mxc: string) => `https://example.com/${mxc}` } as unknown as MatrixClient;
        const event = {
            getOriginalContent: () => ({
                msgtype: "m.file",
                body: "logo.svg",
                file: {
                    url: "mxc://example.org/encrypted",
                    iv: "AA",
                    hashes: { sha256: "CQgH" },
                    key: { k: "AQIDBA", alg: "A256CTR", ext: true, key_ops: ["encrypt", "decrypt"], kty: "oct" },
                    v: "v2",
                },
                info: { mimetype: "image/svg+xml" },
            }),
        } as unknown as MatrixEvent;

        const result = await resolveAttachmentMediaFromEvent(event, client, new AbortController().signal);

        expect(result.sourceUrl).toBe("blob:application/octet-stream");
        result.cleanup();
    });

    it("should map encrypted attachment decrypt failures to decrypt errors", async () => {
        vi.stubGlobal(
            "fetch",
            vi.fn(() =>
                Promise.resolve({
                    ok: true,
                    arrayBuffer: () => Promise.resolve(new Uint8Array([1, 2, 3]).buffer),
                }),
            ),
        );
        vi.stubGlobal("URL", {
            createObjectURL: vi.fn(() => "blob:unused"),
            revokeObjectURL: vi.fn(),
        });
        vi.stubGlobal("crypto", {
            subtle: {
                digest: vi.fn(() => Promise.resolve(new Uint8Array([9, 8, 7]).buffer)),
                importKey: vi.fn(() => Promise.reject(new Error("bad key"))),
                decrypt: vi.fn(),
            },
        });

        const client = {
            mxcUrlToHttp: (mxc: string) => `https://example.com/media?mxc=${encodeURIComponent(mxc)}`,
        } as unknown as MatrixClient;

        const event = {
            getOriginalContent: () => ({
                msgtype: "m.audio",
                body: "secret.ogg",
                file: {
                    url: "mxc://example.org/encrypted-audio",
                    iv: "AA",
                    hashes: { sha256: "CQgH" },
                    key: { k: "AQIDBA", alg: "A256CTR", ext: true, key_ops: ["encrypt", "decrypt"], kty: "oct" },
                    v: "v2",
                },
                info: { mimetype: "audio/ogg" },
            }),
        } as unknown as MatrixEvent;

        const result = await resolveAttachmentMediaFromEvent(event, client, new AbortController().signal);

        expect(result.isEncrypted).toBe(true);
        expect(result.sourceUrl).toBeUndefined();
        expect(result.error).toBe("decrypt");
        result.cleanup();
    });
});

describe("authenticated media (spec v1.11)", () => {
    function authClient(supported: boolean) {
        return {
            isVersionSupported: vi.fn().mockResolvedValue(supported),
            doesServerSupportUnstableFeature: vi.fn().mockResolvedValue(false),
            getAccessToken: () => "secret-token",
            mxcUrlToHttp: (
                mxc: string,
                _width?: number,
                _height?: number,
                _method?: string,
                _direct?: boolean,
                _redirect?: boolean,
                useAuthentication?: boolean,
            ) =>
                `https://hs.test/${useAuthentication ? "_matrix/client/v1/media" : "_matrix/media/v3"}/${encodeURIComponent(mxc)}`,
        } as unknown as MatrixClient;
    }

    function stubFetch() {
        // A fresh Response per call: a body can only be read once.
        const fetchMock = vi.fn((_url: string, _init?: RequestInit) =>
            Promise.resolve(new Response(new Uint8Array([1, 2, 3]), { headers: { "content-type": "image/png" } })),
        );
        vi.stubGlobal("fetch", fetchMock);
        let counter = 0;
        vi.spyOn(URL, "createObjectURL").mockImplementation(() => `blob:test/${++counter}`);
        const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => undefined);
        return { fetchMock, revoke };
    }

    it("keeps the legacy URL and does not fetch when the server does not support v1.11", async () => {
        const { fetchMock } = stubFetch();
        const client = authClient(false);

        const url = await resolveMediaUrl(client, "mxc://hs.test/avatar");

        expect(url).toBe("https://hs.test/_matrix/media/v3/mxc%3A%2F%2Fhs.test%2Favatar");
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("fetches with a bearer token and shares one blob URL per media", async () => {
        const { fetchMock, revoke } = stubFetch();
        const client = authClient(true);

        const first = await resolveMediaUrl(client, "mxc://hs.test/avatar", { width: 24, height: 24 });
        const second = await resolveMediaUrl(client, "mxc://hs.test/avatar", { width: 24, height: 24 });

        expect(first).toBe("blob:test/1");
        expect(second).toBe(first);
        expect(fetchMock).toHaveBeenCalledTimes(1);
        const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
        expect(url).toContain("/_matrix/client/v1/media/");
        expect(init.headers).toEqual({ Authorization: "Bearer secret-token" });

        clearMediaCache(client);
        await Promise.resolve();
        await Promise.resolve();
        expect(revoke).toHaveBeenCalledWith("blob:test/1");
    });

    it("reads the media bytes with the token, without going through a blob: URL", async () => {
        const { fetchMock } = stubFetch();
        const createObjectUrl = vi.spyOn(URL, "createObjectURL");
        const client = authClient(true);

        const blob = await fetchMediaBlob(client, "mxc://hs.test/avatar");

        expect(blob?.size).toBe(3);
        const [url, init] = fetchMock.mock.calls[0] as [string, RequestInit];
        expect(url).toContain("/_matrix/client/v1/media/");
        expect(init.headers).toEqual({ Authorization: "Bearer secret-token" });
        expect(createObjectUrl).not.toHaveBeenCalled();
    });

    it("resolves to undefined when the authenticated download fails", async () => {
        stubFetch();
        vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, { status: 401 })));
        const client = authClient(true);

        await expect(resolveMediaUrl(client, "mxc://hs.test/missing")).resolves.toBeUndefined();
    });

    it("turns an unencrypted image into blob URLs fetched with the token", async () => {
        const { fetchMock } = stubFetch();
        const client = authClient(true);
        const event = {
            getOriginalContent: () => ({
                msgtype: "m.image",
                body: "cat.png",
                url: "mxc://hs.test/full",
                info: { mimetype: "image/png", thumbnail_url: "mxc://hs.test/thumb" },
            }),
        } as unknown as MatrixEvent;

        const result = await resolveImageMediaFromEvent(event, client, new AbortController().signal);

        expect(result.error).toBeUndefined();
        expect(result.sourceUrl).toMatch(/^blob:/);
        expect(result.thumbnailUrl).toMatch(/^blob:/);
        expect(fetchMock).toHaveBeenCalledTimes(2);
        for (const [, init] of fetchMock.mock.calls as [string, RequestInit][]) {
            expect(init.headers).toEqual({ Authorization: "Bearer secret-token" });
        }
        result.cleanup();
    });

    it("reports a download error for an unencrypted file the server refuses", async () => {
        stubFetch();
        vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, { status: 404 })));
        const client = authClient(true);
        const event = {
            getOriginalContent: () => ({
                msgtype: "m.file",
                body: "report.pdf",
                url: "mxc://hs.test/file",
                info: { mimetype: "application/pdf" },
            }),
        } as unknown as MatrixEvent;

        const result = await resolveAttachmentMediaFromEvent(event, client, new AbortController().signal);

        expect(result.sourceUrl).toBeUndefined();
        expect(result.error).toBe("download");
    });

    it("keeps the image when only its thumbnail cannot be downloaded", async () => {
        stubFetch();
        vi.stubGlobal(
            "fetch",
            vi.fn((url: string) =>
                Promise.resolve(
                    url.includes("thumb")
                        ? new Response(null, { status: 404 })
                        : new Response(new Uint8Array([1]), { headers: { "content-type": "image/png" } }),
                ),
            ),
        );
        const client = authClient(true);
        const event = {
            getOriginalContent: () => ({
                msgtype: "m.image",
                body: "cat.png",
                url: "mxc://hs.test/full",
                info: { mimetype: "image/png", thumbnail_url: "mxc://hs.test/thumb" },
            }),
        } as unknown as MatrixEvent;

        const result = await resolveImageMediaFromEvent(event, client, new AbortController().signal);

        expect(result.error).toBeUndefined();
        expect(result.sourceUrl).toMatch(/^blob:/);
        expect(result.thumbnailUrl).toBeUndefined();
    });

    it("gives no URL, and asks again later, when /versions cannot be read", async () => {
        const { fetchMock } = stubFetch();
        const isVersionSupported = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue(true);
        const client = { ...authClient(true), isVersionSupported } as unknown as MatrixClient;

        await expect(resolveMediaUrl(client, "mxc://hs.test/avatar")).resolves.toBeUndefined();
        expect(fetchMock).not.toHaveBeenCalled();

        await expect(resolveMediaUrl(client, "mxc://hs.test/avatar")).resolves.toMatch(/^blob:/);
    });
});
