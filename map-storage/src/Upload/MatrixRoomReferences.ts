import type { AreaDataProperty, WamFile } from "@workadventure/map-editor";
import { WAMFileFormat } from "@workadventure/map-editor";
import { wamFileMigration } from "@workadventure/map-editor/src/Migrations/WamFileMigration";
import pLimit from "p-limit";
import { LockByKey } from "@workadventure/shared-utils/src/LockByKey";
import * as Sentry from "@sentry/node";
import { _axios } from "../Services/axiosInstance";
import type { FileSystemInterface } from "./FileSystemInterface";

const limit = pLimit(10);
// Two overlapping reference scans must not both release the same shared room.
export const deletionLocks = new LockByKey<string>(report, report);

export function roomId(property: AreaDataProperty): string | undefined {
    return property.type === "matrixRoomPropertyData" ? property.serverData?.matrixRoomId : undefined;
}

export async function readProperties(files: FileSystemInterface, key: string): Promise<AreaDataProperty[] | undefined> {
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

export function report(error: unknown) {
    console.error("Map deletion notification failed", error);
    Sentry.captureException(error);
}

export function matrixRooms(wam: WAMFileFormat): Map<string, AreaDataProperty> {
    const result = new Map<string, AreaDataProperty>();
    for (const area of wam.areas) {
        for (const property of area.properties) {
            const id = roomId(property);
            if (id) result.set(id, property);
        }
    }
    return result;
}

export interface LoadedMaps {
    getLoadedMaps(): string[];
    getWamFile(key: string): WamFile | undefined;
}

export async function checkReferences(
    files: FileSystemInterface,
    tenant: string,
    loaded: LoadedMaps,
    matrix: Map<string, AreaDataProperty>,
) {
    function preserve(properties: AreaDataProperty[]) {
        for (const property of properties) {
            const id = roomId(property);
            if (id) matrix.delete(id);
        }
    }
    if (!matrix.size) return;
    try {
        const keys = await files.listFiles(tenant, ".wam");
        await Promise.all(
            keys.map((key) =>
                limit(async () => {
                    if (!matrix.size) return;
                    const properties = await readProperties(files, tenant + key);
                    if (properties) preserve(properties);
                    else matrix.clear();
                }),
            ),
        );
        for (const key of loaded.getLoadedMaps()) {
            if (!key.startsWith(tenant)) continue;
            const wam = loaded.getWamFile(key)?.getWam();
            if (wam) preserve(wam.areas.flatMap((area) => area.properties));
        }
    } catch (error) {
        matrix.clear();
        report(error);
    }
}

export async function releaseResources(properties: AreaDataProperty[]) {
    const hooks = properties.flatMap((property) => {
        const url = property.resourceUrl;
        return url ? [limit(() => _axios.delete(url, { data: property, timeout: 15000 }))] : [];
    });
    for (const result of await Promise.allSettled(hooks)) {
        if (result.status === "rejected") report(result.reason);
    }
}
