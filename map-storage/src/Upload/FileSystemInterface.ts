import type { NextFunction, Response } from "express";
import type ZipStream from "zip-stream";
import type * as unzipper from "unzipper";

/** Read the WAM before removal and return a callback for a confirmed deletion. */
export type PrepareWamDeletion = (key: string) => Promise<() => void>;

export interface FileSystemInterface {
    deleteFiles(path: string, prepare?: PrepareWamDeletion): Promise<void>;

    deleteFilesExceptWAM(directory: string, retained: ReadonlySet<string>): Promise<void>;

    writeFile(zipEntry: unzipper.File, targetFilePath: string): Promise<void>;

    exist(virtualPath: string): Promise<boolean>;

    move(virtualPath: string, newVirtualPath: string): Promise<void>;

    copy(virtualPath: string, newVirtualPath: string): Promise<void>;

    serveStaticFile(virtualPath: string, res: Response, next: NextFunction): void;

    readFileAsString(virtualPath: string): Promise<string>;

    listFiles(virtualDirectory: string, extension?: string): Promise<string[]>;

    writeStringAsFile(virtualPath: string, content: string): Promise<void>;

    archiveDirectory(archive: ZipStream, virtualPath: string): Promise<void>;

    writeByteArrayAsFile(virtualPath: string, content: Uint8Array): Promise<void>;
}
