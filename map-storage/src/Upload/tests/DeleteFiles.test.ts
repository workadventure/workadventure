import { mkdtemp, mkdir, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DeleteObjectsCommand, HeadObjectCommand, ListObjectsV2Command, type S3 } from "@aws-sdk/client-s3";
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
        await expect(storage.deleteFilesExceptWAM(prefix, new Set(["old.wam/floor.wam"]))).rejects.toThrow(
            "AccessDenied",
        );
        expect(send).toHaveBeenCalledTimes(2);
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
