import { beforeEach, describe, expect, it, vi } from "vitest";
import { writable } from "svelte/store";
import { decide, newState, stepAnchor } from "../onboardingRules";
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

const {
    areaToolTip,
    deskTip,
    exitTip,
    fileTip,
    focusableTip,
    linkTip,
    meetingRoomTip,
    podiumTip,
    rightsTip,
    searchableTip,
    selectObjectTip,
    silentTip,
    soundTip,
    startTip,
    tooltipTip,
    uploadTip,
} = await import("./mapEditor");
const areaTours = [
    meetingRoomTip,
    deskTip,
    silentTip,
    startTip,
    exitTip,
    tooltipTip,
    focusableTip,
    podiumTip,
    rightsTip,
];
const tips = [selectObjectTip, uploadTip, linkTip, fileTip, soundTip, searchableTip, areaToolTip, ...areaTours];

/** A map with this many objects, all at `x`, seen by a view that goes from 0 to 100. */
function mapWith(objects: number, x = 10) {
    const object = { getBounds: () => ({ x, y: 10, right: x + 10, bottom: 20 }) };
    return {
        cameras: { main: { worldView: { x: 0, y: 0, right: 100, bottom: 100 } } },
        getGameMapFrontWrapper: () => ({
            getEntitiesManager: () => ({
                getEntities: () => new Map(Array.from({ length: objects }, (_, i) => [i, object])),
            }),
        }),
    };
}

/** Why the tip starts or not, for someone who has come for 40 days and used these. */
function reason(
    tip: OnboardingItem,
    used: string[] = [],
    days = 40,
    isTouch = false,
    visible = (_anchor: string) => true,
) {
    const ctx: OnboardingContext = {
        now: new Date(2026, 11, 4, 12, 0),
        tags: [],
        isGuest: false,
        isTouch,
        quietPeriodMinutes: 60,
        startDelayOver: true,
        anchorVisible: visible,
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
        [areaToolTip, 3],
        [meetingRoomTip, 4],
        [deskTip, 4],
        [silentTip, 6],
        [startTip, 6],
        [exitTip, 8],
        [tooltipTip, 8],
        [focusableTip, 10],
        [podiumTip, 12],
        [rightsTip, 12],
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
        [areaToolTip, "mapEditor.tool.area"],
        [silentTip, "mapEditor.property.silent"],
    ])("$id is skipped by a use of the feature", (tip, used) => {
        expect(reason(tip, [used])).toBe("used");
    });

    it.each(tips)("$id is only for map editors, not on a touch screen", (tip) => {
        expect(reason(tip, [], 40, true)).toBe("notInAudience");
        stores.editor.set(false);
        expect(reason(tip)).toBe("notInAudience");
    });

    it("about clicking an object waits for none to be picked in the list, and for an object in the view", () => {
        stores.prefab.set({ id: "table" });
        expect(reason(selectObjectTip)).toBe("startWhen");
        stores.prefab.set(undefined);
        stores.scene.set(mapWith(0));
        expect(reason(selectObjectTip)).toBe("startWhen");
        // The map has objects, further than the view shows: nothing to point at.
        stores.scene.set(mapWith(3, 500));
        expect(reason(selectObjectTip)).toBe("startWhen");
    });

    it("about clicking an object points at one on the map, not at the list, then at its options", () => {
        expect(selectObjectTip.steps.map((step) => [step.type, step.type === "popover" && step.anchor])).toEqual([
            ["mapObject", false],
            ["popover", "mapEditor.objectOptions"],
        ]);
        // It starts where a click on the map selects an object, and goes back there when the options close.
        expect(stepAnchor(selectObjectTip.steps[0])).toBe("mapEditor.entityList");
    });

    it("about Searchable names the Explore the room button", () => {
        const step = searchableTip.steps[0];
        expect(step.type === "popover" && step.text()).toBe("in Explore");
    });

    it.each(areaTours)(
        "$id goes from the button of the option into its form, and never starts once it was added",
        (tip) => {
            const [button] = tip.steps;
            expect(button.type === "popover" && button.advance).toBe("click");
            expect(tip.when?.onAnchor).toBe(button.type === "popover" ? button.anchor : undefined);
            // An area without the option shows its button, not its form.
            const onlyButtons = (anchor: string) => anchor.startsWith("mapEditor.property.");
            expect(reason(tip, [], 40, false, onlyButtons)).toBe("starts");
            const used = button.type === "popover" ? [button.anchor] : [];
            expect(reason(tip, used, 40, false, onlyButtons)).not.toBe("starts");
        },
    );

    it("about the podium waits for the user to go to another area, and points at its Audience button there", () => {
        const steps = podiumTip.steps.map((step) => (step.type === "popover" ? [step.anchor, step.advance] : []));
        expect(steps).toEqual([
            ["mapEditor.property.podium", "click"],
            ["mapEditor.podium.name", "leave"],
            ["mapEditor.property.audience", "click"],
            ["mapEditor.audience.podium", undefined],
        ]);
        const audience = podiumTip.steps[2];
        expect(audience.type === "popover" && audience.waitMs).toBeGreaterThanOrEqual(60_000);
    });
});
