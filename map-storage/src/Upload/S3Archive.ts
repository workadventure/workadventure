import { randomUUID } from "node:crypto";
import {
    CopyObjectCommand,
    DeleteObjectCommand,
    DeleteObjectsCommand,
    S3ServiceException,
    type S3,
} from "@aws-sdk/client-s3";
import type { ArchiveTarget, ArchiveWrites } from "./FileSystemInterface";

const backupPrefix = ".wa-upload-backup-";

export function isRecoveryKey(key: string): boolean {
    return key.split("/").some((part) => part.startsWith(backupPrefix));
}

export function assertPublicKey(key: string): void {
    if (isRecoveryKey(key)) throw new Error("Reserved map storage path");
}

// A timeout or gateway failure can leave a write in flight even after rollback.
export function rejectedByBucket(error: unknown): boolean {
    const status = error instanceof S3ServiceException ? error.$metadata.httpStatusCode : undefined;
    return status !== undefined && status >= 400 && status < 500 && status !== 408;
}

export async function copyObject(s3: S3, bucket: string, source: string, key: string): Promise<void> {
    await s3.send(
        new CopyObjectCommand({
            Bucket: bucket,
            Key: key,
            CopySource: bucket + "/" + source.split("/").map(encodeURIComponent).join("/"),
        }),
    );
}

export class S3Archive {
    constructor(
        private readonly s3: S3,
        private readonly bucket: string,
    ) {}

    private async remove(keys: string[]) {
        if (!keys.length) return;
        const result = await this.s3.send(
            new DeleteObjectsCommand({
                Bucket: this.bucket,
                Delete: { Objects: keys.map((Key) => ({ Key })) },
            }),
        );
        if (result.Errors?.length) throw new Error("S3 deletion failed: " + result.Errors[0].Code);
    }

    async publish(
        target: ArchiveTarget,
        prefix: string,
        existing: Set<string>,
        retained: ReadonlySet<string>,
        writes: ArchiveWrites,
    ) {
        const backup = prefix + backupPrefix + randomUUID() + "/";
        const copies = new Map<string, string>();
        const attempted: string[] = [];
        const obsolete: string[] = [];
        let preserve = false;
        try {
            for (const key of existing) {
                const name = key.slice(prefix.length);
                if (retained.has(name)) continue;
                if (!writes.has(name)) obsolete.push(key);
                const saved = backup + name;
                copies.set(key, saved);
                // eslint-disable-next-line no-await-in-loop
                await copyObject(this.s3, this.bucket, key, saved);
            }
            for (const [name, write] of writes) {
                const key = prefix + name;
                if (retained.has(name) && existing.has(key)) continue;
                attempted.push(key);
                // eslint-disable-next-line no-await-in-loop
                await write(target, key);
            }
            for (let i = 0; i < obsolete.length; i += 1000) {
                const batch = obsolete.slice(i, i + 1000);
                attempted.push(...batch);
                // eslint-disable-next-line no-await-in-loop
                await this.remove(batch);
            }
        } catch (error) {
            const failures: unknown[] = [];
            for (const key of attempted.reverse()) {
                try {
                    const saved = copies.get(key);
                    // eslint-disable-next-line no-await-in-loop
                    if (saved) await copyObject(this.s3, this.bucket, saved, key);
                    // eslint-disable-next-line no-await-in-loop
                    else await this.s3.send(new DeleteObjectCommand({ Bucket: this.bucket, Key: key }));
                } catch (failure) {
                    failures.push(failure);
                }
            }
            preserve = failures.length > 0 || (attempted.length > 0 && !rejectedByBucket(error));
            if (preserve && copies.size) console.error("Map upload needs recovery review at " + backup);
            if (failures.length) throw new AggregateError(failures, "S3 map restoration failed", { cause: error });
            throw error;
        } finally {
            if (!preserve) {
                const keys = Array.from(copies.values());
                for (let i = 0; i < keys.length; i += 1000) {
                    // eslint-disable-next-line no-await-in-loop
                    await this.remove(keys.slice(i, i + 1000)).catch((error: unknown) =>
                        console.error("Could not remove " + backup, error),
                    );
                }
            }
        }
    }
}
