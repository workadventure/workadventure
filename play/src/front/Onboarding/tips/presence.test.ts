import { describe, expect, it, vi } from "vitest";
import { writable } from "svelte/store";
import { AvailabilityStatus } from "@workadventure/messages";
import { decide, newState } from "../onboardingRules";
import type { OnboardingContext } from "../onboardingRules";

const stores = vi.hoisted(
    () => ({}) as Record<"status" | "group" | "scene" | "menu" | "opened", ReturnType<typeof writable<unknown>>>,
);
vi.mock("../../../i18n/i18n-svelte", () => ({ LL: {} }));
vi.mock("../../Stores/MediaStore", () => ({ availabilityStatusStore: (stores.status = writable<unknown>()) }));
vi.mock("../../Stores/CurrentPlayerGroupStore", () => ({ currentPlayerGroupIdStore: (stores.group = writable()) }));
vi.mock("../../Stores/MenuStore", () => ({
    activeSecondaryZoneActionBarStore: (stores.menu = writable<unknown>()),
    openedMenuStore: (stores.opened = writable<unknown>()),
}));
vi.mock("../../Stores/GameSceneStore", () => ({ gameSceneStore: (stores.scene = writable<unknown>()) }));

const { companionTip, emotesTip, sayThinkTip, statusTip, wokaTip } = await import("./presence");

const ctx = (extra: Partial<OnboardingContext> = {}): OnboardingContext => ({
    now: new Date(2026, 10, 30, 12, 0),
    tags: [],
    isGuest: false,
    isTouch: false,
    quietPeriodMinutes: 60,
    startDelayOver: true,
    anchorVisible: () => true,
    ...extra,
});

/** Why the tip starts or not, for someone who has come for 30 days and used these. */
function reason(tip: Parameters<typeof decide>[0][number], used: string[] = [], extra?: Partial<OnboardingContext>) {
    const state = { ...newState(new Date(2026, 9, 31)), used };
    return decide([tip], state, ctx(extra)).reasons[tip.id];
}

function at(status: AvailabilityStatus, group?: number, isSayEnabled = true) {
    stores.status.set(status);
    stores.group.set(group);
    stores.scene.set({ room: { isSayEnabled } });
}

describe("presence tips", () => {
    it("start only online and out of a bubble", () => {
        at(AvailabilityStatus.ONLINE);
        expect(reason(statusTip)).toBe("starts");
        at(AvailabilityStatus.ONLINE, 12);
        expect(reason(statusTip)).toBe("startWhen");
        for (const status of [AvailabilityStatus.BUSY, AvailabilityStatus.AWAY, AvailabilityStatus.LIVEKIT]) {
            at(status);
            expect(reason(statusTip)).toBe("startWhen");
        }
    });

    it("are skipped by a use of the feature", () => {
        at(AvailabilityStatus.ONLINE);
        expect(reason(statusTip, ["status.chosen"])).toBe("used");
    });

    it.each([
        [sayThinkTip, "bubble.say.opened", "bubble.think.opened"],
        [emotesTip, "emote.launched", "emote.edit_opened"],
    ])(
        "of the emoji menu still show to someone who knows only the first half, and wait for a closed menu",
        (tip, first, last) => {
            at(AvailabilityStatus.ONLINE);
            expect(reason(tip, [first])).toBe("starts");
            expect(reason(tip, [last])).toBe("used");
            stores.menu.set("emote");
            expect(reason(tip)).toBe("startWhen");
            stores.menu.set(undefined);
        },
    );

    it.each([statusTip, companionTip, wokaTip])("of the profile menu wait for a closed menu", (tip) => {
        at(AvailabilityStatus.ONLINE);
        stores.opened.set("profileMenu");
        expect(reason(tip)).toBe("startWhen");
        stores.opened.set(undefined);
        expect(reason(tip)).toBe("starts");
    });

    it("about keys are not for touch devices, nor the Say tour for a world without Say", () => {
        at(AvailabilityStatus.ONLINE);
        expect(reason(sayThinkTip, [], { isTouch: true })).toBe("notInAudience");
        expect(reason(emotesTip, [], { isTouch: true })).toBe("notInAudience");
        at(AvailabilityStatus.ONLINE, undefined, false);
        expect(reason(sayThinkTip)).toBe("notInAudience");
    });
});
