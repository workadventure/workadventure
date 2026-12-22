import { beforeEach, describe, expect, it, vi } from "vitest";
import { writable } from "svelte/store";
import { decide, newState } from "../onboardingRules";
import type { OnboardingContext, OnboardingItem } from "../onboardingRules";

type Stores = Record<
    | "backgroundOn"
    | "backgroundSupported"
    | "group"
    | "scene"
    | "livekit"
    | "listener"
    | "speaker"
    | "camera"
    | "megaphone"
    | "mediaSettings"
    | "menu"
    | "others"
    | "handRaised"
    | "sharing"
    | "shortcuts",
    ReturnType<typeof writable<unknown>>
>;
const stores = vi.hoisted(() => ({}) as Stores);
const texts = vi.hoisted(() => ({
    follow: { text: ({ keys }: { keys: string }) => keys, textWithoutKey: () => "no key" },
    raiseHand: { text: () => "everyone", audience: () => "speaker" },
}));
const touch = vi.hoisted(() => ({ primaryTouchDevice: false }));
vi.mock("../../../i18n/i18n-svelte", () => ({
    LL: writable({
        menu: { shortcuts: { keyNames: { shift: () => "Shift" } } },
        onboarding: { conversation: texts },
    }),
}));
vi.mock("../../Stores/BackgroundTransformStore", () => ({
    backgroundProcessingEnabledStore: (stores.backgroundOn = writable<unknown>()),
    backgroundProcessingSupportedStore: (stores.backgroundSupported = writable<unknown>()),
}));
vi.mock("../../Stores/CurrentPlayerGroupStore", () => ({ currentPlayerGroupIdStore: (stores.group = writable()) }));
vi.mock("../../Stores/GameSceneStore", () => ({ gameSceneStore: (stores.scene = writable<unknown>()) }));
vi.mock("../../Stores/MediaStore", () => ({
    inLivekitStore: (stores.livekit = writable<unknown>()),
    isListenerStore: (stores.listener = writable<unknown>()),
    isSpeakerStore: (stores.speaker = writable<unknown>()),
    requestedCameraState: (stores.camera = writable<unknown>()),
}));
vi.mock("../../Stores/MegaphoneStore", () => ({
    requestedMegaphoneStore: (stores.megaphone = writable<unknown>()),
}));
vi.mock("../../Stores/MenuStore", () => ({
    mediaSettingsOpenStore: (stores.mediaSettings = writable<unknown>()),
    openedMenuStore: (stores.menu = writable<unknown>()),
}));
vi.mock("../../Stores/PeerStore", () => ({ videoStreamElementsStore: (stores.others = writable<unknown>()) }));
vi.mock("../../Stores/RaiseHandStore", () => ({ isHandRaisedStore: (stores.handRaised = writable<unknown>()) }));
vi.mock("../../Stores/ScreenSharingStore", () => ({
    requestedScreenSharingState: (stores.sharing = writable<unknown>()),
}));
vi.mock("../../Stores/ShortcutsStore", async (original) => ({
    ...(await original<object>()),
    shortcutsStore: (stores.shortcuts = writable<unknown>()),
}));
vi.mock("../../Touch/TouchScreenManager", () => ({ touchScreenManager: touch }));

const tips = await import("./conversation");
const { annotateTip, backgroundTip, followTip, inviteTip, lockBubbleTip, pictureInPictureTip } = tips;
const { miniWindowStatusTip, raiseHandTip, recordingTip } = tips;

/** Why the tip starts or not, for someone who has come for 40 days and used these. */
function reason(tip: OnboardingItem, used: string[] = [], days = 40) {
    const ctx: OnboardingContext = {
        now: new Date(2026, 10, 30, 12, 0),
        tags: [],
        isGuest: false,
        isTouch: false,
        quietPeriodMinutes: 60,
        startDelayOver: true,
        anchorVisible: () => true,
    };
    const state = { ...newState(new Date(2026, 10, 30 - days)), used };
    return decide([tip], state, ctx).reasons[tip.id];
}

/** The text of the first step. */
function text(tip: OnboardingItem) {
    const step = tip.steps[0];
    return step.type === "popover" ? step.text() : undefined;
}

const key = { code: "KeyF", label: "F", mod: false, alt: false, shift: false };

beforeEach(() => {
    // In a bubble of four, camera on.
    stores.backgroundOn.set(false);
    stores.backgroundSupported.set(true);
    stores.group.set(12);
    stores.scene.set({ room: { isChatOnlineListEnabled: true } });
    stores.livekit.set(false);
    stores.listener.set(false);
    stores.speaker.set(false);
    stores.camera.set(true);
    stores.megaphone.set(false);
    stores.mediaSettings.set(false);
    stores.menu.set(undefined);
    stores.others.set([{}, {}, {}]);
    stores.handRaised.set(false);
    stores.sharing.set(false);
    stores.shortcuts.set({ follow: key });
    touch.primaryTouchDevice = false;
});

describe("conversation tips", () => {
    it.each([
        [backgroundTip, 5],
        [inviteTip, 12],
        [annotateTip, 15],
        [recordingTip, 16],
        [raiseHandTip, 20],
        [followTip, 24],
    ])("$id starts from day %s", (tip, day) => {
        expect(reason(tip, [], day - 1)).toBe("tooEarly");
        expect(reason(tip, [], day)).toBe("starts");
    });

    it.each([backgroundTip, inviteTip, recordingTip, raiseHandTip, followTip, lockBubbleTip, pictureInPictureTip])(
        "$id does not start while the user presents",
        (tip) => {
            for (const store of [stores.sharing, stores.speaker, stores.megaphone]) {
                store.set(true);
                expect(reason(tip)).toBe("startWhen");
                store.set(false);
            }
            expect(reason(tip)).toBe("starts");
        },
    );

    it.each([backgroundTip, inviteTip, recordingTip, raiseHandTip, followTip, annotateTip])(
        "$id waits for the menus to be closed",
        (tip) => {
            stores.menu.set("profileMenu");
            expect(reason(tip)).toBe("startWhen");
            stores.menu.set(undefined);
            stores.mediaSettings.set(true);
            expect(reason(tip)).toBe("startWhen");
        },
    );

    it("about annotations also starts for whoever shares their screen, not for who is on stage", () => {
        stores.sharing.set(true);
        expect(reason(annotateTip)).toBe("starts");
        stores.speaker.set(true);
        expect(reason(annotateTip)).toBe("startWhen");
    });

    it.each([
        [backgroundTip, "settings.background.opened"],
        [inviteTip, "participantMenu.invite"],
        [annotateTip, "meeting.annotation.started"],
        [recordingTip, "recording.started"],
        [raiseHandTip, "meeting.hand.toggled"],
        [followTip, "user.follow_requested"],
    ])("$id is skipped by a use of the feature", (tip, used) => {
        expect(reason(tip, [used])).toBe("used");
    });

    it("about the hand and the recording need people around", () => {
        stores.others.set([{}, {}]);
        expect(reason(raiseHandTip)).toBe("startWhen");
        expect(reason(recordingTip)).toBe("starts");
        stores.others.set([{}]);
        expect(reason(recordingTip)).toBe("startWhen");
        // In an audience, the user only sees who is on stage.
        stores.listener.set(true);
        expect(reason(raiseHandTip)).toBe("starts");
    });

    it("about the hand waits for a hand down, and tells an audience who sees it", () => {
        stores.handRaised.set(true);
        expect(reason(raiseHandTip)).toBe("startWhen");
        expect(text(raiseHandTip)).toBe("everyone");
        stores.listener.set(true);
        expect(text(raiseHandTip)).toBe("speaker");
    });

    it.each([
        ["without a camera", "camera", false],
        ["in an audience", "listener", true],
        ["with a background on", "backgroundOn", true],
        ["on a device that cannot run the effects", "backgroundSupported", false],
    ] as const)("about the background does not start %s", (_, store, value) => {
        stores[store].set(value);
        expect(reason(backgroundTip)).toBe("startWhen");
    });

    it("about invitations needs a bubble or a meeting room, and the user list", () => {
        stores.group.set(undefined);
        expect(reason(inviteTip)).toBe("startWhen");
        stores.livekit.set(true);
        expect(reason(inviteTip)).toBe("starts");
        stores.scene.set({ room: { isChatOnlineListEnabled: false } });
        expect(reason(inviteTip)).toBe("notInAudience");
    });

    it("about the mini window needs the desktop app and a conversation, off stage", () => {
        vi.stubGlobal("window", {});
        expect(reason(miniWindowStatusTip)).toBe("notInAudience");
        vi.stubGlobal("window", { WAD: { desktop: true } });
        expect(reason(miniWindowStatusTip, [], 2)).toBe("tooEarly");
        expect(reason(miniWindowStatusTip, [], 3)).toBe("starts");
        expect(reason(miniWindowStatusTip, ["miniWindow.status"])).toBe("used");
        stores.sharing.set(true);
        expect(reason(miniWindowStatusTip)).toBe("startWhen");
        stores.sharing.set(false);
        stores.group.set(undefined);
        expect(reason(miniWindowStatusTip)).toBe("startWhen");
        vi.unstubAllGlobals();
    });

    it("about following names the user's own key, if there is one to press", () => {
        expect(text(followTip)).toBe("<kbd>F</kbd>");
        stores.shortcuts.set({ follow: { ...key, label: "<", shift: true } });
        expect(text(followTip)).toBe("<kbd>Shift</kbd> + <kbd>&#60;</kbd>");
        stores.shortcuts.set({ follow: null });
        expect(text(followTip)).toBe("no key");
        stores.shortcuts.set({ follow: key });
        touch.primaryTouchDevice = true;
        expect(text(followTip)).toBe("no key");
    });
});
