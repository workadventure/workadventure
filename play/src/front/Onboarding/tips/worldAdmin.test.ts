import { beforeEach, describe, expect, it, vi } from "vitest";
import { writable } from "svelte/store";
import { decide, newState } from "../onboardingRules";
import type { OnboardingContext, OnboardingItem } from "../onboardingRules";

type Stores = Record<
    "activated" | "menuVisible" | "scene" | "admin" | "editor" | "canUse" | "space",
    ReturnType<typeof writable<unknown>>
>;
const stores = vi.hoisted(() => ({}) as Stores);
vi.mock("../../../i18n/i18n-svelte", () => ({ LL: writable({}) }));
vi.mock("./navigation", () => ({ freeNoMenu: writable(true) }));
vi.mock("../../Stores/MenuStore", () => ({
    mapEditorActivated: (stores.activated = writable<unknown>()),
    mapEditorMenuVisibleStore: (stores.menuVisible = writable<unknown>()),
}));
vi.mock("../../Stores/GameSceneStore", () => ({ gameSceneStore: (stores.scene = writable<unknown>()) }));
vi.mock("../../Stores/GameStore", () => ({
    userIsAdminStore: (stores.admin = writable<unknown>()),
    userIsEditorStore: (stores.editor = writable<unknown>()),
}));
vi.mock("../../Stores/MegaphoneStore", () => ({
    megaphoneCanBeUsedStore: (stores.canUse = writable<unknown>()),
    megaphoneSpaceSettingsStore: (stores.space = writable<unknown>()),
}));

const { announcementTip, goLiveTip, megaphoneSetupTip, recordingSettingsTip } = await import("./worldAdmin");

/** A map whose room settings are these. */
function mapWith(settings: object) {
    return { getGameMap: () => ({ getWamFile: () => ({ getWam: () => ({ settings }) }) }) };
}

/** Why the tip starts or not, for someone who has come for 40 days and used these. */
function reason(tip: OnboardingItem, used: string[] = [], days = 40, isTouch = false) {
    const ctx: OnboardingContext = {
        now: new Date(2026, 11, 4, 12, 0),
        tags: [],
        isGuest: false,
        isTouch,
        quietPeriodMinutes: 60,
        startDelayOver: true,
        anchorVisible: () => true,
    };
    const state = { ...newState(new Date(2026, 11, 4 - days)), used };
    return decide([tip], state, ctx).reasons[tip.id];
}

beforeEach(() => {
    // An admin with full rights on a map whose megaphone is off, and where anyone can record.
    stores.activated.set(true);
    stores.menuVisible.set(true);
    stores.admin.set(true);
    stores.editor.set(false);
    stores.canUse.set(false);
    stores.space.set(undefined);
    stores.scene.set(mapWith({}));
});

/** The megaphone is on, open to these tags (to everyone if none). */
function megaphoneOn(rights: string[] = []) {
    stores.scene.set(mapWith({ megaphone: { enabled: true, rights } }));
    stores.space.set({ spaceName: "megaphone" });
    stores.canUse.set(true);
}

describe("world admin tips", () => {
    it.each([
        [announcementTip, 2],
        [megaphoneSetupTip, 6],
        [recordingSettingsTip, 10],
    ])("$id starts from day %s", (tip, day) => {
        expect(reason(tip, [], day - 1)).toBe("tooEarly");
        expect(reason(tip, [], day)).toBe("starts");
    });

    it("about announcements is for world admins, until they send one", () => {
        expect(reason(announcementTip, ["global_message.text_sent"])).toBe("used");
        stores.admin.set(false);
        expect(reason(announcementTip)).toBe("notInAudience");
    });

    it("about going live starts from day 5 once the megaphone is on, until the user goes live", () => {
        expect(reason(goLiveTip)).toBe("notInAudience");
        megaphoneOn();
        expect(reason(goLiveTip, [], 4)).toBe("tooEarly");
        expect(reason(goLiveTip, [], 5)).toBe("starts");
        expect(reason(goLiveTip, ["goLive.start"])).toBe("used");
    });

    it("about going live is not for every member when the megaphone is open to all, only for those it names", () => {
        stores.admin.set(false);
        megaphoneOn();
        expect(reason(goLiveTip)).toBe("notInAudience");
        megaphoneOn(["speaker"]);
        expect(reason(goLiveTip)).toBe("starts");
    });

    it("about setting up the megaphone is for those with full rights on the map, while it is off", () => {
        expect(reason(megaphoneSetupTip, [], 40, true)).toBe("notInAudience");
        megaphoneOn();
        expect(reason(megaphoneSetupTip)).toBe("notInAudience");
        stores.space.set(undefined);
        stores.activated.set(false);
        expect(reason(megaphoneSetupTip)).toBe("notInAudience");
    });

    it("about who can record is for admins and editors, while anyone can record", () => {
        stores.admin.set(false);
        expect(reason(recordingSettingsTip)).toBe("notInAudience");
        stores.editor.set(true);
        expect(reason(recordingSettingsTip)).toBe("starts");
        expect(reason(recordingSettingsTip, [], 40, true)).toBe("notInAudience");
        stores.scene.set(mapWith({ recording: { rights: ["admin"] } }));
        expect(reason(recordingSettingsTip)).toBe("startWhen");
    });

    it.each([megaphoneSetupTip, recordingSettingsTip])("$id starts on the Configure my room tool", (tip) => {
        expect(tip.when?.onAnchor).toBe("mapEditor.tool.settings");
        const [tool] = tip.steps;
        expect(tool.type === "popover" && [tool.anchor, tool.advance]).toEqual(["mapEditor.tool.settings", "click"]);
    });
});
