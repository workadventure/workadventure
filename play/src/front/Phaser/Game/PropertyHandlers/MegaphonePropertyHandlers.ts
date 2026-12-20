import * as Sentry from "@sentry/svelte";
import type { ListenerMegaphonePropertyData, SpeakerMegaphonePropertyData } from "@workadventure/map-editor";
import { getSpeakerMegaphoneAreaInfo, getSpeakerMegaphoneAreaName } from "@workadventure/map-editor/src/Utils";
import { FilterType } from "@workadventure/messages";
import { Jitsi } from "@workadventure/shared-utils";
import { AbortError } from "@workadventure/shared-utils/src/Abort/AbortError";
import { get } from "svelte/store";
import type { SpaceInterface } from "../../../Space/SpaceInterface";
import {
    isListenerStore,
    isSpeakerStore,
    listenerSharingCameraStore,
    listenerWaitingMediaStore,
} from "../../../Stores/MediaStore";
import { currentLiveStreamingSpaceStore, givenFloorSpaceStore } from "../../../Stores/MegaphoneStore";
import { megaphoneRaiseHandSpacesStore } from "../../../Stores/RaiseHandZoneSettingsStore";
import { getMegaphoneSpaceFields } from "../../../Streaming/MegaphoneSpaceFields";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandler } from "./AreaPropertyHandler";
import type { HighlightPropertyHandler } from "./HighlightPropertyHandler";

export function getAreaProximitySpaceName(rawName: string, fallbackId: string): string {
    const roomID = rawName.trim().length === 0 ? fallbackId : rawName;
    return Jitsi.slugifyJitsiRoomName(roomID, "", true).trim();
}

/**
 * Represents the state of an active megaphone zone (speaker or listener).
 * Used to track nested megaphone zones and handle role transitions.
 */
interface MegaphoneZoneState {
    spaceName: string;
    role: "speaker" | "listener";
    propertyId: string;
    seeAttendees: boolean;
    chatEnabled: boolean;
    allowTalking: boolean;
    raiseHandEnabled: boolean;
    waitingLink: string | undefined;
}

/**
 * The megaphone zones the player is currently inside, speaker and listener ones alike. Nested zones of the same
 * space switch the player's role instead of joining and leaving the space.
 */
export class MegaphoneZones {
    /** By property id. */
    public readonly active = new Map<string, MegaphoneZoneState>();

    constructor(private readonly scene: GameScene) {}

    public refreshGlobalStores(preferredSpaceName?: string): void {
        const zones = Array.from(this.active.values());
        const speakerZone = zones.find((zone) => zone.role === "speaker");
        const listenerZone =
            (preferredSpaceName
                ? zones.find((zone) => zone.spaceName === preferredSpaceName && zone.role === "listener")
                : undefined) ?? zones.find((zone) => zone.role === "listener");

        isSpeakerStore.set(speakerZone !== undefined);
        isListenerStore.set(
            speakerZone === undefined && zones.some((zone) => zone.role === "listener" && !zone.allowTalking),
        );
        // Listeners may ask the speaker for the floor, as long as one of the listener zones they stand in
        // allows it. A speaker of the same space is the host, so they never raise a hand.
        megaphoneRaiseHandSpacesStore.set(
            new Set(
                speakerZone === undefined
                    ? zones
                          .filter((zone) => zone.role === "listener" && zone.raiseHandEnabled)
                          .map((zone) => zone.spaceName)
                    : [],
            ),
        );

        const activeZone = speakerZone ?? listenerZone;
        if (!activeZone) {
            currentLiveStreamingSpaceStore.set(undefined);
            listenerWaitingMediaStore.set(undefined);
            listenerSharingCameraStore.set(false);
            return;
        }

        currentLiveStreamingSpaceStore.set(
            this.scene.proximityChatRoomManager.resolveTargetRoom(activeZone.spaceName)?.getCurrentSpace(),
        );
        listenerWaitingMediaStore.set(listenerZone?.waitingLink);
        listenerSharingCameraStore.set(listenerZone?.seeAttendees ?? false);
    }

    /**
     * Finds an active listener zone for a given space name.
     * Used to determine if we should switch roles instead of leaving the space.
     */
    public findListenerZone(spaceName: string): MegaphoneZoneState | undefined {
        for (const zone of this.active.values()) {
            if (zone.spaceName === spaceName && zone.role === "listener") {
                return zone;
            }
        }
        return undefined;
    }

    /**
     * Finds an active speaker zone for a given space name.
     * Used to determine if we should switch roles instead of leaving the space.
     */
    public findSpeakerZone(spaceName: string): MegaphoneZoneState | undefined {
        for (const zone of this.active.values()) {
            if (zone.spaceName === spaceName && zone.role === "speaker") {
                return zone;
            }
        }
        return undefined;
    }

    /**
     * Checks if talking should be allowed in a space by examining all active listener zones.
     * Returns true only if all active listener zones for the space have allowTalking=true.
     * If any zone has allowTalking=false, the user should be muted.
     */
    public shouldAllowTalking(spaceName: string): boolean {
        for (const zone of this.active.values()) {
            if (zone.spaceName === spaceName && zone.role === "listener" && !zone.allowTalking) {
                return false;
            }
        }
        return true;
    }
}

/** The player streams to the listeners of the space while they are in the area. */
export class SpeakerMegaphonePropertyHandler implements AreaPropertyHandler<SpeakerMegaphonePropertyData> {
    constructor(
        private readonly scene: GameScene,
        private readonly zones: MegaphoneZones,
    ) {}

    public onEnter(property: SpeakerMegaphonePropertyData, { areaData }: AreaContext, abortSignal: AbortSignal): void {
        this.enter(property, areaData.id, abortSignal).catch((e) => {
            console.error(e);
            Sentry.captureException(e);
        });
    }

    public onLeave(property: SpeakerMegaphonePropertyData, { areaData }: AreaContext): void {
        this.leave(property, areaData.id).catch(() => {
            console.error("Error while leaving space");
            Sentry.captureException(new Error("Error while leaving space"));
        });
    }

    private async enter(
        property: SpeakerMegaphonePropertyData,
        areaId: string,
        abortSignal: AbortSignal,
    ): Promise<void> {
        if (property.name !== undefined && property.id !== undefined) {
            const uniqRoomName = getAreaProximitySpaceName(property.name, areaId);
            const wasListener = get(isListenerStore);

            // Update stores first so the bubble closes and UI reflects "in a meeting" before stream logic.
            isSpeakerStore.set(true);
            isListenerStore.set(false);

            try {
                // Always go through the manager: it serializes joins and leaves targeting the same
                // space, so a leave enqueued by a zone-exit handler processed in the same frame
                // completes before this join runs. If we are still in the space (overlapping zones,
                // e.g. switching from listener to speaker), the join is a cheap no-op returning the
                // current space, and the room kind is switched to "speaker". Deciding here from
                // getCurrentSpaceName() instead would read state that does not reflect a queued
                // leave yet, and skip the join of a space that is about to be destroyed.
                const joinedRoom = await this.scene.proximityChatRoomManager.joinSpace(
                    uniqRoomName,
                    property.name,
                    getMegaphoneSpaceFields(property.seeAttendees),
                    true,
                    property.seeAttendees
                        ? FilterType.LIVE_STREAMING_USERS_WITH_FEEDBACK
                        : FilterType.LIVE_STREAMING_USERS,
                    !property.chatEnabled,
                    abortSignal,
                    "speaker",
                );
                // A join that finds the room already in the space completes even if the area was left meanwhile.
                if (abortSignal.aborted) {
                    return;
                }
                const space = joinedRoom.getCurrentSpace();
                if (!space) {
                    throw new Error(`Failed to join megaphone speaker space "${uniqRoomName}"`);
                }

                space.startStreaming();
                currentLiveStreamingSpaceStore.set(space);
                isSpeakerStore.set(true);
                // Join succeeded: a granted raise-hand floor is superseded by the zone speaker role.
                supersedeGrantedFloor(space);

                // Track this zone
                this.zones.active.set(property.id, {
                    spaceName: uniqRoomName,
                    role: "speaker",
                    propertyId: property.id,
                    seeAttendees: property.seeAttendees,
                    chatEnabled: property.chatEnabled,
                    allowTalking: false,
                    // The speaker is the one raised hands are addressed to, never a hand raiser.
                    raiseHandEnabled: false,
                    waitingLink: undefined,
                });
                this.zones.refreshGlobalStores(uniqRoomName);
            } catch (e) {
                isSpeakerStore.set(false);
                isListenerStore.set(wasListener);
                this.zones.refreshGlobalStores(uniqRoomName);
                if (e instanceof AbortError) {
                    return;
                }
                throw e;
            }
        }
    }

    private async leave(property: SpeakerMegaphonePropertyData, areaId: string): Promise<void> {
        if (property.name !== undefined && property.id !== undefined) {
            const uniqRoomName = getAreaProximitySpaceName(property.name, areaId);

            // Remove from tracking
            this.zones.active.delete(property.id);
            const room = this.scene.proximityChatRoomManager.resolveTargetRoom(uniqRoomName);
            const space = room?.getCurrentSpace();

            if (space) {
                try {
                    space.stopStreaming();
                } catch (error) {
                    console.error("An error occurred while stopping streaming", error);
                    Sentry.captureException(error);
                }
            }

            this.zones.refreshGlobalStores(uniqRoomName);

            // Check if still in a listener zone for the same space
            const remainingListenerZone = this.zones.findListenerZone(uniqRoomName);

            if (remainingListenerZone) {
                // Switch back to listener role instead of leaving
                room?.kind.set("listener");
                if (space) {
                    isSpeakerStore.set(false);
                    isListenerStore.set(!this.zones.shouldAllowTalking(uniqRoomName));
                    listenerWaitingMediaStore.set(remainingListenerZone.waitingLink);

                    // Restore listener-specific state
                    if (remainingListenerZone.seeAttendees) {
                        space.startListenerStreaming();
                        listenerSharingCameraStore.set(true);
                    } else {
                        listenerSharingCameraStore.set(false);
                    }
                    this.zones.refreshGlobalStores(uniqRoomName);
                    return;
                }
            }

            // Otherwise, do the full leave
            isSpeakerStore.set(false);
            currentLiveStreamingSpaceStore.set(undefined);

            await this.scene.proximityChatRoomManager.leaveSpace(uniqRoomName, true);
        }
    }
}

/** The player watches the speaker of the linked area while they are in the area. */
export class ListenerMegaphonePropertyHandler implements AreaPropertyHandler<ListenerMegaphonePropertyData> {
    constructor(
        private readonly scene: GameScene,
        private readonly zones: MegaphoneZones,
        private readonly highlight: HighlightPropertyHandler,
    ) {}

    public onEnter(property: ListenerMegaphonePropertyData, context: AreaContext, abortSignal: AbortSignal): void {
        this.enter(property, abortSignal).catch((e) => {
            if (e instanceof AbortError) {
                return;
            }
            reportError(e);
        });
    }

    public onLeave(property: ListenerMegaphonePropertyData): void {
        this.leave(property).catch(reportError);
    }

    public onUpdate(
        oldProperty: ListenerMegaphonePropertyData,
        property: ListenerMegaphonePropertyData,
        context: AreaContext,
        abortSignal: AbortSignal,
    ): void {
        this.onLeave(oldProperty);
        this.onEnter(property, context, abortSignal);
        // The highlight covers the speaker area this one is linked to, which may have changed.
        this.highlight.refresh(context.areaData);
    }

    private async enter(property: ListenerMegaphonePropertyData, abortSignal: AbortSignal): Promise<void> {
        if (property.speakerZoneName !== undefined) {
            const megaphoneAreaInfo = getSpeakerMegaphoneAreaInfo(
                this.scene.getGameMap().getWamFile()?.getGameMapAreas().getAreas(),
                property.speakerZoneName,
            );

            if (!megaphoneAreaInfo) {
                return;
            }

            const { name: speakerZoneName, seeAttendees } = megaphoneAreaInfo;

            {
                const uniqRoomName = getAreaProximitySpaceName(speakerZoneName, property.speakerZoneName);

                // Speaker has priority: if we are also inside a speaker zone of this space, only
                // track this listener zone, don't change the role. Unlike the room state,
                // the active zones are updated synchronously by the enter/leave handlers, so
                // this check cannot be stale.
                const existingSpeakerZone = this.zones.findSpeakerZone(uniqRoomName);
                if (existingSpeakerZone) {
                    // Just track this listener zone, but don't change the role
                    this.zones.active.set(property.id, {
                        spaceName: uniqRoomName,
                        role: "listener",
                        propertyId: property.id,
                        seeAttendees,
                        chatEnabled: property.chatEnabled,
                        allowTalking: property.allowTalking,
                        raiseHandEnabled: property.raiseHandEnabled ?? true,
                        waitingLink: property.waitingLink,
                    });
                    this.zones.refreshGlobalStores(uniqRoomName);
                    return;
                }

                // Always go through the manager (see SpeakerMegaphonePropertyHandler.enter for why
                // we must not decide from getCurrentSpaceName() here): if we are still in the
                // space, the join is a no-op returning the current space and the room kind is
                // switched to "listener"; if a leave is queued, the join runs after it and rebuilds
                // the space.
                const joinedRoom = await this.scene.proximityChatRoomManager.joinSpace(
                    uniqRoomName,
                    speakerZoneName,
                    getMegaphoneSpaceFields(seeAttendees),
                    true,
                    seeAttendees ? FilterType.LIVE_STREAMING_USERS_WITH_FEEDBACK : FilterType.LIVE_STREAMING_USERS,
                    !property.chatEnabled,
                    abortSignal,
                    "listener",
                );
                // See SpeakerMegaphonePropertyHandler.enter.
                if (abortSignal.aborted) {
                    return;
                }
                const space = joinedRoom.getCurrentSpace();
                if (!space) {
                    throw new Error(`Failed to join megaphone listener space "${uniqRoomName}"`);
                }
                currentLiveStreamingSpaceStore.set(space);
                listenerWaitingMediaStore.set(property.waitingLink);

                listenerSharingCameraStore.set(seeAttendees);
                // Use startListenerStreaming() instead of startStreaming()
                // This enables streaming WITHOUT setting megaphoneState=true,
                // so the listener remains invisible to other listeners
                if (seeAttendees) {
                    space.startListenerStreaming();
                }

                // Track this zone
                this.zones.active.set(property.id, {
                    spaceName: uniqRoomName,
                    role: "listener",
                    propertyId: property.id,
                    seeAttendees,
                    chatEnabled: property.chatEnabled,
                    allowTalking: property.allowTalking,
                    raiseHandEnabled: property.raiseHandEnabled ?? true,
                    waitingLink: property.waitingLink,
                });
                isListenerStore.set(!property.allowTalking);
                this.zones.refreshGlobalStores(uniqRoomName);
            }
        }
    }

    private async leave(property: ListenerMegaphonePropertyData): Promise<void> {
        if (property.speakerZoneName !== undefined) {
            const speakerZoneName = getSpeakerMegaphoneAreaName(
                this.scene.getGameMap().getWamFile()?.getGameMapAreas().getAreas(),
                property.speakerZoneName,
            );
            if (speakerZoneName !== undefined) {
                const uniqRoomName = getAreaProximitySpaceName(speakerZoneName, property.speakerZoneName);

                // Remove from tracking
                this.zones.active.delete(property.id);
                this.zones.refreshGlobalStores(uniqRoomName);

                // Check if still in a speaker zone for the same space
                const remainingSpeakerZone = this.zones.findSpeakerZone(uniqRoomName);
                if (remainingSpeakerZone) {
                    // Still in speaker zone, don't leave the space
                    return;
                }

                // Check if still in another listener zone for the same space
                const remainingListenerZone = this.zones.findListenerZone(uniqRoomName);
                if (remainingListenerZone) {
                    // Still in another listener zone, update mute state based on remaining zones
                    isListenerStore.set(!this.zones.shouldAllowTalking(uniqRoomName));
                    this.zones.refreshGlobalStores(uniqRoomName);
                    return;
                }

                await this.scene.proximityChatRoomManager.leaveSpace(uniqRoomName, true);

                currentLiveStreamingSpaceStore.set(undefined);
                isListenerStore.set(false);
                listenerWaitingMediaStore.set(undefined);
                // Reset seeAttendees camera sharing state
                listenerSharingCameraStore.set(false);
                this.zones.refreshGlobalStores(uniqRoomName);
            }
        }
    }
}

/**
 * Called when the local user becomes a speaker in `newSpace` through a megaphone zone. If they were holding a
 * floor granted through a raised hand in a DIFFERENT space — typically the global (room-level) megaphone, which
 * is NOT tracked by the megaphone zones — that space would keep streaming forever once they leave this zone,
 * because the zone-leave logic only ever tears down zone spaces. So stop the granted stream here before dropping
 * the grant (dropping the grant also hides the "give back the floor" control).
 */
function supersedeGrantedFloor(newSpace: SpaceInterface): void {
    const grantedSpace = get(givenFloorSpaceStore);
    if (grantedSpace && grantedSpace !== newSpace) {
        try {
            grantedSpace.stopStreaming();
        } catch (e) {
            console.error("An error occurred while stopping the previously granted floor stream", e);
            Sentry.captureException(e);
        }
    }
    givenFloorSpaceStore.set(undefined);
}

function reportError(e: unknown): void {
    console.error(e);
    Sentry.captureException(e);
}
