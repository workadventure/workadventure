import type { TooltipPropertyData } from "@workadventure/map-editor";
import type { GameScene } from "../GameScene";
import type { AreaPropertyHandler } from "./AreaPropertyHandler";

/** A text bubble shows above the player while they are in the area. */
export class TooltipPropertyHandler implements AreaPropertyHandler<TooltipPropertyData> {
    constructor(private readonly scene: GameScene) {}

    public onEnter(property: TooltipPropertyData): void {
        // Calculate the duration. If the value is 0 or -1, the duration is infinite and we set it to -1
        // If the duration is more than 0, we convert second (value used in the map editor) to milliseconds
        const duration = property.duration < 1 ? -1 : property.duration * 1000;

        this.scene.CurrentPlayer.playText(property.id, property.content, duration);
    }

    public onLeave(property: TooltipPropertyData): void {
        this.scene.CurrentPlayer.destroyText(property.id);
    }
}
