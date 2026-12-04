import { beforeEach, describe, expect, it, vi } from "vitest";
import { writable } from "svelte/store";
import { decide, newState } from "../onboardingRules";
import type { OnboardingContext, OnboardingItem } from "../onboardingRules";

const stores = vi.hoisted(() => ({}) as Record<"editor" | "scene" | "prefab", ReturnType<typeof writable<unknown>>>);
vi.mock("../../../i18n/i18n-svelte", () => ({
    LL: writable({
        mapEditor: { sideBar: { exploreTheRoom: () => "Explore" } },
        onboarding: { mapEditor: { searchable: { text: ({ explore }: { explore: string }) => `in ${explore}` } } },
    }),
}));
vi.mock("../../Stores/MenuStore", () => ({ mapEditorMenuVisibleStore: (stores.editor = writable<unknown>()) }));
vi.mock("../../Stores/GameSceneStore", () => ({ gameSceneStore: (stores.scene = writable<unknown>()) }));
vi.mock("../../Stores/MapEditorStore", () => ({
    mapEditorSelectedEntityPrefabStore: (stores.prefab = writable<unknown>()),
}));

const { fileTip, linkTip, searchableTip, selectObjectTip, soundTip, uploadTip } = await import("./mapEditor");
const tips = [selectObjectTip, uploadTip, linkTip, fileTip, soundTip, searchableTip];

/** A map with this many objects. */
function mapWith(objects: number) {
    return {
        getGameMapFrontWrapper: () => ({
            getEntitiesManager: () => ({
                getEntities: () => new Map(Array.from({ length: objects }, (_, i) => [i, {}])),
            }),
        }),
    };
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
    // A map editor, on a map with objects, with no object picked in the list.
    stores.editor.set(true);
    stores.scene.set(mapWith(3));
    stores.prefab.set(undefined);
});

describe("map editor tips", () => {
    it.each([
        [selectObjectTip, 2],
        [linkTip, 2],
        [uploadTip, 3],
        [searchableTip, 3],
        [fileTip, 4],
        [soundTip, 6],
    ])("$id starts from day %s", (tip, day) => {
        expect(reason(tip, [], day - 1)).toBe("tooEarly");
        expect(reason(tip, [], day)).toBe("starts");
    });

    it.each([
        [selectObjectTip, "mapEditor.objectOptions"],
        [uploadTip, "mapEditor.upload"],
        // The same buttons in the options of an object and of an area: a click in either one.
        [linkTip, "mapEditor.property.link"],
        [fileTip, "mapEditor.property.file"],
        [soundTip, "mapEditor.property.sound"],
        [searchableTip, "mapEditor.searchable"],
    ])("$id is skipped by a use of the feature", (tip, used) => {
        expect(reason(tip, [used])).toBe("used");
    });

    it.each(tips)("$id is only for map editors, not on a touch screen", (tip) => {
        expect(reason(tip, [], 40, true)).toBe("notInAudience");
        stores.editor.set(false);
        expect(reason(tip)).toBe("notInAudience");
    });

    it("about clicking an object waits for none to be picked in the list, on a map that has some", () => {
        stores.prefab.set({ id: "table" });
        expect(reason(selectObjectTip)).toBe("startWhen");
        stores.prefab.set(undefined);
        stores.scene.set(mapWith(0));
        expect(reason(selectObjectTip)).toBe("startWhen");
    });

    it("about Searchable names the Explore the room button", () => {
        const step = searchableTip.steps[0];
        expect(step.type === "popover" && step.text()).toBe("in Explore");
    });
});
