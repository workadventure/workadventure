import { beforeEach, describe, expect, it, vi } from "vitest";
import { writable } from "svelte/store";
import { AvailabilityStatus } from "@workadventure/messages";
import { decide, newState } from "../onboardingRules";
import type { OnboardingContext, OnboardingItem } from "../onboardingRules";

type Stores = Record<
    "group" | "scene" | "status" | "menu" | "invite" | "desk" | "atDesk" | "shortcuts" | "zone",
    ReturnType<typeof writable<unknown>>
>;
const stores = vi.hoisted(() => ({}) as Stores);
const touch = vi.hoisted(() => ({ primaryTouchDevice: false }));
vi.mock("../../../i18n/i18n-svelte", () => ({
    LL: writable({
        menu: { shortcuts: { keyNames: { shift: () => "Shift" } } },
        actionbar: { personalDesk: { label: () => "Walk to my desk" } },
        onboarding: {
            navigation: {
                walkToDesk: {
                    text: ({ keys }: { keys: string }) => keys,
                    textWithoutKey: () => "no key",
                },
            },
        },
    }),
}));
vi.mock("../../Stores/CurrentPlayerGroupStore", () => ({ currentPlayerGroupIdStore: (stores.group = writable()) }));
vi.mock("../../Stores/GameSceneStore", () => ({ gameSceneStore: (stores.scene = writable<unknown>()) }));
vi.mock("../../Stores/MediaStore", () => ({ availabilityStatusStore: (stores.status = writable<unknown>()) }));
vi.mock("../../Stores/MenuStore", () => ({
    activeSecondaryZoneActionBarStore: (stores.zone = writable<unknown>()),
    openedMenuStore: (stores.menu = writable<unknown>()),
    inviteUserActivated: (stores.invite = writable<unknown>()),
}));
vi.mock("../../Stores/PersonalDeskStore", () => ({
    personalAreaDataStore: (stores.desk = writable<unknown>()),
    isInsidePersonalAreaStore: (stores.atDesk = writable<unknown>()),
}));
vi.mock("../../Stores/ShortcutsStore", async (original) => ({
    ...(await original<object>()),
    shortcutsStore: (stores.shortcuts = writable<unknown>()),
}));
vi.mock("../../Touch/TouchScreenManager", () => ({ touchScreenManager: touch }));

const { explorerSearchTip, inviteToJoinTip, shareLinkTip, talkToTip, walkToDeskTip } = await import("./navigation");

/** Why the tip starts or not, for someone who has come for 40 days and used these. */
function reason(tip: OnboardingItem, used: string[] = [], days = 40) {
    const ctx: OnboardingContext = {
        now: new Date(2026, 11, 2, 12, 0),
        tags: [],
        isGuest: false,
        isTouch: false,
        quietPeriodMinutes: 60,
        startDelayOver: true,
        anchorVisible: () => true,
    };
    const state = { ...newState(new Date(2026, 11, 2 - days)), used };
    return decide([tip], state, ctx).reasons[tip.id];
}

/** The text of a step. */
function text(tip: OnboardingItem, index: number) {
    const step = tip.steps[index];
    return step.type === "popover" ? step.text() : undefined;
}

/** A map with this many searchable objects and areas, about half of each, among ten of each. */
function map(searchable: number) {
    const objects = Math.floor(searchable / 2);
    const entities = new Map(Array.from({ length: 10 }, (_, i) => [`e${i}`, { searchable: i < objects }]));
    const area = (searchable: boolean) => ({ properties: [{ type: "areaDescriptionProperties", searchable }] });
    const areas = new Map(Array.from({ length: 10 }, (_, i) => [`a${i}`, area(i < searchable - objects)]));
    return { getEntitiesManager: () => ({ getEntities: () => entities }), getAreas: () => areas };
}

let places = 6;
const key = { code: "KeyD", label: "D", mod: true, alt: false, shift: false };

beforeEach(() => {
    // Online, out of any bubble, with a desk somewhere else, on a map with places to find.
    stores.group.set(undefined);
    stores.status.set(AvailabilityStatus.ONLINE);
    stores.menu.set(undefined);
    stores.zone.set(undefined);
    stores.invite.set(true);
    stores.desk.set({ id: "desk" });
    stores.atDesk.set(false);
    stores.shortcuts.set({ walkMyDesk: key });
    places = 6;
    stores.scene.set({ getGameMapFrontWrapper: () => map(places) });
    touch.primaryTouchDevice = false;
});

describe("navigation tips", () => {
    it.each([
        [talkToTip, 4],
        [walkToDeskTip, 6],
        [inviteToJoinTip, 7],
        [shareLinkTip, 8],
        [explorerSearchTip, 13],
    ])("$id starts from day %s", (tip, day) => {
        expect(reason(tip, [], day - 1)).toBe("tooEarly");
        expect(reason(tip, [], day)).toBe("starts");
    });

    it.each([talkToTip, inviteToJoinTip, walkToDeskTip, shareLinkTip, explorerSearchTip])(
        "$id does not start in a bubble, or with another status than Online",
        (tip) => {
            stores.group.set(12);
            expect(reason(tip)).toBe("startWhen");
            stores.group.set(undefined);
            stores.status.set(AvailabilityStatus.DO_NOT_DISTURB);
            expect(reason(tip)).toBe("startWhen");
        },
    );

    it.each([walkToDeskTip, shareLinkTip])("$id waits for the menus to be closed", (tip) => {
        stores.menu.set("profileMenu");
        expect(reason(tip)).toBe("startWhen");
    });

    it.each([
        [talkToTip, "user.go_to_clicked"],
        [talkToTip, "userList.locate"],
        // Any meeting invitation marks that entry as used.
        [inviteToJoinTip, "participantMenu.invite"],
        [walkToDeskTip, "personal_desk.entered"],
        [shareLinkTip, "invite.walk_link_option_changed"],
        [explorerSearchTip, "map_explorer.filtered"],
    ])("$id is skipped by a use of the feature", (tip, used) => {
        expect(reason(tip, [used])).toBe("used");
    });

    it("about the desk is only for someone who has one, away from it", () => {
        stores.atDesk.set(true);
        expect(reason(walkToDeskTip)).toBe("startWhen");
        stores.desk.set(null);
        expect(reason(walkToDeskTip)).toBe("notInAudience");
    });

    it("about the desk names the user's own key, if there is one to press", () => {
        expect(text(walkToDeskTip, 1)).toBe("<kbd>Ctrl</kbd> + <kbd>D</kbd>");
        stores.shortcuts.set({ walkMyDesk: null });
        expect(text(walkToDeskTip, 1)).toBe("no key");
        stores.shortcuts.set({ walkMyDesk: key });
        touch.primaryTouchDevice = true;
        expect(text(walkToDeskTip, 1)).toBe("no key");
    });

    it("about the explorer counts the searchable places at each check", () => {
        places = 4;
        expect(reason(explorerSearchTip)).toBe("startWhen");
        // An editor marked one more meanwhile.
        places = 5;
        expect(reason(explorerSearchTip)).toBe("starts");
    });

    it("about the link is not for a world whose script removed the Share button", () => {
        stores.invite.set(false);
        expect(reason(shareLinkTip)).toBe("notInAudience");
    });
});
