import { get } from "svelte/store";
import { LL } from "../../../../i18n/i18n-svelte";
import { analyticsClient } from "../../../Administration/AnalyticsClient";
import { isSpeakerStore } from "../../../Stores/MediaStore";
import { givenFloorSpaceStore } from "../../../Stores/MegaphoneStore";
import { notificationPlayingStore } from "../../../Stores/NotificationStore";
import { requestedHandRaiseState } from "../../../Stores/RaiseHandStore";

/** Raise or lower the local user's hand in a space. */
export function toggleHand(spaceName: string): void {
    analyticsClient.trackAdminEvent("meeting.hand.toggled", {
        raised: !get(requestedHandRaiseState).has(spaceName),
    });
    requestedHandRaiseState.toggle(spaceName);
}

/** On stage: hand the floor back yourself. */
export function giveBackFloor(): void {
    const space = get(givenFloorSpaceStore);
    if (!space) {
        return;
    }
    analyticsClient.trackAdminEvent("meeting.floor.given_back");
    space.stopStreaming();
    isSpeakerStore.set(false);
    givenFloorSpaceStore.set(undefined);
    notificationPlayingStore.playNotification(get(LL).notification.floorGivenBack(), "microphone-off.png");
}
