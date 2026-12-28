import type { EntityDataProperties, WamFile, WAMEntityData, WAMFileFormat } from "@workadventure/map-editor";
import { UpdateEntityCommand } from "@workadventure/map-editor";
import type { EntitiesManager } from "../../../GameMap/EntitiesManager";
import type { Entity } from "../../../../ECS/Entity";
import type { GameScene } from "../../../GameScene";
import type { FrontCommandInterface } from "../FrontCommandInterface";
import type { RoomConnection } from "../../../../../Connection/RoomConnection";
import { analyticsClient } from "../../../../../Administration/AnalyticsClient";

export class UpdateEntityFrontCommand extends UpdateEntityCommand implements FrontCommandInterface {
    constructor(
        wamFile: WamFile,
        entityId: string,
        dataToModify: Partial<WAMEntityData>,
        commandId: string | undefined,
        oldConfig: Partial<WAMEntityData> | undefined,
        private entitiesManager: EntitiesManager,
        private scene: GameScene,
    ) {
        super(wamFile, entityId, dataToModify, commandId, oldConfig);
    }

    public execute(): Promise<WAMFileFormat | undefined> {
        const returnVal = super.execute();
        this.handleEntityUpdate(this.newConfig);

        return returnVal;
    }

    public applyCopiedLinks(received: EntityDataProperties): void {
        const entities = this.wamFile.getGameMapEntities();
        const current = entities.getEntity(this.entityId)?.properties;
        const sent = this.newConfig.properties;
        if (!current || !sent) {
            return;
        }

        // An acknowledgement can arrive after another edit. Replace only the link we sent.
        const properties = current.map((property) => {
            const before = sent.find((p) => p.id === property.id);
            const after = received.find((p) => p.id === property.id);
            if (
                property.type === "openFile" &&
                before?.type === "openFile" &&
                after?.type === "openFile" &&
                property.link === before.link &&
                before.link !== after.link
            ) {
                return { ...property, link: after.link };
            }
            if (
                property.type === "playAudio" &&
                before?.type === "playAudio" &&
                after?.type === "playAudio" &&
                property.audioLink === before.audioLink &&
                before.audioLink !== after.audioLink
            ) {
                return { ...property, audioLink: after.audioLink };
            }
            return property;
        });
        this.newConfig.properties = received;
        if (properties.some((property, index) => property !== current[index])) {
            entities.updateEntity(this.entityId, { properties });
            this.handleEntityUpdate({ properties });
        }
    }

    public getUndoCommand(): UpdateEntityFrontCommand {
        return new UpdateEntityFrontCommand(
            this.wamFile,
            this.entityId,
            this.oldConfig,
            undefined,
            this.newConfig,
            this.entitiesManager,
            this.scene,
        );
    }

    public emitEvent(roomConnection: RoomConnection, commandId = this.commandId): void {
        const entity = this.entitiesManager.getEntities().get(this.entityId);
        if (!entity) {
            console.error("Entity not found");
            analyticsClient.trackAdminEvent("map_editor.save.failed", { reason: "entity_not_found" });
            return;
        }
        roomConnection.emitMapEditorModifyEntity(
            commandId,
            this.entityId,
            {
                x: entity.x,
                y: entity.y,
                ...this.newConfig,
            },
            {
                width: entity.width,
                height: entity.height,
            },
        );
        // From the entity, not the delta: a move or a property edit carries no prefabRef.
        analyticsClient.trackAdminEvent("map_editor.entity.updated", {
            entityType: entity.getEntityData().prefabRef.id,
        });
    }

    private handleEntityUpdate(config: Partial<WAMEntityData>): void {
        const entity = this.entitiesManager.getEntities().get(this.entityId);
        if (!entity) {
            return;
        }
        const { x: oldX, y: oldY } = entity.getOldPosition();
        entity?.updateEntity(config);
        // If the entity is activable, and not in the activatable entities array of the entity manager,
        // we add it to the array
        if (entity.isActivatable() && !this.entitiesManager.getActivatableEntities().includes(entity)) {
            this.entitiesManager.getActivatableEntities().push(entity);
        }
        this.updateCollisionGrid(entity, oldX, oldY);
        this.scene.markDirty();
    }

    private updateCollisionGrid(entity: Entity, oldX: number, oldY: number): void {
        const reversedGrid = entity.getReversedCollisionGrid();
        const grid = entity.getCollisionGrid();
        if (reversedGrid && grid) {
            this.scene.getGameMapFrontWrapper().modifyToCollisionsLayer(oldX, oldY, "0", reversedGrid);
            this.scene.getGameMapFrontWrapper().modifyToCollisionsLayer(entity.x, entity.y, "0", grid);
        }
    }
}
