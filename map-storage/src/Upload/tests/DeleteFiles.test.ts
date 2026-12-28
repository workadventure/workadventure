import { mkdtemp, mkdir, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
    CopyObjectCommand,
    DeleteObjectCommand,
    DeleteObjectsCommand,
    HeadObjectCommand,
    ListObjectsV2Command,
    type S3,
} from "@aws-sdk/client-s3";
import { describe, expect, it, vi } from "vitest";
import { DiskFileSystem } from "../DiskFileSystem";
import { S3FileSystem } from "../S3FileSystem";

vi.mock("../../Services/MapListService", () => ({ MapListService: { CACHE_NAME: "__cache.json" } }));
vi.mock("../../Services/S3Client", () => ({ s3UploadConcurrencyLimit: vi.fn() }));

describe("confirmed map removals", () => {
    it.each(["", "office/"])("retains exact WAM paths during a ZIP upload under %s", async (prefix) => {
        const send = vi.fn((command: unknown) => {
            if (command instanceof ListObjectsV2Command) {
                expect(command.input.Prefix).toBe(prefix);
                return {
                    Contents: ["old.wam/floor.wam", "new/floor.wam", "tile.png"].map((name) => ({
                        Key: prefix + name,
                    })),
                };
            }
            if (command instanceof CopyObjectCommand) return {};
            if (command instanceof DeleteObjectsCommand) {
                expect(command.input.Delete?.Objects).toEqual([
                    { Key: prefix + "new/floor.wam" },
                    { Key: prefix + "tile.png" },
                ]);
                return { Errors: [{ Code: "AccessDenied" }] };
            }
            throw new Error("Unexpected request");
        });
        const storage = new S3FileSystem({ send } as unknown as S3, "maps");
        await expect(storage.replaceArchive(prefix, new Set(["old.wam/floor.wam"]), new Map())).rejects.toThrow(
            "AccessDenied",
        );
        expect(send).toHaveBeenCalledTimes(6);
    });

    it("reads nested files before unlinking them and leaves sibling and linked maps alone", async () => {
        const root = await mkdtemp(join(tmpdir(), "wa-remove-"));
        try {
            await mkdir(join(root, "office/floor"), { recursive: true });
            await mkdir(join(root, "other"));
            await writeFile(join(root, "office/floor/a.wam"), "map");
            await writeFile(join(root, "other/b.wam"), "outside");
            await symlink(join(root, "other"), join(root, "office/link"));
            const storage = new DiskFileSystem(root);
            const deleted: string[] = [];
            await storage.deleteFiles("office/", async (key) => {
                expect(await readFile(join(root, key), "utf8")).toBe("map");
                return () => deleted.push(key);
            });
            expect(deleted).toEqual(["office/floor/a.wam"]);
            expect(await readFile(join(root, "other/b.wam"), "utf8")).toBe("outside");
            await mkdir(join(root, "folder.wam"));
            await writeFile(join(root, "folder.wam/a.wam"), "nested");
            await expect(storage.deleteFiles("folder.wam")).rejects.toThrow("Expected a WAM file");
            expect(await readFile(join(root, "folder.wam/a.wam"), "utf8")).toBe("nested");
            await storage.deleteFiles("other/b.wam/");
            expect(await readFile(join(root, "other/b.wam"), "utf8")).toBe("outside");
        } finally {
            await rm(root, { recursive: true, force: true });
        }
    });

    it("reports successful S3 keys even when a batch also contains a refusal", async () => {
        const send = vi.fn((command: unknown) => {
            if (command instanceof HeadObjectCommand)
                throw Object.assign(new Error(), { name: "NotFound", $metadata: { httpStatusCode: 404 } });
            if (command instanceof ListObjectsV2Command) {
                expect(command.input.Prefix).toBe("office/");
                return { Contents: [{ Key: "office/a.wam" }, { Key: "office/b.wam" }] };
            }
            if (command instanceof DeleteObjectsCommand) {
                return { Deleted: [{ Key: "office/a.wam" }], Errors: [{ Key: "office/b.wam", Code: "AccessDenied" }] };
            }
            throw new Error("Unexpected request");
        });
        const storage = new S3FileSystem({ send } as unknown as S3, "maps");
        await expect(storage.deleteFiles("office.wam")).rejects.toThrow("File not found");
        expect(send).toHaveBeenCalledOnce();
        const removed: string[] = [];
        await expect(storage.deleteFiles("office", (key) => Promise.resolve(() => removed.push(key)))).rejects.toThrow(
            "AccessDenied",
        );
        expect(removed).toEqual(["office/a.wam"]);
    });
});

it("restores old S3 objects, removes new keys and hides copies after an ambiguous write", async () => {
    const key = "office/café #1.wam";
    const objects = new Map([
        [key, "old"],
        ["office/old.png", "tile"],
    ]);
    const send = vi.fn((command: unknown) => {
        if (command instanceof ListObjectsV2Command) {
            return { Contents: Array.from(objects.keys(), (Key) => ({ Key })) };
        }
        if (command instanceof CopyObjectCommand) {
            const source = decodeURIComponent(command.input.CopySource?.slice("maps/".length) ?? "");
            const bytes = objects.get(source);
            if (!bytes || !command.input.Key) throw new Error("Missing source or target");
            objects.set(command.input.Key, bytes);
            return {};
        }
        if (command instanceof DeleteObjectCommand && command.input.Key) {
            objects.delete(command.input.Key);
            return {};
        }
        throw new Error("Unexpected request");
    });
    const storage = new S3FileSystem({ send } as unknown as S3, "maps");
    const writes = new Map<string, () => Promise<void>>([
        [
            "café #1.wam",
            () => {
                objects.set(key, "changed");
                return Promise.resolve();
            },
        ],
        [
            "new.png",
            () => {
                objects.set("office/new.png", "new");
                return Promise.reject(new Error("connection lost"));
            },
        ],
    ]);
    await expect(storage.replaceArchive("office", new Set(), writes)).rejects.toThrow("connection lost");
    expect(objects.get(key)).toBe("old");
    expect(objects.has("office/new.png")).toBe(false);
    const backup = Array.from(objects.keys()).find((name) => name.startsWith("office/.wa-upload-backup-"));
    if (!backup) throw new Error("Missing recovery objects");
    expect(await storage.listFiles("")).toEqual([key, "office/old.png"]);
    await expect(storage.readFileAsString(backup)).rejects.toThrow("Reserved");
    await expect(storage.deleteFiles(backup)).rejects.toThrow("Reserved");
});

it("reverts a partially published disk archive including file and directory swaps", async () => {
    const root = await mkdtemp(join(tmpdir(), "wa-restore-"));
    try {
        await mkdir(join(root, "old"));
        await writeFile(join(root, "old/floor.wam"), "edits");
        await writeFile(join(root, "new"), "old file");
        const storage = new DiskFileSystem(root);
        await expect(
            storage.replaceArchive(
                "",
                new Set(),
                new Map([
                    ["old", (target, key) => target.writeStringAsFile(key, "replacement")],
                    ["new/floor.wam", (target, key) => target.writeStringAsFile(key, "new map")],
                    // A staged file disappearing forces publication to fail after the preceding moves.
                    ["missing.png", () => Promise.resolve()],
                ]),
            ),
        ).rejects.toMatchObject({ code: "ENOENT" });
        expect(await readFile(join(root, "old/floor.wam"), "utf8")).toBe("edits");
        expect(await readFile(join(root, "new"), "utf8")).toBe("old file");
    } finally {
        await rm(root, { recursive: true, force: true });
    }
});

it("leaves linked destinations and unresolved disk recovery files alone", async () => {
    const root = await mkdtemp(join(tmpdir(), "wa-restore-"));
    try {
        await mkdir(join(root, "office/.wa-upload-backup-original"), { recursive: true });
        await writeFile(join(root, "office/.wa-upload-backup-original/map.wam"), "original");
        await symlink(join(root, "office"), join(root, "alias"));
        const storage = new DiskFileSystem(root);
        const writes = new Map([["new.wam", () => Promise.resolve()]]);
        await expect(storage.replaceArchive("alias/new", new Set(), writes)).rejects.toThrow("linked");
        await expect(storage.replaceArchive("office", new Set(), writes)).rejects.toThrow("recovery");
        await rm(join(root, "alias"));
        await expect(storage.replaceArchive("", new Set(), writes)).rejects.toThrow("recovery");
        expect(await readFile(join(root, "office/.wa-upload-backup-original/map.wam"), "utf8")).toBe("original");
    } finally {
        await rm(root, { recursive: true, force: true });
    }
});
