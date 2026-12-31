import { isDeepStrictEqual } from "util";
import type { AreaData, AtLeast, WamFile } from "@workadventure/map-editor";
import { AreaDataProperties, UpdateAreaCommand } from "@workadventure/map-editor";
import pLimit from "p-limit";
import type { HookManager } from "../../Modules/HookManager";
import { keepAssignedChatRooms } from "../../Services/keepAssignedChatRooms";

const limit = pLimit(10);

export class UpdateAreaMapStorageCommand extends UpdateAreaCommand {
    constructor(
        wamFile: WamFile,
        dataToModify: AtLeast<AreaData, "id">,
        commandId: string | undefined,
        oldConfig: AtLeast<AreaData, "id"> | undefined,
        private hookManager: HookManager,
        private hostname: string,
    ) {
        super(wamFile, dataToModify, commandId, oldConfig);
    }

    public async execute(): Promise<void> {
        if (this.newConfig.properties === undefined) {
            return super.execute();
        }
        const oldProperties = this.oldConfig.properties ?? [];
        AreaDataProperties.parse(this.newConfig.properties);
        keepAssignedChatRooms(oldProperties, this.newConfig.properties);
        const newProperties = AreaDataProperties.parse(this.newConfig.properties);

        const oldById = new Map(oldProperties.map((property) => [property.id, property]));
        const newById = new Map(newProperties.map((property) => [property.id, property]));

        const promises: Promise<void>[] = [];

        for (const newProperty of newProperties) {
            const oldProperty = oldById.get(newProperty.id);

            if (!oldProperty) {
                promises.push(
                    limit(async () => {
                        await this.hookManager.fireAreaPropertyAdd(this.newConfig, newProperty, this.hostname);
                    }),
                );

                continue;
            }

            if (isDeepStrictEqual(oldProperty, newProperty)) {
                continue;
            }

            promises.push(
                limit(async () => {
                    await this.hookManager.fireAreaPropertyChange(
                        this.newConfig,
                        oldProperty,
                        newProperty,
                        this.hostname,
                    );
                }),
            );
        }

        for (const oldProperty of oldProperties) {
            const existsInNewConfig = newById.has(oldProperty.id);

            if (existsInNewConfig) {
                continue;
            }

            promises.push(
                limit(async () => {
                    await this.hookManager.fireAreaPropertyDelete(this.newConfig, oldProperty, this.hostname);
                }),
            );
        }

        try {
            await Promise.all(promises);
        } catch (error) {
            console.error(`[${new Date().toISOString()}] Failed to execute all request on resourceUrl`, error);
        }

        await super.execute();
    }
}
