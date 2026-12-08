import * as Phaser from "phaser";
import type { AreaData, HighlightPropertyData } from "@workadventure/map-editor";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandler } from "./AreaPropertyHandler";

import Rectangle = Phaser.Geom.Rectangle;
import Color = Phaser.Display.Color;

/** The rest of the map darkens while the player is in the area. */
export class HighlightPropertyHandler implements AreaPropertyHandler<HighlightPropertyData> {
    constructor(private readonly scene: GameScene) {}

    public onEnter(property: HighlightPropertyData, { areaData }: AreaContext): void {
        if (!this.scene.focusFx) {
            // Maybe not supported (Canvas renderer)
            return;
        }
        this.scene.focusFx.attachToArea(areaData);
        this.scene.focusFx.setFeather(property.gradientWidth);
        this.scene.focusFx.setColor(Color.HexStringToColor(property.color));
        this.scene.focusFx.setTargetDarkness(property.opacity);
        this.scene.focusFx.setTransitionDuration(property.duration);
        this.scene.focusFx.show();

        // Rules, if there is a listener zone property attached with another Speaker zone, We could imagine highlight two zone, with the speakers and attendees
        // Check if there is "listenerMegaphone"
        const speakerZone = areaData.properties.find(
            (property) => property.type === "listenerMegaphone" || property.type === "speakerMegaphone",
        );
        if (speakerZone == undefined) return;

        const areas = this.scene.getGameMap().getWamFile()?.getGameMapAreas()?.getAreas();
        // Check if there is "speakerZone" or "listenerMegaphone"
        const speakerZoneAreas: AreaData[] = [];
        if (speakerZone.type === "listenerMegaphone") {
            // If "listenerMegaphone", get the speaker zone attached
            const speakerZoneArea = areas?.get(speakerZone.speakerZoneName);
            if (speakerZoneArea != undefined) speakerZoneAreas.push(speakerZoneArea);
        }
        if (speakerZone.type === "speakerMegaphone") {
            // If "speakerZone", get all listners zone attached
            areas?.forEach((area) => {
                if (
                    area.properties.find((c) => c.type === "listenerMegaphone" && c.speakerZoneName == areaData.id) ==
                    undefined
                )
                    return;
                speakerZoneAreas.push(area);
            });
        }

        if (speakerZoneAreas.length == 0) return;

        // Merge all zone and create new one will be highlighted
        const unionRect = mergeZones([...speakerZoneAreas, areaData]);

        this.scene.focusFx.attachToArea(unionRect);
        this.scene.focusFx.setFeather(property.gradientWidth);
        this.scene.focusFx.setColor(Color.HexStringToColor(property.color));
        this.scene.focusFx.setTargetDarkness(property.opacity);
        this.scene.focusFx.setTransitionDuration(property.duration);
        this.scene.focusFx.show();
    }

    public onLeave(): void {
        this.scene.focusFx?.hide();
    }

    /** Highlighting the area again is enough: leaving first would fade the map back in for nothing. */
    public onUpdate(oldProperty: HighlightPropertyData, property: HighlightPropertyData, context: AreaContext): void {
        this.onEnter(property, context);
    }

    /** The highlight of a megaphone area also covers the areas linked to it, which may have changed. */
    public refresh(areaData: AreaData): void {
        const property = areaData.properties.find((property) => property.type === "highlight");
        if (property) {
            this.onEnter(property, { areaData });
        }
    }
}

/** The smallest rectangle holding all the zones. */
function mergeZones(zones: AreaData[]): Rectangle {
    let left = Number.POSITIVE_INFINITY;
    let top = Number.POSITIVE_INFINITY;
    let right = Number.NEGATIVE_INFINITY;
    let bottom = Number.NEGATIVE_INFINITY;

    for (const z of zones) {
        // assuming origin 0,0 !!
        left = Math.min(left, z.x);
        top = Math.min(top, z.y);
        right = Math.max(right, z.x + z.width);
        bottom = Math.max(bottom, z.y + z.height);
    }

    return new Rectangle(left, top, right - left, bottom - top);
}
