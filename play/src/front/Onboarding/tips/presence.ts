import { derived, get } from "svelte/store";
import { AvailabilityStatus } from "@workadventure/messages";
import { LL } from "../../../i18n/i18n-svelte";
import { currentPlayerGroupIdStore } from "../../Stores/CurrentPlayerGroupStore";
import { gameSceneStore } from "../../Stores/GameSceneStore";
import { availabilityStatusStore } from "../../Stores/MediaStore";
import { activeSecondaryZoneActionBarStore, openedMenuStore } from "../../Stores/MenuStore";
import type { BuiltinOnboardingItem } from "../onboardingRules";

/** Tips about showing one's status, mood and look. None of them starts while the user is busy with something else. */

/**
 * Online and in no bubble. The status covers the rest: a meeting, a podium, a silent zone, a status the user chose, and
 * someone idle or in another window. A bubble has no status of its own.
 */
export const free = derived(
    [availabilityStatusStore, currentPlayerGroupIdStore],
    ([status, groupId]) => status === AvailabilityStatus.ONLINE && groupId === undefined,
);

/** For the tours of the profile menu: with the menu already open, the click their first step asks for would close it. */
export const freeProfileMenuClosed = derived(
    [free, openedMenuStore],
    ([isFree, menu]) => isFree && menu !== "profileMenu",
);

export const statusTip: BuiltinOnboardingItem = {
    id: "wa.presence.status",
    kind: "tour",
    title: () => get(LL).onboarding.presence.status.title(),
    when: { minDaysSinceFirstVisit: 2 },
    startWhen: freeProfileMenuClosed,
    skipIfUsed: ["status.chosen"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.profileMenu",
            advance: "click",
            title: () => get(LL).onboarding.presence.status.title(),
            text: () => get(LL).onboarding.presence.status.open(),
        },
        {
            type: "popover",
            anchor: "profileMenu.doNotDisturb",
            side: "left",
            title: () => get(LL).onboarding.presence.status.title(),
            text: () =>
                get(LL).onboarding.presence.status.text({
                    doNotDisturb: get(LL).actionbar.status.DO_NOT_DISTURB(),
                }),
        },
    ],
};

const sayEnabled = derived(gameSceneStore, (scene) => scene?.room.isSayEnabled ?? false);

/** For the tours of the emoji menu: with the menu already open, the click their first step asks for would close it. */
const freeEmojiMenuClosed = derived(
    [free, activeSecondaryZoneActionBarStore],
    ([isFree, menu]) => isFree && menu !== "emote",
);

export const sayThinkTip: BuiltinOnboardingItem = {
    id: "wa.presence.sayThink",
    kind: "tour",
    title: () => get(LL).onboarding.presence.sayThink.title(),
    // The steps are about the keys too.
    audience: { allowed: sayEnabled, touch: false },
    when: { minDaysSinceFirstVisit: 15 },
    startWhen: freeEmojiMenuClosed,
    // Someone who thinks out loud knows the rest.
    skipIfUsed: ["bubble.think.opened"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.emoji",
            advance: "click",
            title: () => get(LL).onboarding.presence.sayThink.title(),
            text: () => get(LL).onboarding.presence.sayThink.open(),
        },
        {
            type: "popover",
            anchor: "emojiMenu.say",
            skipIfUsed: "bubble.say.opened",
            title: () => get(LL).onboarding.presence.sayThink.say.title(),
            text: () =>
                get(LL).onboarding.presence.sayThink.say.text({
                    say: get(LL).say.type.say(),
                    enter: get(LL).menu.shortcuts.keyNames.enter(),
                }),
            image: "./static/images/say-bubble.png",
        },
        {
            type: "popover",
            anchor: "emojiMenu.think",
            title: () => get(LL).onboarding.presence.sayThink.think.title(),
            text: () =>
                get(LL).onboarding.presence.sayThink.think.text({
                    think: get(LL).say.type.think(),
                    // Ctrl on a Mac too.
                    ctrl: "Ctrl",
                    enter: get(LL).menu.shortcuts.keyNames.enter(),
                }),
            image: "./static/images/think-bubble.png",
        },
    ],
};

export const emotesTip: BuiltinOnboardingItem = {
    id: "wa.presence.emotes",
    kind: "tour",
    title: () => get(LL).onboarding.presence.emotes.title(),
    // The second step is about the keys too.
    audience: { touch: false },
    when: { minDaysSinceFirstVisit: 10 },
    startWhen: freeEmojiMenuClosed,
    // Someone who chose their emotes knows the rest.
    skipIfUsed: ["emote.edit_opened"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.emoji",
            advance: "click",
            title: () => get(LL).onboarding.presence.emotes.title(),
            text: () => get(LL).onboarding.presence.emotes.open(),
        },
        {
            type: "popover",
            anchor: "emojiMenu.firstEmote",
            skipIfUsed: "emote.launched",
            title: () => get(LL).onboarding.presence.emotes.title(),
            text: () => get(LL).onboarding.presence.emotes.pick({ first: "1", last: "6" }),
        },
        {
            type: "popover",
            anchor: "emojiMenu.edit",
            title: () => get(LL).onboarding.presence.emotes.title(),
            text: () => get(LL).onboarding.presence.emotes.edit({ edit: get(LL).actionbar.edit() }),
        },
    ],
};

export const companionTip: BuiltinOnboardingItem = {
    id: "wa.presence.companion",
    kind: "tour",
    title: () => get(LL).onboarding.presence.companion.title(),
    when: { minDaysSinceFirstVisit: 21 },
    startWhen: freeProfileMenuClosed,
    skipIfUsed: ["profile.companion_edit_opened"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.profileMenu",
            advance: "click",
            title: () => get(LL).onboarding.presence.companion.title(),
            text: () => get(LL).onboarding.presence.companion.open(),
        },
        {
            type: "popover",
            anchor: "profileMenu.companion",
            side: "left",
            title: () => get(LL).onboarding.presence.companion.title(),
            text: () => get(LL).onboarding.presence.companion.text({ companion: get(LL).actionbar.companion() }),
        },
    ],
};

export const wokaTip: BuiltinOnboardingItem = {
    id: "wa.presence.woka",
    kind: "tour",
    title: () => get(LL).onboarding.presence.woka.title(),
    when: { minDaysSinceFirstVisit: 30 },
    startWhen: freeProfileMenuClosed,
    skipIfUsed: ["profile.woka_edit_opened"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.profileMenu",
            advance: "click",
            title: () => get(LL).onboarding.presence.woka.title(),
            text: () => get(LL).onboarding.presence.woka.open(),
        },
        {
            type: "popover",
            anchor: "profileMenu.woka",
            side: "left",
            title: () => get(LL).onboarding.presence.woka.title(),
            text: () => get(LL).onboarding.presence.woka.text({ woka: get(LL).actionbar.woka() }),
        },
    ],
};
