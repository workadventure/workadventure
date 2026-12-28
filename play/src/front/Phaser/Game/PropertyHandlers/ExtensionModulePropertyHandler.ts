import type { ExtensionModuleAreaPropertyData } from "@workadventure/map-editor";
import { get } from "svelte/store";
import { externalMeetingEnded, externalMeetingStarted } from "../../../ExternalModule/ExternalMeetingAnalytics";
import { extensionModuleStore } from "../../../Stores/GameSceneStore";
import { inJitsiStore } from "../../../Stores/MediaStore";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandler } from "./AreaPropertyHandler";

/** The extension modules (Microsoft Teams, ...) run what their areas do. */
export class ExtensionModulePropertyHandler implements AreaPropertyHandler<ExtensionModuleAreaPropertyData> {
    constructor(private readonly scene: GameScene) {}

    public onEnter(
        property: ExtensionModuleAreaPropertyData,
        { areaData }: AreaContext,
        abortSignal: AbortSignal,
    ): void {
        for (const module of get(extensionModuleStore)) {
            const areaMapEditor = module.areaMapEditor?.();
            const subtypeEditor = areaMapEditor?.[property.subtype];
            if (!subtypeEditor?.handleAreaPropertyOnEnter) {
                continue;
            }
            subtypeEditor.handleAreaPropertyOnEnter(areaData, abortSignal);
            inJitsiStore.set(true);
            // Only the modules that declare their area a meeting — the same flag the
            // editor and the pathfinder read, so a todo-list panel is not a meeting
            // here either.
            if (subtypeEditor.isMeeting) {
                externalMeetingStarted(property.subtype, areaData.id, this.scene.roomUrl);
            }
        }
    }

    public onLeave(property: ExtensionModuleAreaPropertyData, { areaData }: AreaContext): void {
        for (const module of get(extensionModuleStore)) {
            const subtypeEditor = module.areaMapEditor?.()?.[property.subtype];
            if (!subtypeEditor?.handleAreaPropertyOnLeave) {
                continue;
            }
            subtypeEditor.handleAreaPropertyOnLeave(areaData);
            inJitsiStore.set(false);
            externalMeetingEnded(property.subtype);
        }
    }

    /** An edit is not applied to a player already in the area: the module keeps its session until they leave. */
    public onUpdate(): void {}
}
