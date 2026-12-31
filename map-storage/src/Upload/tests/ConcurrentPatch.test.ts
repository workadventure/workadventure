import { EventEmitter, once } from "node:events";
import type { AddressInfo } from "node:net";
import { mkdtemp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buffer } from "node:stream/consumers";
import { WAMFileFormat } from "@workadventure/map-editor";
import ZipStream from "zip-stream";
import express, { type NextFunction, type Request, type Response } from "express";
import { afterEach, expect, it, vi } from "vitest";
import { WebHookService } from "../../Services/WebHookService";
import { MapListService } from "../../Services/MapListService";
import type { FileSystemInterface } from "../FileSystemInterface";

vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
    process.env.USE_DOMAIN_NAME_IN_PATH = "true";
    process.env.PATH_PREFIX = "/maps///";
    process.env.ENTITY_COLLECTION_URLS = "https://maps.test/tiles.json,, https://maps.test/desks.json,";
});
vi.mock("../../Services/Authentication", () => ({
    passportAuthenticator: (_req: Request, _res: Response, next: NextFunction) => next(),
}));
const refresh = vi.hoisted(() => vi.fn().mockResolvedValue(undefined));
vi.mock("../../Services/UploadDetector", () => ({ uploadDetector: { refresh } }));
import { mapsManager } from "../../MapsManager";
import { fileSystem } from "../../fileSystem";
import { DiskFileSystem } from "../DiskFileSystem";
import { UploadController } from "../UploadController";

afterEach(() => {
    vi.restoreAllMocks();
});

it("serializes patches to the same tenant map across encoded path aliases", async () => {
    const app = express();
    app.use(express.json());
    let unblockRead: () => void;
    const secondDispatched = new Promise<void>((resolve) => {
        unblockRead = resolve;
    });
    app.use((req, _res, next) => {
        next();
        if (req.path === "/floor.wam") {
            setImmediate(unblockRead);
        }
    });

    let content = JSON.stringify({
        version: "2.1.0",
        mapUrl: "./floor.tmj",
        areas: [],
        entities: {},
        entityCollections: [],
    });
    let firstRead: () => void;
    const reading = new Promise<void>((resolve) => {
        firstRead = resolve;
    });
    const files = {
        readFileAsString: async (key: string) => {
            expect(key).toBe("tenant.test/floor.wam");
            const snapshot = content;
            firstRead();
            await secondDispatched;
            return snapshot;
        },
        writeStringAsFile: (_key: string, value: string) => {
            content = value;
            return Promise.resolve();
        },
    } as unknown as FileSystemInterface;
    new UploadController(app, files, { updateWAMFileInCache: vi.fn() } as unknown as MapListService);
    const server = app.listen(0, "127.0.0.1");
    try {
        await once(server, "listening");
        const base = "http://127.0.0.1:" + (server.address() as AddressInfo).port;
        const patch = (path: string, field: string) =>
            fetch(base + path, {
                method: "PATCH",
                headers: { "content-type": "application/json", "x-map-storage-host": "tenant.test" },
                body: JSON.stringify([{ op: "add", path: "/vendor/" + field, value: true }]),
            });
        const left = patch("/%66loor.wam", "left");
        await reading;
        const responses = await Promise.all([left, patch("/floor.wam", "right")]);
        expect(responses.map(({ status }) => status)).toEqual([200, 200]);
        expect(JSON.parse(content)).toMatchObject({ vendor: { left: true, right: true } });
    } finally {
        server.close();
    }
});

async function archive(entries: Record<string, string>) {
    const zip = new ZipStream();
    const bytes = buffer(zip);
    // zip-stream requires the previous entry to finish before accepting another.
    for (const [name, data] of Object.entries(entries)) {
        // eslint-disable-next-line no-await-in-loop
        await new Promise<void>((resolve, reject) => {
            zip.entry(data, { name }, (error) => (error ? reject(error) : resolve()));
        });
    }
    zip.finalize();
    const body = new FormData();
    body.set("directory", "/office/");
    body.set("file", new Blob([new Uint8Array(await bytes)]), "upload.zip");
    return body;
}

const wam = JSON.stringify({ version: "2.1.0", mapUrl: "./floor.tmj", areas: [], entities: {}, entityCollections: [] });
const tiled = JSON.stringify({
    type: "map",
    tiledversion: "1.10",
    tilewidth: 32,
    tileheight: 32,
    orientation: "orthogonal",
    layers: [{ name: "floorLayer", type: "objectgroup", objects: [], opacity: 1, visible: true }],
    tilesets: [],
});

function mockCache() {
    return { generateCacheFile: vi.fn(), updateWAMFileInCache: vi.fn() };
}

async function withStorage(
    run: (
        base: string,
        files: DiskFileSystem,
        office: string,
        events: EventEmitter,
        cache: ReturnType<typeof mockCache>,
    ) => Promise<void>,
) {
    const root = await mkdtemp(join(tmpdir(), "wa-zip-"));
    const app = express();
    app.use(express.json());
    const events = new EventEmitter();
    app.use((req, _res, next) => {
        next();
        if (req.method === "PATCH") setImmediate(() => events.emit("patch-dispatched"));
    });
    const files = new DiskFileSystem(root);
    const cache = mockCache();
    new UploadController(app, files, cache as unknown as MapListService);
    const server = app.listen(0, "127.0.0.1");
    try {
        await once(server, "listening");
        await run(
            "http://127.0.0.1:" + (server.address() as AddressInfo).port,
            files,
            join(root, "tenant.test/office"),
            events,
            cache,
        );
    } finally {
        server.close();
        await rm(root, { recursive: true, force: true });
    }
}

const headers = { "x-map-storage-host": "tenant.test" };

it("uses the configured public mount for the UI and upload discovery without proxy headers", async () => {
    await withStorage(async (base) => {
        const response = await fetch(base, { redirect: "manual" });
        expect(response.status).toBe(302);
        expect(response.headers.get("location")).toBe("/maps/ui/");
        const discovery = await fetch(base + "/upload-endpoint");
        expect(await discovery.json()).toEqual({ url: base + "/maps/upload" });
        const root = await fetch(base + "/upload-endpoint", { headers: { "x-forwarded-prefix": "/" } });
        expect(await root.json()).toEqual({ url: base + "/upload" });
    });
});

it("pairs maps by relative path and preserves edits under a directory containing .wam", async () => {
    await withStorage(async (base, _files, office) => {
        await mkdir(join(office, "old.wam"), { recursive: true });
        await writeFile(join(office, "old.wam/floor.wam"), wam);
        const body = await archive({
            "old.wam/floor.tmj": tiled,
            "new.tmj/floor.tmj": tiled,
            "other/floor.wam": wam,
            "café #1.tmj": tiled,
        });
        const response = await fetch(base + "/upload", { method: "POST", headers, body });
        expect(response.status, await response.text()).toBe(200);
        expect(await readFile(join(office, "old.wam/floor.wam"), "utf8")).toBe(wam);
        expect(await readFile(join(office, "other/floor.wam"), "utf8")).toBe(wam);
        expect(JSON.parse(await readFile(join(office, "new.tmj/floor.wam"), "utf8"))).toMatchObject({
            mapUrl: "./floor.tmj",
            entityCollections: [
                { url: "https://maps.test/tiles.json", type: "file" },
                { url: "https://maps.test/desks.json", type: "file" },
            ],
        });
        expect(JSON.parse(await readFile(join(office, "café #1.wam"), "utf8"))).toMatchObject({
            mapUrl: "./caf%C3%A9%20%231.tmj",
        });
    });
});

const invalidArchives: Record<string, string>[] = [
    { ".hidden": "ignored" },
    { "floor.tmj": tiled, "floor.wam/icon.png": "asset" },
];

it.each(invalidArchives)("refuses empty and conflicting archives before pruning the target %#", async (entries) => {
    await withStorage(async (base, _files, office) => {
        await mkdir(office, { recursive: true });
        await writeFile(join(office, "floor.wam"), wam);
        const body = await archive(entries);
        const response = await fetch(base + "/upload", { method: "POST", headers, body });
        expect(response.status).toBe(400);
        expect(await readFile(join(office, "floor.wam"), "utf8")).toBe(wam);
    });
});

it("waits for the parent ZIP upload before reading a nested WAM for PATCH", async () => {
    await withStorage(async (base, files, office, events) => {
        // eslint-disable-next-line @typescript-eslint/unbound-method -- call with the staging instance supplied to the spy
        const write = DiskFileSystem.prototype.writeFile;
        const order: string[] = [];
        const read = files.readFileAsString.bind(files);
        vi.spyOn(files, "readFileAsString").mockImplementation((key) => {
            order.push("read");
            return read(key);
        });
        vi.spyOn(DiskFileSystem.prototype, "writeFile").mockImplementation(async function (
            this: DiskFileSystem,
            entry,
            key,
        ) {
            const dispatched = once(events, "patch-dispatched");
            events.emit("write-started");
            await dispatched;
            await write.call(this, entry, key);
            order.push("written");
        });
        const started = once(events, "write-started");
        const body = await archive({ "nested/floor.wam": wam });
        const upload = fetch(base + "/upload", { method: "POST", headers, body });
        await started;
        const patch = fetch(base + "/office/nested/floor.wam", {
            method: "PATCH",
            headers: { ...headers, "content-type": "application/json" },
            body: JSON.stringify([{ op: "add", path: "/vendor/edited", value: true }]),
        });
        const responses = await Promise.all([upload, patch]);
        expect(order).toEqual(["written", "read"]);
        expect(responses.map(({ status }) => status)).toEqual([200, 200]);
        expect(JSON.parse(await readFile(join(office, "nested/floor.wam"), "utf8"))).toMatchObject({
            vendor: { edited: true },
        });
    });
});

it("keeps existing files when staging a ZIP entry fails", async () => {
    await withStorage(async (base, _files, office) => {
        await mkdir(office, { recursive: true });
        await writeFile(join(office, "floor.wam"), wam);
        await writeFile(join(office, "previous.png"), "original");
        // eslint-disable-next-line @typescript-eslint/unbound-method -- call with the staging instance supplied to the spy
        const write = DiskFileSystem.prototype.writeFile;
        vi.spyOn(DiskFileSystem.prototype, "writeFile").mockImplementation(async function (
            this: DiskFileSystem,
            entry,
            key,
        ) {
            await write.call(this, entry, key);
            if (key.endsWith("new.png")) throw new Error("write failed during staging");
        });
        const body = await archive({ "floor.wam": wam.replace("floor", "changed"), "new.png": "new" });
        const response = await fetch(base + "/upload", { method: "POST", headers, body });
        expect(response.status).toBe(500);
        expect(await readFile(join(office, "floor.wam"), "utf8")).toBe(wam);
        expect(await readFile(join(office, "previous.png"), "utf8")).toBe("original");
        await expect(readFile(join(office, "new.png"))).rejects.toMatchObject({ code: "ENOENT" });
    });
});

it.each(["copy", "move", "delete", "upload"])("keeps recovery files when %s targets a parent", async (operation) => {
    await withStorage(async (base, files, office) => {
        const backup = join(office, "nested/.wa-upload-backup-failed");
        await mkdir(backup, { recursive: true });
        await writeFile(join(backup, "floor.wam"), "original");
        await writeFile(join(office, "live.wam"), wam);
        const response =
            operation === "delete"
                ? await fetch(base + "/office/", { method: "DELETE", headers })
                : operation === "upload"
                  ? await fetch(base + "/upload", {
                        method: "POST",
                        headers,
                        body: await archive({ "tile.png": "tile" }),
                    })
                  : await fetch(base + "/" + operation, {
                        method: "POST",
                        headers: { ...headers, "content-type": "application/json" },
                        body: JSON.stringify({ source: "office", destination: "copy" }),
                    });
        expect(response.status).toBe(409);
        expect(await readFile(join(backup, "floor.wam"), "utf8")).toBe("original");
        expect(await readFile(join(office, "live.wam"), "utf8")).toBe(wam);
        expect(await files.exist("tenant.test/copy")).toBe(false);
        expect(await files.listFiles("tenant.test/office", ".wam")).toEqual(["live.wam"]);
        await expect(
            files.readFileAsString("tenant.test/office/nested/.wa-upload-backup-failed/floor.wam"),
        ).rejects.toThrow();
    });
});

const relocate = async (base: string, action: string, source: string, destination: string) =>
    (
        await fetch(base + "/" + action, {
            method: "POST",
            headers: { ...headers, "content-type": "application/json" },
            body: JSON.stringify({ source, destination }),
        })
    ).status;

it("checks normalized relocation paths before copying or moving a tenant folder", async () => {
    await withStorage(async (base, _files, office) => {
        await mkdir(office, { recursive: true });
        await writeFile(join(office, "floor.wam"), wam);
        expect(await relocate(base, "move", "/", "new")).toBe(400);
        expect(await relocate(base, "copy", "office", "./office//nested")).toBe(400);
        expect(await relocate(base, "move", "missing", "new")).toBe(404);
        expect(await relocate(base, "copy", "office/", "./new/")).toBe(201);
        expect(await relocate(base, "move", "office", "new")).toBe(409);
        expect(await relocate(base, "move", "new", "final")).toBe(200);
        expect(await readFile(join(office, "../final/floor.wam"), "utf8")).toBe(wam);
    });
});

it.each([
    ["move", "office"],
    ["move", "new"],
    ["copy", "office"],
    ["copy", "new"],
])("refuses a %s during an editor command under %s", async (action, tree) => {
    await withStorage(async (base, _files, office) => {
        await mkdir(office, { recursive: true });
        await writeFile(join(office, "floor.wam"), wam);
        let status: number | undefined;
        await mapsManager.waitForLock("tenant.test/" + tree + "/floor.wam", async () => {
            status = await relocate(base, action, "office/", "new");
        });
        expect(status).toBe(409);
        expect(await relocate(base, action, "office/", "new")).toBe(action === "move" ? 200 : 201);
    });
});

it("invalidates moved editor state and keeps cached siblings and copy sources", async () => {
    await withStorage(async (base, _files, office) => {
        await mkdir(office, { recursive: true });
        await writeFile(join(office, "floor.wam"), wam);
        const source = "tenant.test/office/floor.wam";
        const sibling = "tenant.test/office2/floor.wam";
        const target = "tenant.test/new/floor.wam";
        const keys = [source, sibling, target];
        vi.spyOn(fileSystem, "readFileAsString").mockResolvedValue(wam);
        try {
            await Promise.all(keys.map((key) => mapsManager.loadWAMToMemory(key)));
            expect(await relocate(base, "copy", "office", "new")).toBe(201);
            expect(mapsManager.getWamFile(target)).toBeUndefined();
            expect(mapsManager.getWamFile(source)).toBeDefined();
            expect(await relocate(base, "move", "office/", "other")).toBe(200);
            expect(mapsManager.getWamFile(source)).toBeUndefined();
            expect(mapsManager.getWamFile(sibling)).toBeDefined();
        } finally {
            for (const key of keys) mapsManager.clearAfterUpload(key);
        }
    });
});

it("blocks editor commands on both trees until a failed move unwinds", async () => {
    await withStorage(async (base, files, office) => {
        await mkdir(office, { recursive: true });
        await writeFile(join(office, "floor.wam"), wam);
        const edit = vi.fn().mockResolvedValue(undefined);
        const commands = () =>
            Promise.allSettled(
                ["office", "new", "office2"].map((folder) =>
                    mapsManager.waitForLock("tenant.test/" + folder + "/floor.wam", edit),
                ),
            );
        let during: PromiseSettledResult<void>[] = [];
        vi.spyOn(files, "move").mockImplementationOnce(async () => {
            during = await commands();
            throw new Error("Move interrupted");
        });
        expect(await relocate(base, "move", "office", "new")).toBe(500);
        expect(during.map((result) => result.status)).toEqual(["rejected", "rejected", "fulfilled"]);
        expect(edit).toHaveBeenCalledOnce();
        await commands();
        expect(edit).toHaveBeenCalledTimes(4);
        expect(await relocate(base, "move", "office", "new")).toBe(200);
    });
});

it("protects active editor changes from PATCH and drops stale state after retry", async () => {
    await withStorage(async (base, _files, office) => {
        const key = "tenant.test/office/floor.wam";
        await mkdir(office, { recursive: true });
        await writeFile(join(office, "floor.wam"), wam);
        vi.spyOn(fileSystem, "readFileAsString").mockResolvedValue(wam);
        const patch = async () =>
            fetch(base + "/office/%66loor.wam", {
                method: "PATCH",
                headers: { ...headers, "content-type": "application/json" },
                body: JSON.stringify([{ op: "add", path: "/vendor/edited", value: true }]),
            });
        try {
            const loaded = await mapsManager.loadWAMToMemory(key);
            let status: number | undefined;
            await mapsManager.waitForLock(key, async () => {
                status = (await patch()).status;
            });
            expect(status).toBe(409);
            expect(await readFile(join(office, "floor.wam"), "utf8")).toBe(wam);
            expect(mapsManager.getWamFile(key)).toBe(loaded);
            expect((await patch()).status).toBe(200);
            expect(mapsManager.getWamFile(key)).toBeUndefined();
            expect(JSON.parse(await readFile(join(office, "floor.wam"), "utf8"))).toMatchObject({
                vendor: { edited: true },
            });
        } finally {
            mapsManager.clearAfterUpload(key);
        }
    });
});

it.each(["PUT", "PATCH", "ZIP"])("notifies the target world after a direct %s upload", async (method) => {
    await withStorage(async (base, _files, office, _events, cache) => {
        const name = "café #1 %.wam";
        refresh.mockClear();
        const direct = { ...headers, "x-forwarded-host": "proxy.test" };
        await mkdir(office, { recursive: true });
        if (method === "PATCH") await writeFile(join(office, name), wam);
        const url = "/office/" + encodeURIComponent(name);
        const response =
            method === "ZIP"
                ? await fetch(base + "/upload", {
                      method: "POST",
                      headers: direct,
                      body: await archive({ [name]: wam }),
                  })
                : await fetch(base + url + "?v=3", {
                      method,
                      headers: { ...direct, "content-type": "application/json" },
                      body: method === "PUT" ? wam : "[]",
                  });
        expect(response.status, await response.text()).toBe(200);
        if (method === "ZIP") expect(cache.generateCacheFile).toHaveBeenCalledWith("tenant.test");
        else
            expect(cache.updateWAMFileInCache).toHaveBeenCalledWith(
                "tenant.test",
                "/office/" + name,
                expect.anything(),
            );
        expect(refresh).toHaveBeenCalledExactlyOnceWith("http://tenant.test/maps" + url);
    });
});

it("discovers the public upload port and lists a forwarded upload in the same world", async () => {
    const root = await mkdtemp(join(tmpdir(), "wa-forward-"));
    const files = new DiskFileSystem(root);
    const app = express();
    app.set("trust proxy", true);
    new UploadController(app, files, new MapListService(files, new WebHookService(undefined)));
    const server = app.listen(0, "127.0.0.1");
    try {
        await once(server, "listening");
        const base = "http://127.0.0.1:" + (server.address() as AddressInfo).port;
        const forwarded = {
            "x-forwarded-proto": "https, http",
            "x-forwarded-host": "tenant.test:8443, ingress.test",
            "x-forwarded-prefix": "/public/, /internal",
        };
        const discovery = await fetch(base + "/upload-endpoint", {
            headers: { ...forwarded, "x-map-storage-host": "other.test" },
        });
        expect.soft(await discovery.json()).toEqual({ url: "https://tenant.test:8443/public/upload" });
        refresh.mockClear();
        const response = await fetch(base + "/upload", {
            method: "POST",
            headers: forwarded,
            body: await archive({ "floor.wam": wam }),
        });
        expect(response.status, await response.text()).toBe(200);
        expect.soft(refresh).toHaveBeenCalledExactlyOnceWith("https://tenant.test:8443/public/office/floor.wam");
        const listing = await fetch(base + "/maps", { headers: forwarded });
        expect(await listing.json()).toMatchObject({ maps: { "office/floor.wam": { mapUrl: "./floor.tmj" } } });
        expect(await readFile(join(root, "tenant.test/office/floor.wam"), "utf8")).toBe(wam);
    } finally {
        server.close();
        await rm(root, { recursive: true, force: true });
    }
});

it("serializes map list updates by cache path across public port aliases", async () => {
    const disk = new Map<string, string>();
    const files = {
        listFiles: () => Promise.resolve([]),
        readFileAsString: (key: string) => Promise.resolve(disk.get(key)),
        writeStringAsFile: (key: string, value: string) => {
            disk.set(key, value);
            return Promise.resolve();
        },
    } as unknown as FileSystemInterface;
    const cache = new MapListService(files, new WebHookService(undefined));
    await cache.generateCacheFile("tenant.test");
    const floor = WAMFileFormat.parse(JSON.parse(wam));
    await Promise.all([
        cache.updateWAMFileInCache("Tenant.TEST:8443", "a.wam", floor),
        cache.updateWAMFileInCache("tenant.test", "b.wam", floor),
    ]);
    expect([...disk.keys()]).toEqual(["tenant.test/__cache.json"]);
    expect(Object.keys((await cache.readCacheFile("tenant.test")).maps).sort()).toEqual(["a.wam", "b.wam"]);
});
