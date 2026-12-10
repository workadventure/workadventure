import { describe, expect, it } from "vitest";

import {
    chatBadge,
    shouldPreviewMessage,
    type IncomingMiniWindowMessage,
} from "../../../../src/front/Components/Video/PictureInPicture/miniWindowMessagePreview";

const message = (extra: Partial<IncomingMiniWindowMessage> = {}): IncomingMiniWindowMessage => ({
    mine: false,
    sentAt: 2000,
    since: 1000,
    visible: false,
    muted: false,
    mentionsMe: false,
    doNotDisturb: false,
    ...extra,
});

describe("shouldPreviewMessage", () => {
    it("previews a message from someone else", () => {
        expect(shouldPreviewMessage(message())).toBe(true);
    });

    it("does not preview the user's own message, nor the conversation on screen", () => {
        expect(shouldPreviewMessage(message({ mine: true }))).toBe(false);
        expect(shouldPreviewMessage(message({ visible: true }))).toBe(false);
    });

    it("does not preview what was sent before the mini window opened", () => {
        expect(shouldPreviewMessage(message({ sentAt: 999 }))).toBe(false);
    });

    it("lets only mentions through a muted conversation", () => {
        expect(shouldPreviewMessage(message({ muted: true }))).toBe(false);
        expect(shouldPreviewMessage(message({ muted: true, mentionsMe: true }))).toBe(true);
    });

    it("previews nothing in do not disturb, mentions included", () => {
        expect(shouldPreviewMessage(message({ doNotDisturb: true, mentionsMe: true }))).toBe(false);
    });
});

describe("chatBadge", () => {
    it("adds the bubble's unread messages to the app's Matrix count", () => {
        expect(chatBadge(0, [])).toEqual({ count: 0, mention: false });
        expect(
            chatBadge(3, [
                { kind: "nearby", unreadCount: 2, highlightCount: 0 },
                { kind: "direct", unreadCount: 3, highlightCount: 0 },
            ]),
        ).toEqual({ count: 5, mention: false });
    });

    it("turns red when a conversation has an unread mention", () => {
        expect(chatBadge(1, [{ kind: "room", unreadCount: 1, highlightCount: 1 }])).toEqual({
            count: 1,
            mention: true,
        });
        expect(chatBadge(0, [{ kind: "nearby", unreadCount: 1, highlightCount: 1 }])).toEqual({
            count: 1,
            mention: true,
        });
    });
});
