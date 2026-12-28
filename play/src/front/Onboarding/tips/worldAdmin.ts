import { derived, get, readable } from "svelte/store";
import { LL } from "../../../i18n/i18n-svelte";
// First: the stores import each other, and another one first would be read before it is initialized.
import { mapEditorActivated, mapEditorMenuVisibleStore } from "../../Stores/MenuStore";
import { gameSceneStore } from "../../Stores/GameSceneStore";
import { userIsAdminStore, userIsEditorStore } from "../../Stores/GameStore";
import { megaphoneCanBeUsedStore, megaphoneSpaceSettingsStore } from "../../Stores/MegaphoneStore";
import type { BuiltinOnboardingItem } from "../onboardingRules";
import { freeNoMenu } from "./navigation";

/** Tips about the tools that reach a whole room or world: announcements, the megaphone, who can record. */

function settings() {
    return get(gameSceneStore)?.getGameMap().getWamFile()?.getWam()?.settings;
}

/** Configure my room is a tool of the map editor, for those with full rights on the map. */
const canConfigure = derived(
    [mapEditorActivated, mapEditorMenuVisibleStore],
    ([activated, menuVisible]) => activated && menuVisible,
);

/** Set to the megaphone's space while the megaphone of this map is on, and set again at each change of its settings. */
const megaphoneOff = derived(megaphoneSpaceSettingsStore, (space) => space === undefined);

/**
 * A megaphone with no rights lets every member go live: the admin did not mean to hand it to them, and a tip would.
 * So only admins, and the people the rights name.
 */
const canGoLive = derived(
    [megaphoneCanBeUsedStore, userIsAdminStore, megaphoneSpaceSettingsStore],
    ([canUse, admin]) => canUse && (admin || (settings()?.megaphone?.rights?.length ?? 0) > 0),
);

/** Counted at each check: no store follows the recording settings. */
const anyoneCanRecord = readable(false, (set) => {
    set((settings()?.recording?.rights?.length ?? 0) === 0);
});

const openMenu = () => get(LL).onboarding.navigation.openMenu({ menu: get(LL).actionbar.map() });

export const announcementTip: BuiltinOnboardingItem = {
    id: "wa.worldAdmin.announcement",
    kind: "tour",
    title: () => get(LL).onboarding.worldAdmin.announcement.title(),
    audience: { allowed: userIsAdminStore },
    when: { minDaysSinceFirstVisit: 2 },
    startWhen: freeNoMenu,
    skipIfUsed: ["global_message.text_sent"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.mapMenu",
            advance: "click",
            title: () => get(LL).onboarding.worldAdmin.announcement.title(),
            text: openMenu,
        },
        {
            type: "popover",
            anchor: "mapMenu.announcement",
            side: "left",
            advance: "click",
            text: () => get(LL).onboarding.worldAdmin.announcement.open(),
        },
        {
            type: "popover",
            anchor: "announcement.audience",
            side: "left",
            text: () => get(LL).onboarding.worldAdmin.announcement.audience(),
        },
        {
            type: "popover",
            anchor: "announcement.place",
            side: "left",
            text: () => get(LL).onboarding.worldAdmin.announcement.place(),
        },
    ],
};

export const goLiveTip: BuiltinOnboardingItem = {
    id: "wa.worldAdmin.goLive",
    kind: "tour",
    title: () => get(LL).onboarding.worldAdmin.goLive.title(),
    audience: { allowed: canGoLive },
    when: { minDaysSinceFirstVisit: 5 },
    startWhen: freeNoMenu,
    // The only way to start a live.
    skipIfUsed: ["goLive.start"],
    steps: [
        {
            type: "popover",
            anchor: "actionBar.mapMenu",
            advance: "click",
            title: () => get(LL).onboarding.worldAdmin.goLive.title(),
            text: openMenu,
        },
        {
            type: "popover",
            anchor: "mapMenu.goLive",
            side: "left",
            advance: "click",
            text: () => get(LL).onboarding.worldAdmin.goLive.open(),
        },
        {
            type: "popover",
            anchor: "goLive.start",
            side: "top",
            text: () =>
                get(LL).onboarding.worldAdmin.goLive.start({
                    whoHears: get(LL).megaphone.modal.liveMessage.whoHears(),
                }),
        },
    ],
};

/** In the map editor, from its Configure my room tool. */
const configureTour = (
    tab: "mapEditor.settings.megaphone" | "mapEditor.settings.recording",
    title: () => string,
    open: () => string,
    tabName: () => string,
): BuiltinOnboardingItem["steps"] => [
    { type: "popover", anchor: "mapEditor.tool.settings", side: "left", advance: "click", title, text: open },
    {
        type: "popover",
        anchor: tab,
        side: "left",
        advance: "click",
        text: () => get(LL).onboarding.worldAdmin.openTab({ tab: tabName() }),
    },
];

export const megaphoneSetupTip: BuiltinOnboardingItem = {
    id: "wa.worldAdmin.megaphoneSetup",
    kind: "tour",
    title: () => get(LL).onboarding.worldAdmin.megaphoneSetup.title(),
    audience: { allowed: derived([canConfigure, megaphoneOff], ([can, off]) => can && off), touch: false },
    when: { minDaysSinceFirstVisit: 6, onAnchor: "mapEditor.tool.settings" },
    steps: [
        ...configureTour(
            "mapEditor.settings.megaphone",
            () => get(LL).onboarding.worldAdmin.megaphoneSetup.title(),
            () => get(LL).onboarding.worldAdmin.megaphoneSetup.open(),
            () => get(LL).mapEditor.settings.megaphone.title(),
        ),
        {
            type: "popover",
            anchor: "mapEditor.megaphone.enabled",
            advance: "click",
            text: () => get(LL).onboarding.worldAdmin.megaphoneSetup.enable(),
        },
        {
            type: "popover",
            anchor: "mapEditor.megaphone.scope",
            text: () => get(LL).onboarding.worldAdmin.megaphoneSetup.scope(),
        },
        {
            type: "popover",
            anchor: "mapEditor.megaphone.rights",
            text: () =>
                get(LL).onboarding.worldAdmin.megaphoneSetup.rights({
                    goLive: get(LL).actionbar.goLive(),
                    menu: get(LL).actionbar.map(),
                }),
        },
    ],
};

export const recordingSettingsTip: BuiltinOnboardingItem = {
    id: "wa.worldAdmin.recordingSettings",
    kind: "tour",
    title: () => get(LL).onboarding.worldAdmin.recordingSettings.title(),
    // The Recording tab only shows to them.
    audience: {
        allowed: derived(
            [canConfigure, userIsAdminStore, userIsEditorStore],
            ([can, admin, editor]) => can && (admin || editor),
        ),
        touch: false,
    },
    when: { minDaysSinceFirstVisit: 10, onAnchor: "mapEditor.tool.settings" },
    startWhen: anyoneCanRecord,
    steps: [
        ...configureTour(
            "mapEditor.settings.recording",
            () => get(LL).onboarding.worldAdmin.recordingSettings.title(),
            () => get(LL).onboarding.worldAdmin.recordingSettings.open(),
            () => get(LL).mapEditor.settings.recording.title(),
        ),
        {
            type: "popover",
            anchor: "mapEditor.recording.rights",
            text: () => get(LL).onboarding.worldAdmin.recordingSettings.rights(),
        },
    ],
};
