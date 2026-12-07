import { get, readable } from "svelte/store";
import { LL } from "../../../i18n/i18n-svelte";
import { mapEditorMenuVisibleStore } from "../../Stores/MenuStore";
import { gameSceneStore } from "../../Stores/GameSceneStore";
import { mapEditorSelectedEntityPrefabStore } from "../../Stores/MapEditorStore";
import type { BuiltinOnboardingItem } from "../onboardingRules";

/** Tours of the map editor, for the users who can edit the map. */

export const furnitureTip: BuiltinOnboardingItem = {
    id: "wa.mapEditor.furniture",
    kind: "tour",
    title: () => get(LL).onboarding.mapEditorTour.title(),
    // The Tools menu starts the tour for everyone, so editor rights are checked here. On touch devices the
    // map editor has no entity list.
    audience: { allowed: mapEditorMenuVisibleStore, touch: false },
    when: { minDaysSinceFirstVisit: 1 },
    steps: [
        {
            type: "popover",
            anchor: "actionBar.mapMenu",
            advance: "click",
            title: () => get(LL).onboarding.mapEditorTour.openMenu.title(),
            text: () => get(LL).onboarding.mapEditorTour.openMenu.text({ menu: get(LL).actionbar.map() }),
        },
        {
            type: "popover",
            anchor: "mapMenu.editMap",
            side: "left",
            advance: "click",
            text: () => get(LL).onboarding.mapEditorTour.openEditor({ editor: get(LL).actionbar.mapEditor() }),
        },
        {
            type: "popover",
            anchor: "mapEditor.entityList",
            side: "left",
            title: () => get(LL).onboarding.mapEditorTour.placeObject.title(),
            text: () => {
                const ll = get(LL).onboarding.mapEditorTour.placeObject;
                return `${ll.text()}\n\n${ll.move({ space: get(LL).menu.shortcuts.keyNames.space() })}`;
            },
        },
    ],
};

const editors = { allowed: mapEditorMenuVisibleStore, touch: false };

/**
 * A placed object opens its options when clicked on the map, provided no object is picked in the list (a click then
 * places another one). Counted at each check, because the map loads after the scene starts.
 */
const canSelectObject = readable(false, (set) => {
    const map = get(gameSceneStore)?.getGameMapFrontWrapper();
    set(
        get(mapEditorSelectedEntityPrefabStore) === undefined &&
            (map?.getEntitiesManager().getEntities().size ?? 0) > 0,
    );
});

export const selectObjectTip: BuiltinOnboardingItem = {
    id: "wa.mapEditor.selectObject",
    kind: "tour",
    title: () => get(LL).onboarding.mapEditor.selectObject.title(),
    audience: editors,
    when: { minDaysSinceFirstVisit: 2, onAnchor: "mapEditor.entityList" },
    startWhen: canSelectObject,
    // Marked each time the options of an object open.
    skipIfUsed: ["mapEditor.objectOptions"],
    steps: [
        {
            type: "popover",
            anchor: "mapEditor.entityList",
            side: "left",
            title: () => get(LL).onboarding.mapEditor.selectObject.title(),
            text: () => get(LL).onboarding.mapEditor.selectObject.text(),
        },
    ],
};

export const uploadTip: BuiltinOnboardingItem = {
    id: "wa.mapEditor.upload",
    kind: "tour",
    title: () => get(LL).onboarding.mapEditor.upload.title(),
    audience: editors,
    // The zone under the object list, while no object is picked.
    when: { minDaysSinceFirstVisit: 3, onAnchor: "mapEditor.upload" },
    // A click on the zone, or an image dropped on it and uploaded.
    skipIfUsed: ["mapEditor.upload"],
    steps: [
        {
            type: "popover",
            anchor: "mapEditor.upload",
            side: "left",
            title: () => get(LL).onboarding.mapEditor.upload.title(),
            text: () => get(LL).onboarding.mapEditor.upload.text(),
        },
    ],
};

/**
 * The buttons that make an object or an area open a website, a file or play a sound are the same in the options of
 * both: one tip each, on whichever shows first. A click on the button in either one is a use.
 */
function propertyTip(
    name: "link" | "file" | "sound",
    anchor: "mapEditor.property.link" | "mapEditor.property.file" | "mapEditor.property.sound",
    day: number,
): BuiltinOnboardingItem {
    return {
        id: `wa.mapEditor.${name}` as const,
        kind: "tour",
        title: () => get(LL).onboarding.mapEditor[name].title(),
        audience: editors,
        when: { minDaysSinceFirstVisit: day, onAnchor: anchor },
        skipIfUsed: [anchor],
        steps: [
            {
                type: "popover",
                anchor,
                side: "left",
                title: () => get(LL).onboarding.mapEditor[name].title(),
                text: () => get(LL).onboarding.mapEditor[name].text(),
            },
        ],
    };
}

// The app buttons that come after Open Link also mark it used.
export const linkTip = propertyTip("link", "mapEditor.property.link", 2);
export const fileTip = propertyTip("file", "mapEditor.property.file", 4);
export const soundTip = propertyTip("sound", "mapEditor.property.sound", 6);

export const searchableTip: BuiltinOnboardingItem = {
    id: "wa.mapEditor.searchable",
    kind: "tour",
    title: () => get(LL).onboarding.mapEditor.searchable.title(),
    audience: editors,
    // The switch, in the options of an object or an area that has a name and is not searchable yet: the same in both,
    // like the property buttons. Explore the room lists only the searchable ones, by name, and its search tip waits
    // for 5 of them.
    when: { minDaysSinceFirstVisit: 3, onAnchor: "mapEditor.searchable" },
    skipIfUsed: ["mapEditor.searchable"],
    steps: [
        {
            type: "popover",
            anchor: "mapEditor.searchable",
            side: "left",
            title: () => get(LL).onboarding.mapEditor.searchable.title(),
            text: () =>
                get(LL).onboarding.mapEditor.searchable.text({ explore: get(LL).mapEditor.sideBar.exploreTheRoom() }),
        },
    ],
};
