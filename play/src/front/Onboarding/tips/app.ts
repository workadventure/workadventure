import { get, readable } from "svelte/store";
import { AvailabilityStatus } from "@workadventure/messages";
import { LL } from "../../../i18n/i18n-svelte";
import { localUserStore } from "../../Connection/LocalUserStore";
import { Room } from "../../Connection/Room";
import { currentRoomStore } from "../../Stores/CurrentRoomStore";
import { focusStore } from "../../Stores/FocusStore";
import { heldMediaStore } from "../../Stores/HeldMediaStore";
import { browserNotificationStore } from "../../Stores/BrowserNotificationStore";
import { matrixUnreadMessagesCountStore } from "../../Chat/Stores/UnreadMessagesCountStore";
import type { BuiltinOnboardingItem } from "../onboardingRules";
import { free, freeProfileMenuClosed } from "./presence";

/** Tips about the settings of the app, each at the moment it helps: coming back from another window, a map's music. */

/** The scheduler looks every minute: a moment lasts two, so that it sees it. */
const MOMENT_MS = 120_000;

let cameraBackAt = 0;
let messagesMissedAt = 0;
let unreadWhenLeft: number | undefined;
let cameraHeldByAwayMode = false;
// Singletons, like the stores they watch: never unsubscribed.
/* eslint-disable svelte/no-ignored-unsubscribe */
heldMediaStore.subscribe((held) => {
    const heldNow = held.camera && held.status === AvailabilityStatus.AWAY;
    if (cameraHeldByAwayMode && !heldNow) {
        cameraBackAt = Date.now();
    }
    cameraHeldByAwayMode = heldNow;
});
focusStore.subscribe((focused) => {
    const unread = get(matrixUnreadMessagesCountStore);
    if (!focused) {
        unreadWhenLeft = unread;
    } else if (unreadWhenLeft !== undefined) {
        if (unread > unreadWhenLeft) {
            messagesMissedAt = Date.now();
        }
        unreadWhenLeft = undefined;
    }
});
/* eslint-enable svelte/no-ignored-unsubscribe */

const justNow = (at: number) => Date.now() - at < MOMENT_MS;

/** The user keeps their camera on in away mode, or the world does for them. */
function keepsCamera(): boolean {
    return localUserStore.getCameraPrivacySettings(
        get(currentRoomStore)?.defaultCameraPrivacySettings ?? Room.DEFAULT_CAMERA_PRIVACY_SETTINGS,
    );
}

/** Counted at each check: the moments are not stores. */
const cameraJustCameBack = readable(false, (set) => {
    set(justNow(cameraBackAt) && !keepsCamera() && get(freeProfileMenuClosed));
});

/** A browser that can notify, and a user who has not blocked it: once blocked, the browser never asks again. */
const messagesJustMissed = readable(false, (set) => {
    set(
        justNow(messagesMissedAt) &&
            typeof Notification !== "undefined" &&
            Notification.permission !== "denied" &&
            get(freeProfileMenuClosed),
    );
});

const allSettings = () => get(LL).onboarding.app.allSettings({ settings: get(LL).actionbar.allSettings() });

export const awayModeTip: BuiltinOnboardingItem = {
    id: "wa.app.awayMode",
    kind: "tour",
    title: () => get(LL).onboarding.app.awayMode.title(),
    when: { minDaysSinceFirstVisit: 1 },
    startWhen: cameraJustCameBack,
    skipIfUsed: ["settings.awayCamera"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.profileMenu",
            advance: "click",
            title: () => get(LL).onboarding.app.awayMode.title(),
            text: () => get(LL).onboarding.app.awayMode.open(),
        },
        { type: "popover", anchor: "profileMenu.settings", side: "left", advance: "click", text: allSettings },
        {
            type: "popover",
            anchor: "settings.awayCamera",
            text: () => get(LL).onboarding.app.awayMode.camera(),
        },
    ],
};

export const notificationsTip: BuiltinOnboardingItem = {
    id: "wa.app.notifications",
    kind: "tour",
    title: () => get(LL).onboarding.app.notifications.title(),
    when: { minDaysSinceFirstVisit: 3 },
    startWhen: messagesJustMissed,
    // The permission granted and the setting on.
    doneWhen: browserNotificationStore,
    steps: [
        {
            type: "popover",
            anchor: "actionBar.profileMenu",
            advance: "click",
            title: () => get(LL).onboarding.app.notifications.title(),
            text: () => get(LL).onboarding.app.notifications.open(),
        },
        { type: "popover", anchor: "profileMenu.settings", side: "left", advance: "click", text: allSettings },
        {
            type: "popover",
            anchor: "settings.notifications",
            text: () => get(LL).onboarding.app.notifications.switch(),
        },
    ],
};

export const blockAmbientTip: BuiltinOnboardingItem = {
    id: "wa.app.blockAmbient",
    kind: "tour",
    title: () => get(LL).onboarding.app.blockAmbient.title(),
    // The volume opens by itself when a map starts playing a sound.
    when: { minDaysSinceFirstVisit: 2, onAnchor: "actionBar.musicVolume" },
    startWhen: free,
    skipIfUsed: ["actionBar.musicVolume"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.musicVolume",
            title: () => get(LL).onboarding.app.blockAmbient.title(),
            text: () =>
                get(LL).onboarding.app.blockAmbient.volume({
                    block: get(LL).menu.settings.blockAudio(),
                    settings: get(LL).actionbar.allSettings(),
                }),
        },
    ],
};
