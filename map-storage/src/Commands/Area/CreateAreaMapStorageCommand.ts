import { isDeepStrictEqual } from "util";
import type { AreaDataProperty, AreaData, WamFile } from "@workadventure/map-editor";
import { AreaDataProperties, CreateAreaCommand } from "@workadventure/map-editor";
import pLimit from "p-limit";
import type { HookManager } from "../../Modules/HookManager";
import { keepAssignedChatRooms } from "../../Services/keepAssignedChatRooms";

const limit = pLimit(10);

/**
 * Runs the "property added" hooks for every property of the new area, as UpdateAreaMapStorageCommand does for
 * the properties it adds. A copied area needs them: without them, it would keep using the chat room and the
 * uploaded files of the area it was copied from.
 */
export class CreateAreaMapStorageCommand extends CreateAreaCommand {
    /** Set by execute(): whether the server or a hook changed a property, which the client that sent it does not know. */
    public propertiesChangedByHooks = false;

    constructor(
        wamFile: WamFile,
        areaObjectConfig: AreaData,
        commandId: string | undefined,
        private hookManager: HookManager,
        private hostname: string,
    ) {
        super(wamFile, areaObjectConfig, commandId);
    }

    public async execute(): Promise<void> {
        if (this.wamFile.getGameMapAreas().getArea(this.areaConfig.id)) {
            return super.execute();
        }
        AreaDataProperties.parse(this.areaConfig.properties);
        const roomsChanged = keepAssignedChatRooms([], this.areaConfig.properties);
        const properties = AreaDataProperties.parse(this.areaConfig.properties);
        const changed = await Promise.all(properties.map((property) => limit(() => this.fireAddHooks(property))));
        this.propertiesChangedByHooks = roomsChanged || changed.includes(true);
        await super.execute();
    }

    public getProperties(): AreaDataProperties {
        return this.areaConfig.properties;
    }

    /** Returns whether the hooks changed the property. */
    private async fireAddHooks(property: AreaDataProperty): Promise<boolean> {
        const before = structuredClone(property);
        try {
            await this.hookManager.fireAreaPropertyAdd(this.areaConfig, property, this.hostname);
        } catch (error) {
            console.error(`[${new Date().toISOString()}] Failed to run the hooks of a new area property`, error);
        }
        return !isDeepStrictEqual(
            before,
            this.areaConfig.properties.find((p) => p.id === before.id),
        );
    }
}
