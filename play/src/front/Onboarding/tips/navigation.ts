import { derived, get, readable } from "svelte/store";
import { LL } from "../../../i18n/i18n-svelte";
// First: the stores import each other, and another one first would be read before it is initialized.
import { inviteUserActivated, openedMenuStore } from "../../Stores/MenuStore";
import { gameSceneStore } from "../../Stores/GameSceneStore";
import { isInsidePersonalAreaStore, personalAreaDataStore } from "../../Stores/PersonalDeskStore";
import type { BuiltinOnboardingItem } from "../onboardingRules";
import { shortcutKeys } from "../shortcutKeys";
import { free } from "./presence";

/** Tips about finding people and places. Like the presence tips, none starts while the user is busy. */

/** For the tours that start with a menu button: with a menu open, the click their first step asks for could close it. */
export const freeNoMenu = derived([free, openedMenuStore], ([isFree, menu]) => isFree && menu === undefined);

/**
 * Explore the room lists only the places and objects marked searchable: with few of them, nobody needs to search.
 * Counted at each check, because the map loads and changes after the scene starts.
 */
const manyPlaces = readable(false, (set) => {
    const map = get(gameSceneStore)?.getGameMapFrontWrapper();
    if (!map) {
        return;
    }
    let count = 0;
    for (const entity of map.getEntitiesManager().getEntities().values()) {
        if (entity.searchable) {
            count++;
        }
    }
    for (const area of map.getAreas()?.values() ?? []) {
        if (area.properties.some((property) => property.type === "areaDescriptionProperties" && property.searchable)) {
            count++;
        }
    }
    set(count >= 5);
});

const hasDesk = derived(personalAreaDataStore, (desk) => desk !== null);

const awayFromDesk = derived([hasDesk, isInsidePersonalAreaStore], ([desk, inside]) => desk && !inside);

export const talkToTip: BuiltinOnboardingItem = {
    id: "wa.navigation.talkTo",
    kind: "tour",
    title: () => get(LL).onboarding.navigation.talkTo.title(),
    // The ⋯ of someone on this map: the user list is open.
    when: { minDaysSinceFirstVisit: 4, onAnchor: "userList.actions" },
    startWhen: free,
    // Teleport, to someone in another room, sends the same event.
    skipIfUsed: ["user.go_to_clicked", "userList.locate"],
    steps: [
        {
            type: "popover",
            anchor: "userList.actions",
            side: "right",
            advance: "click",
            title: () => get(LL).onboarding.navigation.talkTo.title(),
            text: () => get(LL).onboarding.navigation.talkTo.open(),
        },
        {
            type: "popover",
            anchor: "userList.talkTo",
            side: "right",
            title: () => get(LL).onboarding.navigation.talkTo.title(),
            text: () =>
                get(LL).onboarding.navigation.talkTo.text({
                    talkTo: get(LL).chat.userList.TalkTo(),
                    locate: get(LL).chat.userList.follow(),
                }),
        },
    ],
};

export const inviteToJoinTip: BuiltinOnboardingItem = {
    id: "wa.navigation.invite",
    kind: "tour",
    title: () => get(LL).onboarding.navigation.invite.title(),
    // The name of someone on this map: the user list is open.
    when: { minDaysSinceFirstVisit: 7, onAnchor: "userList.user" },
    startWhen: free,
    // Marked by any meeting invitation, from here or from the participants menu of a conversation.
    skipIfUsed: ["participantMenu.invite"],
    steps: [
        {
            // Centers the view on them and opens the menu of their Woka, at once or once the server located them.
            type: "popover",
            anchor: "userList.user",
            side: "right",
            advance: "click",
            title: () => get(LL).onboarding.navigation.invite.title(),
            text: () => get(LL).onboarding.navigation.invite.open(),
        },
        {
            type: "popover",
            // Beside the menu rather than above the button: above, it hides whose menu it is.
            anchor: "wokaMenu.invite",
            side: "left",
            title: () => get(LL).onboarding.navigation.invite.title(),
            text: () => get(LL).onboarding.navigation.invite.text({ invite: get(LL).chat.userList.invite() }),
        },
    ],
};

export const walkToDeskTip: BuiltinOnboardingItem = {
    id: "wa.navigation.walkToDesk",
    kind: "tour",
    title: () => get(LL).onboarding.navigation.walkToDesk.title(),
    audience: { allowed: hasDesk },
    when: { minDaysSinceFirstVisit: 6 },
    startWhen: derived([freeNoMenu, awayFromDesk], ([isFree, away]) => isFree && away),
    // Sent by the button and by the shortcut.
    skipIfUsed: ["personal_desk.entered"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.mapMenu",
            advance: "click",
            title: () => get(LL).onboarding.navigation.walkToDesk.title(),
            text: () => get(LL).onboarding.navigation.openMenu({ menu: get(LL).actionbar.map() }),
        },
        {
            type: "popover",
            anchor: "mapMenu.myDesk",
            side: "left",
            title: () => get(LL).onboarding.navigation.walkToDesk.title(),
            text: () => {
                const ll = get(LL).onboarding.navigation.walkToDesk;
                const desk = get(LL).actionbar.personalDesk.label();
                const keys = shortcutKeys("walkMyDesk");
                return keys ? ll.text({ desk, keys }) : ll.textWithoutKey({ desk });
            },
        },
    ],
};

export const shareLinkTip: BuiltinOnboardingItem = {
    id: "wa.navigation.shareLink",
    kind: "tour",
    title: () => get(LL).onboarding.navigation.shareLink.title(),
    // A script can remove the Share button.
    audience: { allowed: inviteUserActivated },
    when: { minDaysSinceFirstVisit: 8 },
    startWhen: freeNoMenu,
    skipIfUsed: ["invite.walk_link_option_changed"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.invite",
            advance: "click",
            title: () => get(LL).onboarding.navigation.shareLink.title(),
            text: () => get(LL).onboarding.navigation.shareLink.open({ share: get(LL).menu.invite.share() }),
        },
        {
            type: "popover",
            anchor: "invite.walkToMe",
            side: "left",
            title: () => get(LL).onboarding.navigation.shareLink.title(),
            text: () => get(LL).onboarding.navigation.shareLink.text(),
        },
    ],
};

export const explorerSearchTip: BuiltinOnboardingItem = {
    id: "wa.navigation.explorerSearch",
    kind: "tour",
    title: () => get(LL).onboarding.navigation.explorerSearch.title(),
    when: { minDaysSinceFirstVisit: 13 },
    startWhen: derived([free, manyPlaces], ([isFree, many]) => isFree && many),
    skipIfUsed: ["map_explorer.filtered"],
    steps: [
        {
            // The button under the zoom, bottom right: the Tools menu has the same entry, one click further.
            type: "popover",
            anchor: "explorer.open",
            side: "left",
            advance: "click",
            title: () => get(LL).onboarding.navigation.explorerSearch.title(),
            text: () => get(LL).onboarding.navigation.explorerSearch.open(),
        },
        {
            type: "popover",
            anchor: "explorer.search",
            side: "left",
            title: () => get(LL).onboarding.navigation.explorerSearch.title(),
            text: () => get(LL).onboarding.navigation.explorerSearch.text(),
        },
    ],
};
