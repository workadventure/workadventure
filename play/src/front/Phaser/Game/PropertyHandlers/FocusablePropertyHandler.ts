import type { FocusablePropertyData } from "@workadventure/map-editor";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandler } from "./AreaPropertyHandler";

/** The camera frames the area while the player is in it. */
export class FocusablePropertyHandler implements AreaPropertyHandler<FocusablePropertyData> {
    constructor(private readonly scene: GameScene) {}

    public onEnter(property: FocusablePropertyData, { areaData }: AreaContext): void {
        const zoomMargin = property.zoom_margin ? Math.max(0, property.zoom_margin) : undefined;
        this.scene.getCameraManager().enterFocusMode(
            {
                x: areaData.x + areaData.width * 0.5,
                y: areaData.y + areaData.height * 0.5,
                width: areaData.width,
                height: areaData.height,
            },
            zoomMargin,
        );
    }

    public onLeave(): void {
        this.scene.getCameraManager().leaveFocusMode(this.scene.CurrentPlayer, 1000);
    }

    /** Framing the area again is enough: leaving first would zoom back to the player for nothing. */
    public onUpdate(oldProperty: FocusablePropertyData, property: FocusablePropertyData, context: AreaContext): void {
        this.onEnter(property, context);
    }
}
