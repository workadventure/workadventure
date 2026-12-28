import path from "path";
import fs from "fs-extra";
import type { NextFunction, Response } from "express";
import type ZipStream from "zip-stream";
import type * as unzipper from "unzipper";
import { MapListService } from "../Services/MapListService";
import { mime } from "../Services/Mime";
import { FileNotFoundError } from "./FileNotFoundError";
import type { FileSystemInterface, PrepareWamDeletion } from "./FileSystemInterface";
import { NodeError } from "./NodeError";

export class DiskFileSystem implements FileSystemInterface {
    public constructor(private baseDirectory: string) {}

    async deleteFiles(key: string, prepare?: PrepareWamDeletion): Promise<void> {
        const target = this.getFullPath(key);
        const root = path.resolve(this.baseDirectory);
        if (!(await fs.pathExists(root))) return;
        const absoluteRoot = await fs.realpath(root);
        if (target !== root) {
            const parent = await fs.realpath(path.dirname(target)).catch((error: unknown) => {
                if (NodeError.safeParse(error).data?.code === "ENOENT") return undefined;
                throw error;
            });
            if (!parent) return;
            if (parent !== path.resolve(absoluteRoot, path.relative(root, path.dirname(target)))) {
                throw new Error("Cannot delete through a symbolic link");
            }
        }
        const file = path.resolve(absoluteRoot, path.relative(root, target));
        const stat = await fs.lstat(file).catch((error: unknown) => {
            if (NodeError.safeParse(error).data?.code === "ENOENT") return undefined;
            throw error;
        });
        if (!stat || (key.endsWith("/") && !stat.isDirectory())) return;
        if (key.endsWith(".wam") && stat.isDirectory()) throw new Error("Expected a WAM file");
        await this.removeEntry(absoluteRoot, file, prepare);
    }

    private async removeEntry(root: string, file: string, prepare?: PrepareWamDeletion): Promise<void> {
        const stat = await fs.lstat(file);
        if (stat.isDirectory()) {
            for (const name of await fs.readdir(file)) {
                // eslint-disable-next-line no-await-in-loop
                await this.removeEntry(root, path.join(file, name), prepare);
            }
            if (file !== root) await fs.rmdir(file);
            return;
        }
        const confirmed =
            stat.isFile() && file.endsWith(".wam") ? await prepare?.(path.relative(root, file)) : undefined;
        await fs.unlink(file);
        confirmed?.();
    }

    async deleteFilesExceptWAM(directory: string, filesFromZip: string[]): Promise<void> {
        try {
            const fullPath = this.getFullPath(directory);
            if (await fs.pathExists(fullPath)) {
                const files = await this.getAllFilesWithin(fullPath, fullPath);
                const promises: Promise<void>[] = [];
                for (const file of files) {
                    if (file.includes(".wam")) {
                        const tmjKey = file.slice().replace(".wam", ".tmj");
                        // do not delete existing .wam file if there's no new version in zip and .tmj file with the same name exists
                        if (filesFromZip.includes(tmjKey) && !filesFromZip.includes(file)) {
                            continue;
                        }
                    }
                    promises.push(fs.promises.unlink(path.resolve(fullPath, file)));
                }
                await Promise.all(promises);
            }
        } catch (error) {
            console.error(`[${new Date().toISOString()}]`, error);
        }
    }

    async exist(virtualPath: string): Promise<boolean> {
        const fullPath = this.getFullPath(virtualPath);
        return await fs.pathExists(fullPath);
    }

    async move(virtualPath: string, newVirtualPath: string): Promise<void> {
        const fullPath = this.getFullPath(virtualPath);
        const newFullPath = this.getFullPath(newVirtualPath);

        await fs.move(fullPath, newFullPath);
    }

    async copy(virtualPath: string, newVirtualPath: string): Promise<void> {
        const fullPath = this.getFullPath(virtualPath);
        const newFullPath = this.getFullPath(newVirtualPath);

        await fs.copy(fullPath, newFullPath, { errorOnExist: true });
    }

    async writeFile(zipEntry: unzipper.File, targetFilePath: string): Promise<void> {
        const fullPath = this.getFullPath(targetFilePath);
        const dir = path.dirname(fullPath);
        await fs.mkdirp(dir);

        const writeStream = fs.createWriteStream(fullPath, { flags: "w" });
        zipEntry.stream().pipe(writeStream);
        await new Promise((resolve, reject) => {
            writeStream.on("finish", resolve);
            writeStream.on("error", reject);
        });
    }

    async listFiles(virtualDirectory: string, extension?: string): Promise<string[]> {
        const pathToDir = path.resolve(this.baseDirectory, virtualDirectory);
        const list = await this.getAllFilesWithin(pathToDir, pathToDir);
        if (!extension) {
            return list;
        }
        return list.filter((file) => path.extname(file) === extension);
    }

    private getFullPath(filePath: string) {
        if (filePath.includes("..")) {
            throw new Error("Invalid path.");
        }
        return path.resolve(path.join(this.baseDirectory, filePath));
    }

    serveStaticFile(virtualPath: string, res: Response, next: NextFunction): void {
        (async () => {
            const fullPath = this.getFullPath(virtualPath);
            if (await fs.pathExists(fullPath)) {
                // `sendFile` does not know the map formats (.tmj, .wam...) and would send them as application/octet-stream.
                const contentType = mime.getType(fullPath);
                if (contentType) {
                    res.set("Content-Type", contentType);
                }
                res.sendFile(fullPath, (err) => {
                    if (err) {
                        next(err);
                    }
                });
            } else {
                next();
            }
        })().catch((e) => {
            next(e);
        });
    }

    async readFileAsString(virtualPath: string): Promise<string> {
        const fullPath = this.getFullPath(virtualPath);
        try {
            return await fs.readFile(fullPath, {
                encoding: "utf-8",
            });
        } catch (e) {
            const nodeError = NodeError.safeParse(e);
            if (e instanceof Error && nodeError.success && nodeError.data.code === "ENOENT") {
                throw new FileNotFoundError(e.message, {
                    cause: e,
                });
            }
            throw e;
        }
    }

    async writeStringAsFile(virtualPath: string, content: string): Promise<void> {
        const fullPath = this.getFullPath(virtualPath);
        const dir = path.dirname(fullPath);
        await fs.mkdirp(dir);
        return fs.writeFile(fullPath, content, {
            encoding: "utf-8",
        });
    }

    async writeByteArrayAsFile(virtualPath: string, content: Uint8Array): Promise<void> {
        const fullPath = this.getFullPath(virtualPath);
        const dir = path.dirname(fullPath);
        await fs.mkdirp(dir);
        return fs.writeFile(fullPath, Buffer.from(content), { encoding: "utf-8" });
    }

    async archiveDirectory(archive: ZipStream, virtualPath: string): Promise<void> {
        const fullPath = this.getFullPath(virtualPath);
        await this.addDirectoryToArchive(archive, fullPath, "");
    }

    private async addDirectoryToArchive(
        archive: ZipStream,
        directory: string,
        archiveDirectory: string,
    ): Promise<void> {
        const entries = await fs.readdir(directory, { withFileTypes: true });
        for (const entry of entries) {
            if (entry.name === MapListService.CACHE_NAME || entry.name.startsWith(".")) {
                continue;
            }

            const fullPath = path.join(directory, entry.name);
            const archivePath = path.posix.join(archiveDirectory, entry.name);
            if (entry.isDirectory()) {
                // zip-stream writes entries sequentially, so keep the recursive walk ordered.
                // eslint-disable-next-line no-await-in-loop
                await this.addDirectoryToArchive(archive, fullPath, archivePath);
                continue;
            }
            if (!entry.isFile()) {
                continue;
            }

            // zip-stream writes entries sequentially, so keep archive writes ordered.
            // eslint-disable-next-line no-await-in-loop
            await new Promise<void>((resolve, reject) => {
                archive.entry(fs.createReadStream(fullPath), { name: archivePath }, (err) => {
                    if (err) {
                        reject(err);
                        return;
                    }
                    resolve();
                });
            });
        }
    }

    async getAllFilesWithin(dir: string, startingDir: string): Promise<string[]> {
        try {
            let results: string[] = [];
            const list = await fs.promises.readdir(dir);
            for (let file of list) {
                file = path.resolve(dir, file);
                // TODO: Optimize this by using a Promise.all
                // eslint-disable-next-line no-await-in-loop
                const stat = await fs.promises.lstat(file);
                if (stat.isSymbolicLink()) continue;
                if (stat && stat.isDirectory()) {
                    /* Recurse into a subdirectory */
                    // TODO: Optimize this by using a Promise.all
                    // eslint-disable-next-line no-await-in-loop
                    results = results.concat(await this.getAllFilesWithin(file, startingDir));
                } else {
                    /* Is a file */
                    results.push(path.relative(startingDir, file));
                }
            }
            return results.map((path) => (path.indexOf("/") === 0 ? path.substring(1) : path));
        } catch (e) {
            const nodeError = NodeError.safeParse(e);
            if (e instanceof Error && nodeError.success && nodeError.data.code === "ENOENT") {
                return [];
            }
            throw e;
        }
    }
}
