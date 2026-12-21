import { beforeEach, describe, expect, it, vi } from "vitest";
import { writable } from "svelte/store";
import { decide, newState } from "../onboardingRules";
import type { OnboardingContext, OnboardingItem } from "../onboardingRules";

type Stores = Record<
    "free" | "notPresenting" | "matrix" | "signedIn" | "sidePanel" | "selectedRoom",
    ReturnType<typeof writable<unknown>>
>;
const stores = vi.hoisted(() => ({}) as Stores);
vi.mock("../../../i18n/i18n-svelte", () => ({
    LL: writable({ onboarding: { chat: { add: { text: () => "room", bubble: () => "bubble" } } } }),
}));
vi.mock("../../Stores/MenuStore", () => ({ userIsConnected: (stores.signedIn = writable<unknown>()) }));
vi.mock("../../Stores/ChatStore", () => ({ isMatrixChatEnabledStore: (stores.matrix = writable<unknown>()) }));
vi.mock("../../Chat/Stores/RoomSidePanelStore", () => ({
    roomSidePanelStore: (stores.sidePanel = writable<unknown>()),
}));
vi.mock("../../Chat/Stores/SelectRoomStore", () => ({
    selectedRoomStore: (stores.selectedRoom = writable<unknown>()),
}));
vi.mock("./presence", () => ({ free: (stores.free = writable<unknown>()) }));
vi.mock("./conversation", () => ({ notPresenting: (stores.notPresenting = writable<unknown>()) }));

const { addTip, createRoomTip, directMessageTip, invitationTip, inviteMembersTip, muteTip, phoneTip, wokaMessageTip } =
    await import("./chat");
const matrixTips = [directMessageTip, wokaMessageTip, createRoomTip, muteTip, inviteMembersTip, phoneTip];

/** Why the tip starts or not, for someone who has come for 40 days and used these. */
function reason(tip: OnboardingItem, used: string[] = [], days = 40, isTouch = false) {
    const ctx: OnboardingContext = {
        now: new Date(2026, 11, 3, 12, 0),
        tags: [],
        isGuest: false,
        isTouch,
        quietPeriodMinutes: 60,
        startDelayOver: true,
        anchorVisible: () => true,
    };
    const state = { ...newState(new Date(2026, 11, 3 - days)), used };
    return decide([tip], state, ctx).reasons[tip.id];
}

/** The text of a step. */
function text(tip: OnboardingItem, index: number) {
    const step = tip.steps[index];
    return step.type === "popover" ? step.text() : undefined;
}

beforeEach(() => {
    // Signed in with the Matrix chat, free.
    stores.free.set(true);
    stores.notPresenting.set(true);
    stores.matrix.set(true);
    stores.signedIn.set(true);
    stores.sidePanel.set({ isOpen: false });
    stores.selectedRoom.set({ id: "!room:matrix" });
});

describe("chat tips", () => {
    it.each([
        [addTip, 3],
        [directMessageTip, 5],
        [wokaMessageTip, 5],
        [muteTip, 4],
        [createRoomTip, 9],
        [inviteMembersTip, 15],
        [phoneTip, 20],
    ])("$id starts from day %s", (tip, day) => {
        expect(reason(tip, [], day - 1)).toBe("tooEarly");
        expect(reason(tip, [], day)).toBe("starts");
    });

    it.each([
        [addTip, "chat.addPanel"],
        [invitationTip, "chat.invitation"],
        // A conversation opened from either button skips both tips.
        [directMessageTip, "userList.message"],
        [directMessageTip, "wokaMenu.message"],
        [wokaMessageTip, "userList.message"],
        [wokaMessageTip, "wokaMenu.message"],
        [createRoomTip, "chat.createRoom"],
        [createRoomTip, "chat.createFolder"],
        [muteTip, "chat.mute"],
        [inviteMembersTip, "chat.invite"],
    ])("$id is skipped by a use of the feature", (tip, used) => {
        expect(reason(tip, [used])).toBe("used");
    });

    it.each([...matrixTips, invitationTip])("$id is only for someone signed in with the Matrix chat", (tip) => {
        stores.signedIn.set(false);
        expect(reason(tip)).toBe("notInAudience");
        stores.signedIn.set(true);
        stores.matrix.set(false);
        expect(reason(tip)).toBe("notInAudience");
    });

    it.each(matrixTips)("$id waits for a free user", (tip) => {
        stores.free.set(false);
        expect(reason(tip)).toBe("startWhen");
    });

    it("about the + also shows in the chat of a bubble, without the Matrix chat, but not while presenting", () => {
        stores.matrix.set(false);
        stores.free.set(false);
        expect(reason(addTip)).toBe("starts");
        stores.notPresenting.set(false);
        expect(reason(addTip)).toBe("startWhen");
    });

    it("about the + tells about the questions in the chat of a bubble only", () => {
        expect(text(addTip, 1)).toBe("room");
        stores.selectedRoom.set({ id: "proximity:some-space" });
        expect(text(addTip, 1)).toBe("bubble");
    });

    it("about an invitation starts from day 0, also in a bubble, but not while presenting", () => {
        stores.free.set(false);
        expect(reason(invitationTip, [], 0)).toBe("starts");
        stores.notPresenting.set(false);
        expect(reason(invitationTip, [], 0)).toBe("startWhen");
    });

    it.each([inviteMembersTip, muteTip])("$id waits for the side panel to be closed", (tip) => {
        stores.sidePanel.set({ isOpen: true });
        expect(reason(tip)).toBe("startWhen");
    });

    it("about the phone is not for a touch device", () => {
        expect(reason(phoneTip, [], 40, true)).toBe("notInAudience");
    });
});
