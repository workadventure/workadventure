import type { Request } from "express";
import type { AreaDataProperty } from "@workadventure/map-editor";
import { WAMFileFormat } from "@workadventure/map-editor";
import { wamFileMigration } from "@workadventure/map-editor/src/Migrations/WamFileMigration";
import pLimit from "p-limit";
import { LockByKey } from "@workadventure/shared-utils/src/LockByKey";
import * as Sentry from "@sentry/node";
import { mapsManager } from "../MapsManager";
import { getRequestDomain, mapPath } from "../Services/PathMapper";
import { uploadDetector } from "../Services/UploadDetector";
import { _axios } from "../Services/axiosInstance";
import type { MapListService } from "../Services/MapListService";
import type { FileSystemInterface } from "./FileSystemInterface";

const limit = pLimit(10);
// Two overlapping reference scans must not both release the same shared room.
const deletionLocks = new LockByKey<string>(report, report);

function roomId(property: AreaDataProperty): string | undefined {
    return property.type === "matrixRoomPropertyData" ? property.serverData?.matrixRoomId : undefined;
}

async function readProperties(files: FileSystemInterface, key: string): Promise<AreaDataProperty[] | undefined> {
    const raw = await files.readFileAsString(key);
    try {
        const wam = WAMFileFormat.parse(wamFileMigration.migrate(JSON.parse(raw)));
        return wam.areas.flatMap((area) => area.properties);
    } catch (error) {
        // Invalid maps must still be removable.
        Sentry.captureException(error);
        return undefined;
    }
}

function report(error: unknown) {
    console.error("Map deletion notification failed", error);
    Sentry.captureException(error);
}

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

    private preserve(properties: AreaDataProperty[]) {
        for (const property of properties) {
            const id = roomId(property);
            if (id) this.matrix.delete(id);
        }
    }

    async checkReferences(): Promise<void> {
        if (!this.matrix.size) return;
        try {
            const keys = await this.files.listFiles(this.tenant, ".wam");
            await Promise.all(
                keys.map((key) =>
                    limit(async () => {
                        if (!this.matrix.size) return;
                        const properties = await readProperties(this.files, this.tenant + key);
                        if (properties) this.preserve(properties);
                        else this.matrix.clear();
                    }),
                ),
            );
            for (const key of mapsManager.getLoadedMaps()) {
                if (!key.startsWith(this.tenant)) continue;
                const wam = mapsManager.getWamFile(key)?.getWam();
                if (wam) this.preserve(wam.areas.flatMap((area) => area.properties));
            }
        } catch (error) {
            this.matrix.clear();
            report(error);
        }
    }

    async notify(req: Request): Promise<void> {
        const prefix = (req.header("x-forwarded-prefix") ?? "").replace(/\/$/, "") + req.baseUrl;
        const base = req.protocol + "://" + getRequestDomain(req) + prefix + "/";
        const notifications = Array.from(this.keys, (key) => {
            const path = key.slice(this.tenant.length).split("/").map(encodeURIComponent).join("/");
            return limit(() => uploadDetector.delete(base + path));
        });
        const hooks = [...this.resources, ...this.matrix.values()].flatMap((property) => {
            const url = property.resourceUrl;
            return url ? [limit(() => _axios.delete(url, { data: property, timeout: 15000 }))] : [];
        });
        for (const result of await Promise.allSettled([...notifications, ...hooks])) {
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
