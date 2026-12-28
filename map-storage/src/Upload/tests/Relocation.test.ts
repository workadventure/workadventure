import {
    CopyObjectCommand,
    DeleteObjectCommand,
    ListObjectsV2Command,
    S3ServiceException,
    type S3,
} from "@aws-sdk/client-s3";
import { expect, it, vi } from "vitest";
import { S3FileSystem } from "../S3FileSystem";

vi.mock("../../Services/MapListService", () => ({ MapListService: { CACHE_NAME: "__cache.json" } }));
vi.mock("../../Services/S3Client", () => ({ s3UploadConcurrencyLimit: vi.fn() }));

function fixture(fail?: string, uncertain = false) {
    const objects = new Map([
        ["office/a.wam", "first"],
        ["office/café #1 %.wam", "second"],
        ["office2/b.wam", "sibling"],
        ["newer/a.wam", "unrelated"],
    ]);
    const send = vi.fn((command: unknown) => {
        if (command instanceof ListObjectsV2Command) {
            const keys = Array.from(objects.keys()).filter((key) => key.startsWith(command.input.Prefix ?? ""));
            const start = Number(command.input.ContinuationToken ?? 0);
            return {
                Contents: keys.slice(start, start + 1).map((Key) => ({ Key })),
                IsTruncated: start + 1 < keys.length,
                NextContinuationToken: String(start + 1),
            };
        }
        if (command instanceof CopyObjectCommand && command.input.Key && command.input.CopySource) {
            const source = decodeURIComponent(command.input.CopySource.slice("maps/".length));
            const bytes = objects.get(source);
            if (!bytes) throw new Error("Missing source: " + source);
            objects.set(command.input.Key, bytes);
        } else if (command instanceof DeleteObjectCommand && command.input.Key) {
            objects.delete(command.input.Key);
        } else {
            throw new Error("Unexpected operation");
        }
        if (fail === command.input.Key) {
            fail = undefined;
            if (uncertain) throw new Error("timeout");
            throw new S3ServiceException({
                name: "Rejected",
                message: "injected failure",
                $fault: "client",
                $metadata: { httpStatusCode: 400 },
            });
        }
        return Promise.resolve({});
    });
    return { objects, storage: new S3FileSystem({ send } as unknown as S3, "maps") };
}

it("moves only the selected folder after listing all pages", async () => {
    const { objects, storage } = fixture();
    expect(await storage.exist("new")).toBe(false);
    await storage.move("office", "new");
    expect(Object.fromEntries(objects)).toEqual({
        "new/a.wam": "first",
        "new/café #1 %.wam": "second",
        "office2/b.wam": "sibling",
        "newer/a.wam": "unrelated",
    });
});

it("distinguishes an exact object from its same-named directory", async () => {
    const { objects, storage } = fixture();
    objects.set("office", "single");
    await storage.copy("office", "file");
    expect(objects.get("file")).toBe("single");
    expect(objects.has("file/a.wam")).toBe(false);
    await storage.move("office/", "new");
    expect(objects.get("office")).toBe("single");
    expect(objects.get("new/a.wam")).toBe("first");
    await expect(storage.move("missing", "target")).rejects.toMatchObject({ status: 404 });
});

it.each(["new/café #1 %.wam", "office/café #1 %.wam"])("restores the source after a failure at %s", async (key) => {
    const { objects, storage } = fixture(key);
    const original = new Map(objects);
    await expect(storage.move("office", "new")).rejects.toThrow("injected failure");
    expect(objects).toEqual(original);
});

it("retains both copies when a delete may still be in flight", async () => {
    const { objects, storage } = fixture("office/a.wam", true);
    const original = new Map(objects);
    await expect(storage.move("office", "new")).rejects.toThrow("timeout");
    expect(objects).toEqual(new Map([...original, ["new/a.wam", "first"], ["new/café #1 %.wam", "second"]]));
});

it("leaves legacy keys untouched when normalization would address another object", async () => {
    const { objects, storage } = fixture();
    objects.set("office//a.wam", "legacy");
    objects.set("office/../other.wam", "outside");
    await storage.move("office", "new");
    expect(objects.get("office//a.wam")).toBe("legacy");
    expect(objects.get("office/../other.wam")).toBe("outside");
    expect(objects.get("new/a.wam")).toBe("first");
    expect(objects.has("new//a.wam")).toBe(false);
});
