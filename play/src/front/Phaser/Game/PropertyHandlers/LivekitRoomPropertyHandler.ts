import * as Sentry from "@sentry/svelte";
import type { LivekitRoomPropertyData } from "@workadventure/map-editor";
import { FilterType } from "@workadventure/messages";
import { Jitsi } from "@workadventure/shared-utils";
import { AbortError } from "@workadventure/shared-utils/src/Abort/AbortError";
import type { Unsubscriber } from "svelte/store";
import { get } from "svelte/store";
import { analyticsClient } from "../../../Administration/AnalyticsClient";
import { moderatedMeetingSpacesStore } from "../../../Stores/GameStore";
import { inLivekitStore, requestedCameraState, requestedMicrophoneState } from "../../../Stores/MediaStore";
import { meetingRaiseHandStore } from "../../../Stores/RaiseHandZoneSettingsStore";
import type { GameScene } from "../GameScene";
import type { AreaContext, AreaPropertyHandler } from "./AreaPropertyHandler";

/** The player is in the meeting of the area while they are in it. */
export class LivekitRoomPropertyHandler implements AreaPropertyHandler<LivekitRoomPropertyData> {
    private isMicrophoneActiveBeforeRoom = false;
    private isVideoActiveBeforeRoom = false;
    private requestedMicrophoneStateSubscription: Unsubscriber | undefined;
    private requestedCameraStateSubscription: Unsubscriber | undefined;

    constructor(private readonly scene: GameScene) {}

    public onEnter(property: LivekitRoomPropertyData, context: AreaContext, abortSignal: AbortSignal): void {
        this.join(property, abortSignal).catch(reportUnlessAborted);
    }

    public onLeave(property: LivekitRoomPropertyData): void {
        this.leave(property).catch((e) => {
            console.error(e);
            Sentry.captureException(e);
        });
    }

    public onUpdate(
        oldProperty: LivekitRoomPropertyData,
        property: LivekitRoomPropertyData,
        context: AreaContext,
        abortSignal: AbortSignal,
    ): void {
        this.leave(oldProperty)
            .then(() => this.join(property, abortSignal))
            .catch(reportUnlessAborted);
    }

    public leaveAll(): void {
        this.requestedMicrophoneStateSubscription?.();
        this.requestedMicrophoneStateSubscription = undefined;
        this.requestedCameraStateSubscription?.();
        this.requestedCameraStateSubscription = undefined;
    }

    private async join(property: LivekitRoomPropertyData, abortSignal: AbortSignal): Promise<void> {
        inLivekitStore.set(true);
        // Attendees of a meeting room may raise their hand, unless the map builder turned the option off.
        // Maps built before the option existed have no such key, hence the `?? true`.
        meetingRaiseHandStore.set(property.livekitRoomConfig?.raiseHandEnabled ?? true);

        const roomID = property.roomName.trim().length === 0 ? property.id : property.roomName;

        const roomName = Jitsi.slugifyJitsiRoomName(roomID, this.scene.roomUrl).trim();

        const adminTag = property.livekitRoomAdminTag;
        if (adminTag && this.scene.connection?.hasTag(adminTag)) {
            moderatedMeetingSpacesStore.update((spaces) => new Set(spaces).add(roomName));
        }

        const livekitRoomConfig = property.livekitRoomConfig ?? {
            startWithAudioMuted: false,
            startWithVideoMuted: false,
        };

        if (livekitRoomConfig.startWithAudioMuted && get(requestedMicrophoneState)) {
            this.isMicrophoneActiveBeforeRoom = true;
            requestedMicrophoneState.disableMicrophone();
            let numberOfCalls = 0;
            this.requestedMicrophoneStateSubscription = requestedMicrophoneState.subscribe(() => {
                numberOfCalls++;
                if (numberOfCalls <= 1) return;
                // we change the values so that if the microphone or camera state changes, we retain those values when leaving the area
                this.isMicrophoneActiveBeforeRoom = false;
                this.isVideoActiveBeforeRoom = false;
                this.requestedMicrophoneStateSubscription?.();
            });
        }

        if (livekitRoomConfig.startWithVideoMuted && get(requestedCameraState)) {
            this.isVideoActiveBeforeRoom = true;
            requestedCameraState.disableWebcam();
            let numberOfCalls = 0;
            this.requestedCameraStateSubscription = requestedCameraState.subscribe(() => {
                numberOfCalls++;
                if (numberOfCalls <= 1) return;
                // we change the values so that if the microphone or camera state changes, we retain those values when leaving the area
                this.isVideoActiveBeforeRoom = false;
                this.isMicrophoneActiveBeforeRoom = false;
                this.requestedCameraStateSubscription?.();
            });
        }

        await this.scene.proximityChatRoomManager.joinSpace(
            roomName,
            property.roomName,
            ["cameraState", "microphoneState", "screenSharingState"],
            true,
            FilterType.ALL_USERS,
            property.livekitRoomConfig?.disableChat ?? false,
            abortSignal,
            "meeting",
        );

        analyticsClient.trackAdminEvent("meeting.area_entered", { roomId: this.scene.roomUrl });
    }

    private async leave(property: LivekitRoomPropertyData): Promise<void> {
        const roomID = property.roomName.trim().length === 0 ? property.id : property.roomName;
        const roomName = Jitsi.slugifyJitsiRoomName(roomID, this.scene.roomUrl, false);

        moderatedMeetingSpacesStore.update((spaces) => {
            const remaining = new Set(spaces);
            remaining.delete(roomName.trim());
            return remaining;
        });

        await this.scene.proximityChatRoomManager.leaveSpace(roomName, true);

        this.requestedMicrophoneStateSubscription?.();
        this.requestedCameraStateSubscription?.();

        if (this.isMicrophoneActiveBeforeRoom) {
            requestedMicrophoneState.enableMicrophone();
        }
        if (this.isVideoActiveBeforeRoom) {
            requestedCameraState.enableWebcam();
        }

        this.isVideoActiveBeforeRoom = false;
        this.isMicrophoneActiveBeforeRoom = false;
        inLivekitStore.set(false);
        meetingRaiseHandStore.set(false);
    }
}

function reportUnlessAborted(e: unknown): void {
    if (e instanceof AbortError) {
        return;
    }
    console.error(e);
    Sentry.captureException(e);
}
