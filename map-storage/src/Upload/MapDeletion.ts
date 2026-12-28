import type { Request } from "express";
import type { AreaDataProperty } from "@workadventure/map-editor";
import pLimit from "p-limit";
import { mapsManager } from "../MapsManager";
import { getRequestDomain, mapPath } from "../Services/PathMapper";
import { uploadDetector } from "../Services/UploadDetector";
import type { MapListService } from "../Services/MapListService";
import {
    deletionLocks,
    roomId,
    readProperties,
    report,
    checkReferences,
    releaseResources,
} from "./MatrixRoomReferences";
import type { FileSystemInterface } from "./FileSystemInterface";

const limit = pLimit(10);
class RemovedMaps {
    private readonly keys = new Set<string>();
    private readonly resources: AreaDataProperty[] = [];
    private readonly matrix = new Map<string, AreaDataProperty>();

    constructor(
        private readonly files: FileSystemInterface,
        private readonly tenant: string,
    ) {}

    get size() {
        return this.keys.size;
    }

    async prepare(key: string): Promise<() => void> {
        const properties = (await readProperties(this.files, key)) ?? [];
        return () => {
            this.keys.add(key);
            mapsManager.clearAfterUpload(key);
            for (const property of properties) {
                if (!property.resourceUrl) continue;
                const id = roomId(property);
                if (id) this.matrix.set(id, property);
                else this.resources.push(property);
            }
        };
    }

    async checkReferences(): Promise<void> {
        await checkReferences(this.files, this.tenant, mapsManager, this.matrix);
    }

    async notify(req: Request): Promise<void> {
        const prefix = (req.header("x-forwarded-prefix") ?? "").replace(/\/$/, "") + req.baseUrl;
        const base = req.protocol + "://" + getRequestDomain(req) + prefix + "/";
        const notifications = Array.from(this.keys, (key) => {
            const path = key.slice(this.tenant.length).split("/").map(encodeURIComponent).join("/");
            return limit(() => uploadDetector.delete(base + path));
        });
        const hooks = releaseResources([...this.resources, ...this.matrix.values()]);
        for (const result of await Promise.allSettled([...notifications, hooks])) {
            if (result.status === "rejected") report(result.reason);
        }
    }
}

export async function deleteMaps(
    req: Request,
    key: string,
    files: FileSystemInterface,
    cache: MapListService,
): Promise<boolean> {
    const tenant = mapPath("/", req);
    const removed = new RemovedMaps(files, tenant);
    const release = mapsManager.reserveDeletion(key);
    if (!release) return false;
    const failure = await deletionLocks
        .waitForLock(tenant, async () => {
            try {
                await files.deleteFiles(key, (path) => removed.prepare(path));
                if (key.endsWith(".wam") && !removed.size) throw new Error("File not found");
                return undefined;
            } catch (error) {
                return error instanceof Error ? error : new Error("Map deletion failed", { cause: error });
            } finally {
                await removed.checkReferences();
            }
        })
        .finally(release);

    if (!failure || removed.size) {
        await removed.notify(req);
        try {
            await cache.generateCacheFile(getRequestDomain(req));
        } catch (error) {
            if (!failure) throw error;
            report(error);
        }
    }
    if (failure) throw failure;
    return true;
}
