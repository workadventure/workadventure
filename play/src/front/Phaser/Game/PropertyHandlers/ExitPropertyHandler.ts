import type { ExitPropertyData } from "@workadventure/map-editor";
import { Room } from "../../../Connection/Room";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandler } from "./AreaPropertyHandler";

/** Entering the area takes the player to another map, or to another place of this one. */
export class ExitPropertyHandler implements AreaPropertyHandler<ExitPropertyData> {
    constructor(private readonly scene: GameScene) {}

    public onEnter(property: ExitPropertyData, { areaData }: AreaContext): void {
        // A player who just arrived on the area does not leave straight away.
        if (this.scene.landingAreas.some((area) => area.id === areaData.id)) {
            return;
        }
        this.exit(property);
    }

    public onUpdate(oldProperty: ExitPropertyData, property: ExitPropertyData): void {
        this.exit(property);
    }

    private exit(property: ExitPropertyData): void {
        const url = property.areaName ? `${property.url}#${property.areaName}` : property.url;
        this.scene
            .onMapExit(Room.getRoomPathFromExitUrl(url, window.location.toString()))
            .catch((e) => console.error(e));
    }
}
