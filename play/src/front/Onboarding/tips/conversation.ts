import { derived, get, readable } from "svelte/store";
import type { Readable } from "svelte/store";
import { LL } from "../../../i18n/i18n-svelte";
// First: the stores import each other, and another one first would be read before it is initialized.
import { mediaSettingsOpenStore, openedMenuStore } from "../../Stores/MenuStore";
import {
    backgroundProcessingEnabledStore,
    backgroundProcessingSupportedStore,
} from "../../Stores/BackgroundTransformStore";
import { currentPlayerGroupIdStore } from "../../Stores/CurrentPlayerGroupStore";
import { gameSceneStore } from "../../Stores/GameSceneStore";
import { inLivekitStore, isListenerStore, isSpeakerStore, requestedCameraState } from "../../Stores/MediaStore";
import { requestedMegaphoneStore } from "../../Stores/MegaphoneStore";
import { videoStreamElementsStore } from "../../Stores/PeerStore";
import { isHandRaisedStore } from "../../Stores/RaiseHandStore";
import { requestedScreenSharingState } from "../../Stores/ScreenSharingStore";
import type { BuiltinOnboardingItem } from "../onboardingRules";
import { shortcutKeys } from "../shortcutKeys";

/** Tips about what a conversation offers. Each starts on its button, which only shows in a conversation. */

/** On stage (the floor given included), a tip distracts. In a screen share, everyone sees it. */
const offStage = derived([isSpeakerStore, requestedMegaphoneStore], ([speaker, megaphone]) => !speaker && !megaphone);

export const notPresenting = derived([offStage, requestedScreenSharingState], ([off, sharing]) => off && !sharing);

/** With a menu open, a click a tour asks for could close it. On a small screen, the buttons are in the profile menu. */
const noMenu = derived(
    [openedMenuStore, mediaSettingsOpenStore],
    ([menu, mediaSettings]) => menu === undefined && !mediaSettings,
);

const calm = derived([notPresenting, noMenu], ([free, closed]) => free && closed);

/** The people the user sees in the conversation, the user included. */
const people = derived(videoStreamElementsStore, (others) => others.length + 1);

function calmAnd(condition: Readable<boolean>): Readable<boolean> {
    return derived([calm, condition], ([isCalm, met]) => isCalm && met);
}

/** With few people around, nobody needs to raise their hand. In an audience, the user only sees who is on stage. */
const handUseful = derived(
    [people, isListenerStore, isHandRaisedStore],
    ([count, listener, raised]) => (count >= 4 || listener) && !raised,
);

// Rather than a `doneWhen`: the Help menu also starts this tip for someone who already has a background.
const backgroundUseful = derived(
    [requestedCameraState, isListenerStore, backgroundProcessingEnabledStore, backgroundProcessingSupportedStore],
    ([camera, listener, enabled, isSupported]) => camera && !listener && !enabled && isSupported,
);

const inBubbleOrMeetingRoom = derived(
    [currentPlayerGroupIdStore, inLivekitStore],
    ([groupId, inLivekit]) => groupId !== undefined || inLivekit,
);

const userListEnabled = derived(gameSceneStore, (scene) => scene?.room.isChatOnlineListEnabled ?? false);

export const annotateTip: BuiltinOnboardingItem = {
    id: "wa.conversation.annotate",
    kind: "tour",
    title: () => get(LL).onboarding.conversation.annotate.title(),
    // On an enlarged share: the user's own, or one whose presenter lets the others draw.
    when: { minDaysSinceFirstVisit: 15, onAnchor: "conversation.annotate" },
    // While sharing too: whoever shares their screen is the first to draw on it.
    startWhen: derived([offStage, noMenu], ([off, closed]) => off && closed),
    skipIfUsed: ["meeting.annotation.started"],
    steps: [
        {
            type: "popover",
            anchor: "conversation.annotate",
            side: "top",
            title: () => get(LL).onboarding.conversation.annotate.title(),
            text: () => get(LL).onboarding.conversation.annotate.text(),
        },
    ],
};

/**
 * On the pencil of the desktop app's meeting bar, which shows while the user shares their screen. It renders in the
 * bar's own window, outside the app. The pencil is greyed while a window is shared: the text says so, and a click on
 * it then does not end the tip.
 */
export const desktopAnnotateTip: BuiltinOnboardingItem = {
    id: "wa.conversation.desktopAnnotate",
    kind: "tour",
    title: () => get(LL).onboarding.conversation.desktopAnnotate.title(),
    // Only the desktop app has the bar: a browser does not list it in the Help menu.
    // Read on subscribe: this module also loads where there is no window (tests).
    audience: { allowed: readable(false, (set) => set(window.WAD?.desktop !== undefined)) },
    when: { minDaysSinceFirstVisit: 2, onAnchor: "meetingBar.annotate" },
    // Always while sharing: the bar only shows then, and the shared screen does not capture it.
    startWhen: offStage,
    skipIfUsed: ["meeting.annotation.started"],
    steps: [
        {
            type: "popover",
            anchor: "meetingBar.annotate",
            side: "top",
            title: () => get(LL).onboarding.conversation.desktopAnnotate.title(),
            text: () =>
                get(LL).onboarding.conversation.desktopAnnotate.text({
                    switchShare: get(LL).desktop.meetingBar.switchSharedScreen(),
                }),
        },
    ],
};

export const recordingTip: BuiltinOnboardingItem = {
    id: "wa.conversation.recording",
    kind: "tour",
    title: () => get(LL).onboarding.conversation.recording.title(),
    when: { minDaysSinceFirstVisit: 16, onAnchor: "actionBar.recording" },
    startWhen: calmAnd(derived(people, (count) => count >= 3)),
    skipIfUsed: ["recording.started"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.recording",
            title: () => get(LL).onboarding.conversation.recording.title(),
            text: () => get(LL).onboarding.conversation.recording.text(),
            video: "./static/Videos/Record.mp4",
        },
    ],
};

export const raiseHandTip: BuiltinOnboardingItem = {
    id: "wa.conversation.raiseHand",
    kind: "tour",
    title: () => get(LL).onboarding.conversation.raiseHand.title(),
    when: { minDaysSinceFirstVisit: 20, onAnchor: "actionBar.raiseHand" },
    startWhen: calmAnd(handUseful),
    skipIfUsed: ["meeting.hand.toggled"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.raiseHand",
            title: () => get(LL).onboarding.conversation.raiseHand.title(),
            text: () => {
                const ll = get(LL).onboarding.conversation.raiseHand;
                return get(isListenerStore) ? ll.audience() : ll.text();
            },
        },
    ],
};

export const backgroundTip: BuiltinOnboardingItem = {
    id: "wa.conversation.background",
    kind: "tour",
    title: () => get(LL).onboarding.conversation.background.title(),
    when: { minDaysSinceFirstVisit: 5, onAnchor: "actionBar.mediaSettings" },
    startWhen: calmAnd(backgroundUseful),
    skipIfUsed: ["settings.background.opened"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.mediaSettings",
            advance: "click",
            title: () => get(LL).onboarding.conversation.background.title(),
            text: () => get(LL).onboarding.conversation.background.open(),
        },
        {
            type: "popover",
            anchor: "mediaSettings.background",
            side: "right",
            title: () => get(LL).onboarding.conversation.background.title(),
            text: () =>
                get(LL).onboarding.conversation.background.text({
                    background: get(LL).actionbar.background.cameraBackground(),
                }),
        },
    ],
};

export const inviteTip: BuiltinOnboardingItem = {
    id: "wa.conversation.invite",
    kind: "tour",
    title: () => get(LL).onboarding.conversation.invite.title(),
    // The entry opens the user list.
    audience: { allowed: userListEnabled },
    when: { minDaysSinceFirstVisit: 12, onAnchor: "actionBar.participants" },
    startWhen: calmAnd(inBubbleOrMeetingRoom),
    // An invitation sent from anywhere counts as a use of that entry.
    skipIfUsed: ["participantMenu.invite"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.participants",
            advance: "click",
            title: () => get(LL).onboarding.conversation.invite.title(),
            text: () => get(LL).onboarding.conversation.invite.open(),
        },
        {
            type: "popover",
            anchor: "participantMenu.invite",
            side: "left",
            title: () => get(LL).onboarding.conversation.invite.title(),
            text: () =>
                get(LL).onboarding.conversation.invite.text({
                    invite: get(LL).actionbar.participantInviteUser(),
                }),
        },
    ],
};

export const followTip: BuiltinOnboardingItem = {
    id: "wa.conversation.follow",
    kind: "tour",
    title: () => get(LL).onboarding.conversation.follow.title(),
    when: { minDaysSinceFirstVisit: 24, onAnchor: "actionBar.follow" },
    startWhen: calm,
    skipIfUsed: ["user.follow_requested"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.follow",
            title: () => get(LL).onboarding.conversation.follow.title(),
            text: () => {
                const ll = get(LL).onboarding.conversation.follow;
                const keys = shortcutKeys("follow");
                return keys ? ll.text({ keys }) : ll.textWithoutKey();
            },
            video: "./static/Videos/Follow.mp4",
        },
    ],
};

export const lockBubbleTip: BuiltinOnboardingItem = {
    id: "wa.conversation.lockBubble",
    kind: "tour",
    title: () => get(LL).onboarding.lockBubble.title(),
    // The lock button only shows in a bubble: the tip starts there, for someone who has not used it yet.
    when: { minDaysSinceFirstVisit: 1, onAnchor: "actionBar.lockBubble" },
    startWhen: notPresenting,
    steps: [
        {
            type: "popover",
            anchor: "actionBar.lockBubble",
            skipIfUsed: "actionBar.lockBubble",
            title: () => get(LL).onboarding.lockBubble.title(),
            text: () => get(LL).onboarding.lockBubble.description(),
            video: "./static/Videos/LockBubble.mp4",
        },
    ],
};

export const resizeTip: BuiltinOnboardingItem = {
    id: "wa.conversation.resize",
    kind: "tour",
    title: () => get(LL).onboarding.conversation.resize.title(),
    // The handle only shows in a conversation, while the user stands still.
    when: { minDaysSinceFirstVisit: 1, onAnchor: "conversation.resizeHandle" },
    startWhen: calm,
    skipIfUsed: ["meeting.camera_layout_resized"],
    steps: [
        {
            type: "popover",
            anchor: "conversation.resizeHandle",
            side: "bottom",
            title: () => get(LL).onboarding.conversation.resize.title(),
            text: () => get(LL).onboarding.conversation.resize.text(),
        },
    ],
};

export const screenShareTip: BuiltinOnboardingItem = {
    id: "wa.conversation.screenShare",
    kind: "tour",
    title: () => get(LL).onboarding.screenSharing.title(),
    // Most people find this one by themselves: whoever shared their screen before day 3 never sees it.
    when: { minDaysSinceFirstVisit: 3, onAnchor: "actionBar.screenShare" },
    steps: [
        {
            type: "popover",
            anchor: "actionBar.screenShare",
            skipIfUsed: "actionBar.screenShare",
            title: () => get(LL).onboarding.screenSharing.title(),
            text: () => get(LL).onboarding.screenSharing.description(),
            video: "./static/images/screensharing.mp4",
        },
    ],
};

export const pictureInPictureTip: BuiltinOnboardingItem = {
    id: "wa.conversation.pictureInPicture",
    kind: "tour",
    title: () => get(LL).onboarding.pictureInPicture.title(),
    when: { minDaysSinceFirstVisit: 3, onAnchor: "actionBar.pictureInPicture" },
    startWhen: notPresenting,
    steps: [
        {
            type: "popover",
            anchor: "actionBar.pictureInPicture",
            skipIfUsed: "actionBar.pictureInPicture",
            title: () => get(LL).onboarding.pictureInPicture.title(),
            text: () => get(LL).onboarding.pictureInPicture.description(),
            video: "./static/Videos/PictureInPicture.mp4",
        },
    ],
};
