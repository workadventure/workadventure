import { get, type Readable } from "svelte/store";
import { LL } from "../../../../i18n/i18n-svelte";
import { analyticsClient } from "../../../Administration/AnalyticsClient";
import { localUserStore } from "../../../Connection/LocalUserStore";
import type { GameScene } from "../../../Phaser/Game/GameScene";
import { notificationPlayingStore } from "../../../Stores/NotificationStore";
import { recordingStore } from "../../../Stores/RecordingStore";
import { createRecordingMenuStateStore, type RecordingMenuState, type RecordingSpaceRow } from "./RecordingMenuUtils";

/** What can be recorded, or is being recorded, around the local user in a scene. */
export function createSceneRecordingMenuStateStore(scene: GameScene): Readable<RecordingMenuState> {
    const roomButtonState = scene.room.recording?.buttonState;
    const isUserLoggedIn = localUserStore.isLogged();
    return createRecordingMenuStateStore(scene.spaceRegistry, {
        canStartRecording: isUserLoggedIn && roomButtonState === "enabled",
        isUserLoggedIn,
        roomButtonState,
    });
}

/** Start or stop the recording of a space. Resolves to false when it failed (the app then shows a notification). */
export async function applyRecordingAction(row: RecordingSpaceRow): Promise<boolean> {
    if (!row.action) {
        return true;
    }

    recordingStore.setRequestState(row.spaceName, row.action === "start" ? "starting" : "stopping");

    try {
        if (row.action === "start") {
            await row.space.state.startRecording();
            analyticsClient.trackAdminEvent("recording.started");
        } else {
            await row.space.state.stopRecording();
            analyticsClient.trackAdminEvent("recording.stopped");
        }
        return true;
    } catch (error) {
        recordingStore.clearRequestState(row.spaceName);
        console.error(`Failed to ${row.action} recording`, error);
        notificationPlayingStore.playNotification(
            row.action === "start"
                ? get(LL).recording.notification.startFailedNotification()
                : get(LL).recording.notification.stopFailedNotification(),
        );
        return false;
    }
}
