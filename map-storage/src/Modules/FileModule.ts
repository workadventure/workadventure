import type { AreaDataProperty, EntityDataProperty } from "@workadventure/map-editor";
import { CustomFileService } from "../Services/CustomFileService";
import type { HookManager } from "./HookManager";
import type { MapStorageModuleInterface } from "./MapStorageModuleInterface";

/** A copied property gets its own copy of the file it links to. */
async function onPropertyAdd<T extends AreaDataProperty | EntityDataProperty>(
    property: T,
    hostname: string,
): Promise<T> {
    const link = await new CustomFileService(hostname).copySharedFile(property);
    if (link === undefined) {
        return property;
    }
    return property.type === "openFile" ? { ...property, link } : { ...property, audioLink: link };
}

export class FileModule implements MapStorageModuleInterface {
    public init(hookManager: HookManager): void {
        hookManager.subscribeAreaPropertyAdd((area, property, hostname) => onPropertyAdd(property, hostname));
        hookManager.subscribeEntityPropertyAdd((entity, property, hostname) => onPropertyAdd(property, hostname));
        // MapsManager releases removed attachments after a successful autosave.
    }
}
