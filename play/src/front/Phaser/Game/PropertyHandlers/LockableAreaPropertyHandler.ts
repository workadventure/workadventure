import type { LockableAreaPropertyData } from "@workadventure/map-editor";
import { get } from "svelte/store";
import { areaPropertyVariablesManagerStore } from "../../../Stores/AreaPropertyVariablesStore";
import { currentPlayerLockableAreasStore } from "../../../Stores/CurrentPlayerAreaLockStore";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandler } from "./AreaPropertyHandler";

/** The players in the area may lock it. */
export class LockableAreaPropertyHandler implements AreaPropertyHandler<LockableAreaPropertyData> {
    constructor(private readonly scene: GameScene) {}

    public onEnter(property: LockableAreaPropertyData, { areaData }: AreaContext): void {
        const lockState = get(areaPropertyVariablesManagerStore)?.getVariable(areaData.id, property.id, "lock");
        currentPlayerLockableAreasStore.update((list) => {
            if (list.some((e) => e.areaId === areaData.id && e.propertyId === property.id)) {
                return list;
            }
            return [
                ...list,
                {
                    areaId: areaData.id,
                    propertyId: property.id,
                    lockState: Boolean(lockState),
                    areaName: areaData.name ?? "",
                },
            ];
        });
    }

    public onLeave(property: LockableAreaPropertyData, { areaData }: AreaContext): void {
        currentPlayerLockableAreasStore.update((list) =>
            list.filter((e) => !(e.areaId === areaData.id && e.propertyId === property.id)),
        );

        const areasManager = this.scene.getGameMapFrontWrapper().areasManager;
        const isLocked = get(areaPropertyVariablesManagerStore)?.getVariable(areaData.id, property.id, "lock");
        if (isLocked === true && areasManager) {
            // Unlock when area becomes empty is handled by the back on user leave
            // Update collision to block this player from re-entering the locked area
            areasManager.updateAreaCollision(areaData.id);
        }
    }

    /** Lock state changes come from the area property variables, not from the map: only the tags matter here. */
    public onUpdate(oldProperty: LockableAreaPropertyData, property: LockableAreaPropertyData): void {
        const oldTags = oldProperty.allowedTags ?? [];
        const newTags = property.allowedTags ?? [];
        if (oldTags.length !== newTags.length || newTags.some((tag) => !oldTags.includes(tag))) {
            // The UI re-evaluates who may lock (button disabled vs enabled)
            currentPlayerLockableAreasStore.update((list) => [...list]);
        }
    }

    public leaveAll(): void {
        currentPlayerLockableAreasStore.set([]);
    }
}
