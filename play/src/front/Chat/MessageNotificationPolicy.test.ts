import { describe, expect, it } from "vitest";
import {
    NOISY_COUNT,
    planMessageNotification,
    recentNotifications,
    type IncomingMessage,
} from "./MessageNotificationPolicy";

const roomMessage: IncomingMessage = {
    chatVisible: false,
    roomDisplayed: false,
    muted: false,
    mentionsMe: false,
    direct: false,
};

describe("planMessageNotification", () => {
    it("signals nothing for the conversation on screen", () => {
        expect(
            planMessageNotification({ ...roomMessage, chatVisible: true, roomDisplayed: true, mentionsMe: true }),
        ).toEqual({ sound: false, toast: false, banner: false, browser: false });
    });

    it("keeps the toast and the sound while the chat is closed", () => {
        expect(planMessageNotification(roomMessage)).toEqual({
            sound: true,
            toast: true,
            banner: false,
            browser: true,
        });
    });

    it("only raises the unread count for a room message while the chat shows another conversation", () => {
        expect(planMessageNotification({ ...roomMessage, chatVisible: true })).toEqual({
            sound: false,
            toast: false,
            banner: false,
            browser: true,
        });
    });

    it.each([
        ["a mention", { mentionsMe: true }],
        ["a direct message", { direct: true }],
    ])("shows a banner with a sound for %s while the chat shows another conversation", (_, message) => {
        expect(planMessageNotification({ ...roomMessage, ...message, chatVisible: true })).toEqual({
            sound: true,
            toast: false,
            banner: true,
            browser: true,
        });
    });

    it("stays silent for a muted room, unless the message mentions the user", () => {
        expect(planMessageNotification({ ...roomMessage, muted: true, direct: true, chatVisible: true })).toEqual({
            sound: false,
            toast: false,
            banner: false,
            browser: false,
        });
        expect(
            planMessageNotification({ ...roomMessage, muted: true, mentionsMe: true, chatVisible: true }).banner,
        ).toBe(true);
    });
});

describe("recentNotifications", () => {
    /** How many notifications are in the window after one every `gap` ms, `count` times. */
    function inWindow(count: number, gap: number) {
        let times: number[] = [];
        for (let i = 0; i < count; i++) {
            times = recentNotifications(times, i * gap);
        }
        return times.length;
    }

    it("makes a conversation noisy with 5 notifications within a minute", () => {
        expect(inWindow(NOISY_COUNT, 14_000)).toBe(NOISY_COUNT);
    });

    it("forgets the notifications older than a minute", () => {
        expect(inWindow(20, 16_000)).toBeLessThan(NOISY_COUNT);
    });
});
