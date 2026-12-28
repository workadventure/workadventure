import { EventEmitter, once } from "node:events";
import type { AddressInfo } from "node:net";
import { mkdtemp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buffer } from "node:stream/consumers";
import ZipStream from "zip-stream";
import express, { type NextFunction, type Request, type Response } from "express";
import { afterEach, expect, it, vi } from "vitest";
import type { MapListService } from "../../Services/MapListService";
import type { FileSystemInterface } from "../FileSystemInterface";

vi.hoisted(() => {
    process.env.API_URL = "http://admin.test";
    process.env.MAP_STORAGE_API_TOKEN = "token";
    process.env.PUSHER_URL = "http://play.test";
    process.env.USE_DOMAIN_NAME_IN_PATH = "true";
});
vi.mock("../../Services/Authentication", () => ({
    passportAuthenticator: (_req: Request, _res: Response, next: NextFunction) => next(),
}));
vi.mock("../../Services/UploadDetector", () => ({ uploadDetector: { refresh: vi.fn().mockResolvedValue(undefined) } }));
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

async function withStorage(
    run: (base: string, files: DiskFileSystem, office: string, events: EventEmitter) => Promise<void>,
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
    new UploadController(app, files, {
        generateCacheFile: vi.fn(),
        updateWAMFileInCache: vi.fn(),
    } as unknown as MapListService);
    const server = app.listen(0, "127.0.0.1");
    try {
        await once(server, "listening");
        await run(
            "http://127.0.0.1:" + (server.address() as AddressInfo).port,
            files,
            join(root, "tenant.test/office"),
            events,
        );
    } finally {
        server.close();
        await rm(root, { recursive: true, force: true });
    }
}

const headers = { "x-map-storage-host": "tenant.test" };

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

it("checks normalized relocation paths before copying or moving a tenant folder", async () => {
    await withStorage(async (base, _files, office) => {
        await mkdir(office, { recursive: true });
        await writeFile(join(office, "floor.wam"), wam);
        const post = async (action: string, source: string, destination: string) =>
            (
                await fetch(base + "/" + action, {
                    method: "POST",
                    headers: { ...headers, "content-type": "application/json" },
                    body: JSON.stringify({ source, destination }),
                })
            ).status;
        expect(await post("move", "/", "new")).toBe(400);
        expect(await post("copy", "office", "./office//nested")).toBe(400);
        expect(await post("move", "missing", "new")).toBe(404);
        expect(await post("copy", "office/", "./new/")).toBe(201);
        expect(await post("move", "office", "new")).toBe(409);
        expect(await post("move", "new", "final")).toBe(200);
        expect(await readFile(join(office, "../final/floor.wam"), "utf8")).toBe(wam);
    });
});
