import type { AreaData, AreaDataProperties, AreaDataProperty } from "@workadventure/map-editor";
import type { Unsubscriber } from "svelte/store";
import { notificationPlayingStore } from "../../../Stores/NotificationStore";
import { currentPlayerLockableAreasStore } from "../../../Stores/CurrentPlayerAreaLockStore";
import { areaPropertyVariablesManagerStore } from "../../../Stores/AreaPropertyVariablesStore";
import type { Area } from "../../Entity/Area";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandlers } from "../PropertyHandlers/AreaPropertyHandler";
import { ExitPropertyHandler } from "../PropertyHandlers/ExitPropertyHandler";
import { ExtensionModulePropertyHandler } from "../PropertyHandlers/ExtensionModulePropertyHandler";
import { FocusablePropertyHandler } from "../PropertyHandlers/FocusablePropertyHandler";
import { HighlightPropertyHandler } from "../PropertyHandlers/HighlightPropertyHandler";
import { JitsiRoomPropertyHandler } from "../PropertyHandlers/JitsiRoomPropertyHandler";
import { LivekitRoomPropertyHandler } from "../PropertyHandlers/LivekitRoomPropertyHandler";
import { LockableAreaPropertyHandler } from "../PropertyHandlers/LockableAreaPropertyHandler";
import { MatrixRoomPropertyHandler } from "../PropertyHandlers/MatrixRoomPropertyHandler";
import {
    ListenerMegaphonePropertyHandler,
    MegaphoneZones,
    SpeakerMegaphonePropertyHandler,
} from "../PropertyHandlers/MegaphonePropertyHandlers";
import { OpenFilePropertyHandler } from "../PropertyHandlers/OpenFilePropertyHandler";
import { OpenWebsitePropertyHandler } from "../PropertyHandlers/OpenWebsitePropertyHandler";
import { PersonalAreaPropertyHandler } from "../PropertyHandlers/PersonalAreaPropertyHandler";
import { PlayAudioPropertyHandler } from "../PropertyHandlers/PlayAudioPropertyHandler";
import { SilentPropertyHandler } from "../PropertyHandlers/SilentPropertyHandler";
import { TooltipPropertyHandler } from "../PropertyHandlers/TooltipPropertyHandler";

/** The property of type `Type`. Its `type` field lets TypeScript infer `Type` from a property of the union. */
type PropertyOf<Type extends AreaDataProperty["type"]> = Extract<AreaDataProperty, { type: Type }> & { type: Type };

/** Runs the handler of each property of the areas the player enters, is in while they are edited, and leaves. */
export class AreasPropertiesListener {
    private readonly handlers: AreaPropertyHandlers;
    /** Aborted when the player leaves the area holding the property, or when the property is edited. By property id. */
    private readonly abortControllers = new Map<string, AbortController>();

    private _areaPropertyVariablesSubscription: Unsubscriber | undefined;
    private _variableChangesSubscription: Unsubscriber | undefined;

    constructor(private readonly scene: GameScene) {
        const megaphoneZones = new MegaphoneZones(scene);
        const highlight = new HighlightPropertyHandler(scene);
        this.handlers = {
            openWebsite: new OpenWebsitePropertyHandler(scene),
            openFile: new OpenFilePropertyHandler(scene),
            jitsiRoomProperty: new JitsiRoomPropertyHandler(scene),
            playAudio: new PlayAudioPropertyHandler(scene),
            focusable: new FocusablePropertyHandler(scene),
            highlight,
            livekitRoomProperty: new LivekitRoomPropertyHandler(scene),
            silent: new SilentPropertyHandler(),
            speakerMegaphone: new SpeakerMegaphonePropertyHandler(scene, megaphoneZones),
            listenerMegaphone: new ListenerMegaphonePropertyHandler(scene, megaphoneZones, highlight),
            exit: new ExitPropertyHandler(scene),
            personalAreaPropertyData: new PersonalAreaPropertyHandler(scene),
            extensionModule: new ExtensionModulePropertyHandler(scene),
            matrixRoomPropertyData: new MatrixRoomPropertyHandler(scene),
            tooltipPropertyData: new TooltipPropertyHandler(scene),
            lockableAreaPropertyData: new LockableAreaPropertyHandler(scene),
        };

        // Subscribe to area property variable changes to update lock state store
        // We subscribe to the manager store to handle cases where the manager is set later
        this._areaPropertyVariablesSubscription = areaPropertyVariablesManagerStore.subscribe((manager) => {
            // Clean up previous subscription when manager changes
            if (this._variableChangesSubscription) {
                this._variableChangesSubscription();
                this._variableChangesSubscription = undefined;
            }

            if (!manager) {
                return;
            }

            // Subscribe to the manager's variable changes
            this._variableChangesSubscription = manager.variableChanges.subscribe((change) => {
                if (!change || change.key !== "lock") {
                    return;
                }

                currentPlayerLockableAreasStore.update((list) =>
                    list.map((entry) =>
                        entry.areaId === change.areaId && entry.propertyId === change.propertyId
                            ? { ...entry, lockState: Boolean(change.value) }
                            : entry,
                    ),
                );
            });
        });
    }

    public onEnterAreasHandler(areasData: AreaData[], areas?: Area[]): void {
        // Largest first: when nested zones are entered in the same frame (spawn, teleport), the innermost one is
        // entered last, as when walking in. The chat relies on it to find the deepest zone (sortRoomsByZoneDepth).
        const areasFromOutermost = [...areasData].sort((a, b) => b.width * b.height - a.width * a.height);
        for (const areaData of areasFromOutermost) {
            if (!areaData.properties) {
                continue;
            }

            // Add new notification to show at the user that he entered a new area
            if (areaData.name && areaData.name !== "") {
                notificationPlayingStore.playNotification(areaData.name, "icon-tool-area.png", areaData.id);
            }

            const context: AreaContext = { areaData, area: areas?.find((area) => area.areaData.id === areaData.id) };
            for (const property of areaData.properties) {
                this.enterProperty(property, context);
            }
        }
    }

    /** The properties of an area the player is in were edited. */
    public onUpdateAreasHandler(
        areaData: AreaData,
        oldProperties: AreaDataProperties | undefined,
        newProperties: AreaDataProperties | undefined,
    ): void {
        if (newProperties === undefined) {
            return;
        }

        const context: AreaContext = { areaData };
        for (const oldProperty of oldProperties ?? []) {
            const newProperty = newProperties.find((searchedProperty) => searchedProperty.id === oldProperty.id);
            if (newProperty === undefined) {
                this.leaveProperty(oldProperty, context);
            } else if (JSON.stringify(oldProperty) !== JSON.stringify(newProperty)) {
                this.updateProperty(oldProperty, newProperty, context);
            }
        }

        for (const newProperty of newProperties) {
            if (!oldProperties?.some((oldProperty) => oldProperty.id === newProperty.id)) {
                this.enterProperty(newProperty, context);
            }
        }
    }

    public onLeaveAreasHandler(areasData: AreaData[], areas?: Area[]): void {
        for (const areaData of areasData) {
            if (!areaData.properties) {
                continue;
            }
            // Remove notification for area
            notificationPlayingStore.removeNotificationById(areaData.id);

            const context: AreaContext = { areaData, area: areas?.find((area) => area.areaData.id === areaData.id) };
            for (const property of areaData.properties) {
                this.leaveProperty(property, context);
            }

            this.scene.landingAreas = this.scene.landingAreas.filter((landingArea) => landingArea.id !== areaData.id);
        }
    }

    private enterProperty<Type extends AreaDataProperty["type"]>(
        property: PropertyOf<Type>,
        context: AreaContext,
    ): void {
        const abortController = new AbortController();
        this.abortControllers.set(property.id, abortController);
        this.handlers[property.type]?.onEnter(property, context, abortController.signal);
    }

    private updateProperty<Type extends AreaDataProperty["type"]>(
        oldProperty: PropertyOf<Type>,
        newProperty: PropertyOf<Type>,
        context: AreaContext,
    ): void {
        if (oldProperty.type !== newProperty.type) {
            throw new Error("Cannot update a property with a different type");
        }
        this.abortControllers.get(oldProperty.id)?.abort();
        const abortController = new AbortController();
        this.abortControllers.set(newProperty.id, abortController);

        const handler = this.handlers[oldProperty.type];
        if (handler?.onUpdate) {
            handler.onUpdate(oldProperty, newProperty, context, abortController.signal);
        } else if (handler) {
            handler.onLeave?.(oldProperty, context);
            handler.onEnter(newProperty, context, abortController.signal);
        }
    }

    private leaveProperty<Type extends AreaDataProperty["type"]>(
        property: PropertyOf<Type>,
        context: AreaContext,
    ): void {
        this.abortControllers.get(property.id)?.abort();
        this.abortControllers.delete(property.id);
        this.handlers[property.type]?.onLeave?.(property, context);
    }

    /**
     * Cleans up all subscriptions and resources.
     * Must be called when the AreasPropertiesListener is no longer needed to prevent memory leaks.
     */
    public destroy(): void {
        // Unsubscribe from variable changes (inner subscription)
        if (this._variableChangesSubscription) {
            this._variableChangesSubscription();
            this._variableChangesSubscription = undefined;
        }

        // Unsubscribe from area property variables manager store (outer subscription)
        if (this._areaPropertyVariablesSubscription) {
            this._areaPropertyVariablesSubscription();
            this._areaPropertyVariablesSubscription = undefined;
        }

        // Abort all pending operations
        for (const abortController of this.abortControllers.values()) {
            abortController.abort();
        }
        this.abortControllers.clear();

        for (const handler of Object.values(this.handlers)) {
            handler.leaveAll?.();
        }
    }
}
