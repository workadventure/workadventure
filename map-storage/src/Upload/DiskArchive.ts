import { tmpdir } from "node:os";
import path from "node:path";
import fs from "fs-extra";
import type { ArchiveTarget, ArchiveWrites } from "./FileSystemInterface";
import { finishWrites } from "./StorageWrites";

export function isRecoveryPath(key: string): boolean {
    return key.split(/[/\\]/).some((part) => part.startsWith(".wa-upload-backup-"));
}

export function checkRecoveryPath(key: string): void {
    if (isRecoveryPath(key)) throw Object.assign(new Error("A previous upload needs recovery"), { status: 409 });
}

/** Inspect before the first removal, copy or rename. A later sibling can contain the only backup. */
export async function checkRecoveryTree(directory: string): Promise<void> {
    const stack = [directory];
    while (stack.length) {
        const current = stack.pop();
        if (!current) continue;
        // eslint-disable-next-line no-await-in-loop
        for (const child of await fs.readdir(current, { withFileTypes: true })) {
            checkRecoveryPath(child.name);
            if (child.isDirectory()) stack.push(path.join(current, child.name));
        }
    }
}

/** Back up whole subtrees unless they contain a WAM retained by the new archive. */
async function collectChanges(root: string, retained: ReadonlySet<string>) {
    const keep = new Set<string>();
    async function visit(directory: string): Promise<string[]> {
        const originals: string[] = [];
        const children = await fs.readdir(path.join(root, directory), { withFileTypes: true });
        for (const child of children) {
            const name = path.posix.join(directory, child.name);
            checkRecoveryPath(child.name);
            if (child.isSymbolicLink()) throw new Error("Cannot replace a linked map directory");
            if (child.isFile() && retained.has(name)) {
                keep.add(name);
            } else if (child.isDirectory()) {
                const count = keep.size;
                // Inspect every subtree for recovery files before pruning the destination.
                // eslint-disable-next-line no-await-in-loop
                const nested = await visit(name);
                if (keep.size === count) {
                    originals.push(name);
                } else {
                    for (const item of nested) originals.push(item);
                }
            } else {
                originals.push(name);
            }
        }
        return originals;
    }
    return { originals: await visit(""), keep };
}

export async function replaceDiskArchive(
    root: string,
    retained: ReadonlySet<string>,
    writes: ArchiveWrites,
    stage: (dir: string) => ArchiveTarget,
) {
    await fs.ensureDir(root);
    const { originals, keep } = await collectChanges(root, retained);
    const pending = Array.from(writes).filter(([name]) => !keep.has(name));
    const workspace = await fs.mkdtemp(path.join(tmpdir(), "wa-upload-"));
    const staged = path.join(workspace, "new");
    const backup = path.join(workspace, "original");
    let recovered = true;
    const saved: string[] = [];
    const published: string[] = [];
    const createdDirectories: string[] = [];
    try {
        const target = stage(staged);
        await finishWrites(pending.map(async ([name, write]) => write(target, name)));
        for (const name of originals) {
            // Preserve the previous tree outside the served directory before any new writes.
            // eslint-disable-next-line no-await-in-loop
            await fs.copy(path.join(root, name), path.join(backup, name), { preserveTimestamps: true });
        }
        for (const name of originals) {
            saved.push(name);
            // eslint-disable-next-line no-await-in-loop
            await fs.remove(path.join(root, name));
        }
        for (const [name] of pending) {
            const destination = path.join(root, name);
            const parent = path.dirname(destination);
            // eslint-disable-next-line no-await-in-loop
            const first = await fs.promises.mkdir(parent, { recursive: true });
            if (first) {
                createdDirectories.push(first);
                let current = first;
                for (const part of path.relative(first, parent).split(path.sep)) {
                    if (!part) continue;
                    current = path.join(current, part);
                    createdDirectories.push(current);
                }
            }
            published.push(name);
            // eslint-disable-next-line no-await-in-loop
            await fs.move(path.join(staged, name), destination);
        }
    } catch (error) {
        const failures: unknown[] = [];
        for (const name of published.reverse()) {
            // eslint-disable-next-line no-await-in-loop
            await fs.promises
                .rm(path.join(root, name), { force: true })
                .catch((cause: unknown) => failures.push(cause));
        }
        for (const directory of createdDirectories.reverse()) {
            // eslint-disable-next-line no-await-in-loop
            await fs.promises.rmdir(directory).catch((cause: unknown) => failures.push(cause));
        }
        for (const name of saved.reverse()) {
            // eslint-disable-next-line no-await-in-loop
            await fs
                .move(path.join(backup, name), path.join(root, name), { overwrite: true })
                .catch((cause: unknown) => failures.push(cause));
        }
        if (failures.length) {
            recovered = false;
            throw new AggregateError(failures, "Map upload needs recovery from " + backup, { cause: error });
        }
        throw error;
    } finally {
        if (recovered)
            await fs.remove(workspace).catch((error: unknown) => console.error("Could not remove " + workspace, error));
    }
}
