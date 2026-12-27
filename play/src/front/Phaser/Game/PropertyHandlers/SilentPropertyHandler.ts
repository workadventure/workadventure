import type { SilentPropertyData } from "@workadventure/map-editor";
import { silentStore } from "../../../Stores/MediaStore";
import type { AreaPropertyHandler } from "./AreaPropertyHandler";

/** No conversation can start while the player is in the area. */
export class SilentPropertyHandler implements AreaPropertyHandler<SilentPropertyData> {
    public onEnter(): void {
        silentStore.setAreaSilent(true);
    }

    public onLeave(): void {
        silentStore.setAreaSilent(false);
    }

    /** No edit changes what a silent area does: leaving and entering again would only unsilence it for an instant. */
    public onUpdate(): void {}
}
