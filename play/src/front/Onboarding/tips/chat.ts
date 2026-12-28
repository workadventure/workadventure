import { derived, get } from "svelte/store";
import { LL } from "../../../i18n/i18n-svelte";
// First: the stores import each other, and another one first would be read before it is initialized.
import { userIsConnected } from "../../Stores/MenuStore";
import { isMatrixChatEnabledStore } from "../../Stores/ChatStore";
import { roomSidePanelStore } from "../../Chat/Stores/RoomSidePanelStore";
import { selectedRoomStore } from "../../Chat/Stores/SelectRoomStore";
import type { BuiltinOnboardingItem, UsedKey } from "../onboardingRules";
import { notPresenting } from "./conversation";
import { free } from "./presence";

/**
 * Tips about the chat. Each starts on its button, which only shows while the chat is open. Except the one about the
 * "+" next to the message field, also in the chat of a bubble, they need the Matrix chat, so a signed-in user.
 */

const matrixChat = derived([isMatrixChatEnabledStore, userIsConnected], ([enabled, signedIn]) => enabled && signedIn);

/** For a tip whose first click opens the side panel of a discussion: with the panel open, that click would close it. */
const freeWithPanelClosed = derived([free, roomSidePanelStore], ([isFree, panel]) => isFree && !panel.isOpen);

const DOCS_PHONE_CHAT = "https://docs.workadventu.re/user/phone-chat";

export const addTip: BuiltinOnboardingItem = {
    id: "wa.chat.add",
    kind: "tour",
    title: () => get(LL).onboarding.chat.add.title(),
    // The "+" of a discussion the user can write in.
    when: { minDaysSinceFirstVisit: 3, onAnchor: "chat.add" },
    startWhen: notPresenting,
    // A click in the panel: an entry used. Not the "+" itself, which step 1 asks for.
    skipIfUsed: ["chat.addPanel"],
    steps: [
        {
            type: "popover",
            anchor: "chat.add",
            side: "top",
            advance: "click",
            title: () => get(LL).onboarding.chat.add.title(),
            text: () => get(LL).onboarding.chat.add.open(),
        },
        {
            type: "popover",
            anchor: "chat.addPanel",
            side: "right",
            title: () => get(LL).onboarding.chat.add.title(),
            text: () => {
                const ll = get(LL).onboarding.chat.add;
                // The chat of a bubble can also collect the group's questions.
                return get(selectedRoomStore)?.id.startsWith("proximity:") ? ll.bubble() : ll.text();
            },
        },
    ],
};

export const invitationTip: BuiltinOnboardingItem = {
    id: "wa.chat.invitation",
    kind: "tour",
    title: () => get(LL).onboarding.chat.invitation.title(),
    audience: { allowed: matrixChat },
    // Someone wrote to the user, who sees an invitation instead of a message: from day 0, it is the occasion.
    when: { onAnchor: "chat.invitation" },
    startWhen: notPresenting,
    // Accepted or declined: both buttons are in the invitation.
    skipIfUsed: ["chat.invitation"],
    steps: [
        {
            type: "popover",
            anchor: "chat.invitation",
            side: "right",
            title: () => get(LL).onboarding.chat.invitation.title(),
            text: () => get(LL).onboarding.chat.invitation.text({ accept: get(LL).chat.accept() }),
        },
    ],
};

/**
 * A conversation with one person, from either "Send a message" button. Each one's click ends its tip, and any
 * conversation opened, from there or from elsewhere (see `openDirectChatRoom()`), skips both.
 */
const directMessageUsed: UsedKey[] = ["userList.message", "wokaMenu.message"];

export const directMessageTip: BuiltinOnboardingItem = {
    id: "wa.chat.directMessage",
    kind: "tour",
    title: () => get(LL).onboarding.chat.directMessage.title(),
    audience: { allowed: matrixChat },
    when: { minDaysSinceFirstVisit: 5, onAnchor: "userList.message" },
    startWhen: free,
    skipIfUsed: directMessageUsed,
    steps: [
        {
            type: "popover",
            anchor: "userList.message",
            side: "right",
            title: () => get(LL).onboarding.chat.directMessage.title(),
            text: () => get(LL).onboarding.chat.directMessage.userList(),
        },
    ],
};

export const wokaMessageTip: BuiltinOnboardingItem = {
    id: "wa.chat.wokaMessage",
    kind: "tour",
    title: () => get(LL).onboarding.chat.directMessage.title(),
    audience: { allowed: matrixChat },
    // The menu of someone's Woka, open on a click on them.
    when: { minDaysSinceFirstVisit: 5, onAnchor: "wokaMenu.message" },
    startWhen: free,
    skipIfUsed: directMessageUsed,
    steps: [
        {
            type: "popover",
            // Beside the menu rather than above the button: above, it hides whose menu it is.
            anchor: "wokaMenu.message",
            side: "left",
            title: () => get(LL).onboarding.chat.directMessage.title(),
            text: () =>
                get(LL).onboarding.chat.directMessage.wokaMenu({ sendMessage: get(LL).chat.userList.sendMessage() }),
        },
    ],
};

export const createRoomTip: BuiltinOnboardingItem = {
    id: "wa.chat.createRoom",
    kind: "tour",
    title: () => get(LL).onboarding.chat.createRoom.title(),
    audience: { allowed: matrixChat },
    when: { minDaysSinceFirstVisit: 9, onAnchor: "chat.roomsMenu" },
    startWhen: free,
    skipIfUsed: ["chat.createRoom", "chat.createFolder"],
    steps: [
        {
            type: "popover",
            anchor: "chat.roomsMenu",
            side: "right",
            advance: "click",
            title: () => get(LL).onboarding.chat.createRoom.title(),
            text: () => get(LL).onboarding.chat.createRoom.open(),
        },
        {
            // Both entries: a click on one closes the menu, so a step after it would go back to the first one.
            type: "popover",
            anchor: "chat.createRoom",
            side: "right",
            title: () => get(LL).onboarding.chat.createRoom.title(),
            text: () =>
                get(LL).onboarding.chat.createRoom.text({
                    createRoom: get(LL).chat.createRoom.rootTitle(),
                    createFolder: get(LL).chat.createFolder.title(),
                }),
        },
    ],
};

export const muteTip: BuiltinOnboardingItem = {
    id: "wa.chat.mute",
    kind: "tour",
    title: () => get(LL).onboarding.chat.mute.title(),
    audience: { allowed: matrixChat },
    // The chat button, while the chat is closed on a discussion that notified 5 times within a minute and still
    // notifies: each notification selects its discussion, so the button opens that one.
    when: { minDaysSinceFirstVisit: 4, onAnchor: "actionBar.noisyChat" },
    startWhen: freeWithPanelClosed,
    // Also marked by Mute in the menu of the discussion, in the list.
    skipIfUsed: ["chat.mute"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.noisyChat",
            side: "bottom",
            advance: "click",
            title: () => get(LL).onboarding.chat.mute.title(),
            text: () => get(LL).onboarding.chat.mute.open(),
        },
        {
            type: "popover",
            anchor: "chat.noisyRoom",
            side: "left",
            advance: "click",
            title: () => get(LL).onboarding.chat.mute.title(),
            text: () => get(LL).onboarding.chat.mute.panel(),
        },
        {
            type: "popover",
            anchor: "chat.mute",
            side: "left",
            title: () => get(LL).onboarding.chat.mute.title(),
            text: () => get(LL).onboarding.chat.mute.text({ mute: get(LL).chat.roomMenu.muteRoom() }),
        },
    ],
};

export const inviteMembersTip: BuiltinOnboardingItem = {
    id: "wa.chat.inviteMembers",
    kind: "tour",
    title: () => get(LL).onboarding.chat.inviteMembers.title(),
    audience: { allowed: matrixChat },
    // The side panel button of a group discussion with 2 members or fewer, that the user can invite to.
    when: { minDaysSinceFirstVisit: 15, onAnchor: "chat.roomPanel" },
    startWhen: freeWithPanelClosed,
    // Also marked by invitations sent from the participants of the side panel.
    skipIfUsed: ["chat.invite"],
    steps: [
        {
            type: "popover",
            anchor: "chat.roomPanel",
            side: "left",
            advance: "click",
            title: () => get(LL).onboarding.chat.inviteMembers.title(),
            text: () => get(LL).onboarding.chat.inviteMembers.open(),
        },
        {
            type: "popover",
            anchor: "chat.invite",
            side: "left",
            title: () => get(LL).onboarding.chat.inviteMembers.title(),
            text: () =>
                get(LL).onboarding.chat.inviteMembers.text({
                    invite: get(LL).chat.manageRoomUsers.buttons.invite(),
                }),
        },
    ],
};

export const phoneTip: BuiltinOnboardingItem = {
    id: "wa.chat.phone",
    kind: "tour",
    title: () => get(LL).onboarding.chat.phone.title(),
    // On a touch screen, the user may already be on their phone.
    audience: { allowed: matrixChat, touch: false },
    when: { minDaysSinceFirstVisit: 20, onAnchor: "chat.settings" },
    startWhen: free,
    // Nothing tells that the user signed in on their phone: it shows once.
    steps: [
        {
            type: "popover",
            anchor: "chat.settings",
            side: "bottom",
            advance: "click",
            title: () => get(LL).onboarding.chat.phone.title(),
            text: () => get(LL).onboarding.chat.phone.open(),
        },
        {
            // A closed section: the address is in it.
            type: "popover",
            anchor: "chat.advanced",
            side: "right",
            advance: "click",
            title: () => get(LL).onboarding.chat.phone.title(),
            text: () =>
                get(LL).onboarding.chat.phone.advanced({ advanced: get(LL).chat.matrixSettings.advancedSection() }),
        },
        {
            type: "popover",
            anchor: "chat.server",
            side: "right",
            title: () => get(LL).onboarding.chat.phone.title(),
            text: () => get(LL).onboarding.chat.phone.text({ url: DOCS_PHONE_CHAT }),
        },
    ],
};
