import { get, readable } from "svelte/store";
import { LL } from "../../../i18n/i18n-svelte";
import { mapEditorMenuVisibleStore } from "../../Stores/MenuStore";
import { gameSceneStore } from "../../Stores/GameSceneStore";
import { mapEditorSelectedEntityPrefabStore } from "../../Stores/MapEditorStore";
import type { BuiltinOnboardingItem, PopoverStep } from "../onboardingRules";
import { objectsInView } from "../objectsInView";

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
 * places another one). The tip points at one that shows in the view. Looked for at each check, because the map loads
 * after the scene starts, and the view moves.
 */
const canSelectObject = readable(false, (set) => {
    const scene = get(gameSceneStore);
    set(
        get(mapEditorSelectedEntityPrefabStore) === undefined && scene !== undefined && objectsInView(scene).length > 0,
    );
});

export const selectObjectTip: BuiltinOnboardingItem = {
    id: "wa.mapEditor.selectObject",
    kind: "tour",
    title: () => get(LL).onboarding.mapEditor.selectObject.title(),
    audience: editors,
    when: { minDaysSinceFirstVisit: 2, onAnchor: "mapEditor.entityList" },
    startWhen: canSelectObject,
    // A click in the options of an object. Opening them is not a use: the first step asks for it, and a use ends the
    // tip.
    skipIfUsed: ["mapEditor.objectOptions"],
    steps: [
        {
            // On an object of the map, not on the list: a click in the list picks an object to place.
            type: "mapObject",
            title: () => get(LL).onboarding.mapEditor.selectObject.title(),
            text: () => get(LL).onboarding.mapEditor.selectObject.text(),
        },
        {
            type: "popover",
            anchor: "mapEditor.objectOptions",
            side: "left",
            title: () => get(LL).onboarding.mapEditor.selectObject.title(),
            text: () => get(LL).onboarding.mapEditor.selectObject.options(),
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

export const areaToolTip: BuiltinOnboardingItem = {
    id: "wa.mapEditor.areaTool",
    kind: "tour",
    title: () => get(LL).onboarding.mapEditor.areaTool.title(),
    audience: editors,
    // The tool then shows how to draw an area, with an animation.
    when: { minDaysSinceFirstVisit: 3, onAnchor: "mapEditor.tool.area" },
    skipIfUsed: ["mapEditor.tool.area"],
    steps: [
        {
            type: "popover",
            anchor: "mapEditor.tool.area",
            side: "left",
            title: () => get(LL).onboarding.mapEditor.areaTool.title(),
            text: () => get(LL).onboarding.mapEditor.areaTool.text(),
        },
    ],
};

type AreaTourName =
    | "meetingRoom"
    | "desk"
    | "silent"
    | "start"
    | "exit"
    | "tooltip"
    | "focusable"
    | "podium"
    | "rights";
type AreaTourStep = Pick<PopoverStep, "anchor" | "text" | "advance" | "waitMs">;

/**
 * A tour of an option of an area: its button, which adds the option and opens its form, then the fields of the form.
 * The button only shows while the area does not have the option. A click on it is a use, which skips the first step,
 * and so the tour: an item-level use would end the tour at that click, before the form.
 */
function areaTour(name: AreaTourName, day: number, [button, ...fields]: AreaTourStep[]): BuiltinOnboardingItem {
    const title = () => get(LL).onboarding.mapEditor[name].title();
    return {
        id: `wa.mapEditor.${name}` as const,
        kind: "tour",
        title,
        audience: editors,
        when: { minDaysSinceFirstVisit: day, onAnchor: button.anchor },
        steps: [
            { type: "popover", side: "left", title, advance: "click", skipIfUsed: button.anchor, ...button },
            ...fields.map((field): PopoverStep => ({ type: "popover", side: "left", title, ...field })),
        ],
    };
}

const area = () => get(LL).onboarding.mapEditor;
const properties = () => get(LL).mapEditor.properties;

export const meetingRoomTip = areaTour("meetingRoom", 4, [
    { anchor: "mapEditor.property.meetingRoom", text: () => area().meetingRoom.open() },
    // Areas with the same room name share their meeting.
    { anchor: "mapEditor.meetingRoom.name", text: () => area().meetingRoom.name() },
    { anchor: "mapEditor.meetingRoom.options", advance: "click", text: () => area().meetingRoom.options() },
    // In the dialog of the more options.
    { anchor: "mapEditor.meetingRoom.muted", text: () => area().meetingRoom.muted() },
]);

export const deskTip = areaTour("desk", 4, [
    { anchor: "mapEditor.property.desk", text: () => area().desk.open() },
    {
        anchor: "mapEditor.desk.claimMode",
        text: () =>
            area().desk.claimMode({
                dynamic: properties().personalAreaPropertyData.dynamicAccessClaimMode(),
                static: properties().personalAreaPropertyData.staticAccessClaimMode(),
            }),
    },
]);

export const silentTip = areaTour("silent", 6, [
    { anchor: "mapEditor.property.silent", text: () => area().silent.open() },
]);

export const startTip = areaTour("start", 6, [
    { anchor: "mapEditor.property.start", text: () => area().start.open() },
    {
        anchor: "mapEditor.start.type",
        text: () =>
            area().start.type({
                default: properties().start.defaultMenuItem(),
                hash: properties().start.hashMenuItem(),
            }),
    },
    // The name of the area is the one after the #, and the one the exits of other maps offer.
    { anchor: "mapEditor.areaName", text: () => area().start.name() },
]);

export const exitTip = areaTour("exit", 8, [
    { anchor: "mapEditor.property.exit", text: () => area().exit.open() },
    { anchor: "mapEditor.exit.map", text: () => area().exit.map() },
    // The list shows once a map is chosen.
    { anchor: "mapEditor.exit.startArea", waitMs: 60_000, text: () => area().exit.startArea() },
]);

export const tooltipTip = areaTour("tooltip", 8, [
    { anchor: "mapEditor.property.tooltip", text: () => area().tooltip.open() },
    { anchor: "mapEditor.tooltip.text", text: () => area().tooltip.text() },
]);

export const focusableTip = areaTour("focusable", 10, [
    { anchor: "mapEditor.property.focusable", text: () => area().focusable.open() },
    { anchor: "mapEditor.focusable.margin", text: () => area().focusable.margin() },
]);

export const podiumTip = areaTour("podium", 12, [
    { anchor: "mapEditor.property.podium", text: () => area().podium.open() },
    // Done when the user leaves this area for the audience's.
    { anchor: "mapEditor.podium.name", advance: "leave", text: () => area().podium.name() },
    // On another area, which the user may still have to draw.
    { anchor: "mapEditor.property.audience", advance: "click", waitMs: 180_000, text: () => area().podium.audience() },
    { anchor: "mapEditor.audience.podium", text: () => area().podium.link() },
]);

export const rightsTip = areaTour("rights", 12, [
    { anchor: "mapEditor.property.rights", text: () => area().rights.open() },
    {
        anchor: "mapEditor.rights.edit",
        text: () => area().rights.edit({ edit: properties().restrictedRightsPropertyData.rightWriteTitle() }),
    },
    {
        anchor: "mapEditor.rights.access",
        text: () => area().rights.access({ access: properties().restrictedRightsPropertyData.rightReadTitle() }),
    },
]);
