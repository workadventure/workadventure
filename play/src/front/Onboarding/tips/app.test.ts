import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { writable } from "svelte/store";
import { AvailabilityStatus } from "@workadventure/messages";
import { decide, newState } from "../onboardingRules";
import type { OnboardingContext, OnboardingItem, OnboardingState } from "../onboardingRules";

type Stores = Record<
    "room" | "focus" | "held" | "notifications" | "unread" | "free" | "profileMenuClosed",
    ReturnType<typeof writable<unknown>>
>;
const stores = vi.hoisted(() => ({}) as Stores);
const settings = vi.hoisted(() => ({ keepCamera: false, starts: 3, desktopUrl: "https://workadventu.re/download/" }));
vi.mock("../../../i18n/i18n-svelte", () => ({ LL: writable({}) }));
vi.mock("../../Connection/LocalUserStore", () => ({
    localUserStore: { getCameraPrivacySettings: () => settings.keepCamera, countStart: () => settings.starts },
}));
vi.mock("../../Connection/Room", () => ({ Room: { DEFAULT_CAMERA_PRIVACY_SETTINGS: false } }));
vi.mock("../../Stores/CurrentRoomStore", () => ({ currentRoomStore: (stores.room = writable<unknown>()) }));
vi.mock("../../Stores/FocusStore", () => ({ focusStore: (stores.focus = writable<unknown>(true)) }));
vi.mock("../../Stores/HeldMediaStore", () => ({ heldMediaStore: (stores.held = writable<unknown>({})) }));
vi.mock("../../Stores/BrowserNotificationStore", () => ({
    browserNotificationStore: (stores.notifications = writable<unknown>()),
}));
vi.mock("../../Chat/Stores/UnreadMessagesCountStore", () => ({
    matrixUnreadMessagesCountStore: (stores.unread = writable<unknown>(0)),
}));
vi.mock("../../Utils/PwaInstallEligibility", () => ({ desktopAppDownloadUrl: () => settings.desktopUrl }));
vi.mock("./presence", () => ({
    free: (stores.free = writable<unknown>()),
    freeProfileMenuClosed: (stores.profileMenuClosed = writable<unknown>()),
}));

const { awayModeTip, blockAmbientTip, desktopTip, notificationsTip } = await import("./app");

/** Why the tip starts or not, for someone who has come for 40 days and used these. */
function reason(tip: OnboardingItem, used: string[] = [], days = 40, items: OnboardingState["items"] = {}) {
    const ctx: OnboardingContext = {
        now: new Date(2026, 11, 4, 12, 0),
        tags: [],
        isGuest: false,
        isTouch: false,
        quietPeriodMinutes: 60,
        startDelayOver: true,
        anchorVisible: () => true,
    };
    const state = { ...newState(new Date(2026, 11, 4 - days)), used, items };
    return decide([tip], state, ctx).reasons[tip.id];
}

let now = 0;
beforeEach(() => {
    now += 3_600_000;
    vi.spyOn(Date, "now").mockImplementation(() => now);
    vi.stubGlobal("Notification", { permission: "default" });
    settings.keepCamera = false;
    stores.free.set(true);
    stores.profileMenuClosed.set(true);
    stores.notifications.set(false);
});
afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

/** The user leaves for another window and comes back: away mode held the camera (or `status`) meanwhile. */
function awayAndBack(status = AvailabilityStatus.AWAY) {
    stores.held.set({ camera: true, microphone: false, status });
    stores.held.set({ camera: false, microphone: false, status: AvailabilityStatus.ONLINE });
}

/** The user leaves for another window, `messages` arrive meanwhile, and they come back. */
function leaveAndComeBack(messages: number) {
    stores.focus.set(false);
    stores.unread.update((count) => (count as number) + messages);
    stores.focus.set(true);
}

describe("app tips", () => {
    it("about away mode starts when the user comes back and their camera had turned off, from day 1", () => {
        expect(reason(awayModeTip)).toBe("startWhen");
        awayAndBack();
        expect(reason(awayModeTip, [], 0)).toBe("tooEarly");
        expect(reason(awayModeTip)).toBe("starts");
        // The moment passes.
        now += 120_000;
        expect(reason(awayModeTip)).toBe("startWhen");
    });

    it("about away mode is not for a camera held by another status, or kept on", () => {
        awayAndBack(AvailabilityStatus.BUSY);
        expect(reason(awayModeTip)).toBe("startWhen");
        awayAndBack();
        settings.keepCamera = true;
        expect(reason(awayModeTip)).toBe("startWhen");
        settings.keepCamera = false;
        expect(reason(awayModeTip, ["settings.awayCamera"])).toBe("used");
    });

    it("about notifications starts when messages arrived while the user was away, from day 3", () => {
        leaveAndComeBack(0);
        expect(reason(notificationsTip)).toBe("startWhen");
        leaveAndComeBack(2);
        expect(reason(notificationsTip, [], 2)).toBe("tooEarly");
        expect(reason(notificationsTip)).toBe("starts");
        stores.notifications.set(true);
        expect(reason(notificationsTip)).toBe("doneAlready");
    });

    it("about notifications is not for a browser that cannot notify, or that the user told not to", () => {
        leaveAndComeBack(1);
        vi.stubGlobal("Notification", { permission: "denied" });
        expect(reason(notificationsTip)).toBe("startWhen");
        vi.stubGlobal("Notification", undefined);
        expect(reason(notificationsTip)).toBe("startWhen");
    });

    it("about the music of a map starts on its volume from day 2, out of a conversation, until the user changes it", () => {
        expect(blockAmbientTip.when?.onAnchor).toBe("actionBar.musicVolume");
        expect(reason(blockAmbientTip, [], 1)).toBe("tooEarly");
        expect(reason(blockAmbientTip, [], 2)).toBe("starts");
        expect(reason(blockAmbientTip, ["actionBar.musicVolume"])).toBe("used");
        stores.free.set(false);
        expect(reason(blockAmbientTip)).toBe("startWhen");
    });

    it("about the desktop app is for a computer that can install it, from day 1 and the 3rd start", () => {
        expect(reason(desktopTip, [], 0)).toBe("tooEarly");
        expect(reason(desktopTip, [], 1)).toBe("starts");
        expect(reason(desktopTip, ["desktopApp"])).toBe("used");
        stores.room.set({ bypassApp: true });
        expect(reason(desktopTip)).toBe("startWhen");
        stores.room.set(undefined);
        stores.free.set(false);
        expect(reason(desktopTip)).toBe("startWhen");
    });

    it("about the desktop app comes back 30 days, then 60 more, after it was closed", () => {
        // 4 December 2026, the day the checks run in `reason`.
        const closed = (daysAgo: number, times: number) => ({
            "wa.app.desktop": {
                status: "dismissed" as const,
                at: new Date(2026, 11, 4 - daysAgo, 12).toISOString(),
                times,
            },
        });
        expect(reason(desktopTip, [], 40, closed(29, 1))).toBe("seen");
        expect(reason(desktopTip, [], 40, closed(30, 1))).toBe("starts");
        expect(reason(desktopTip, [], 40, closed(59, 2))).toBe("seen");
        expect(reason(desktopTip, [], 400, closed(60, 2))).toBe("starts");
        expect(reason(desktopTip, [], 400, closed(300, 3))).toBe("seen");
    });

    it("about the desktop app waits for the 3rd start in this browser", async () => {
        vi.resetModules();
        settings.starts = 2;
        const { desktopTip: tip } = await import("./app");
        expect(reason(tip)).toBe("startWhen");
        settings.starts = 3;
    });
});
