/** A message shown over the mini window when it arrives, as the app's toast over the map. */
export type MiniWindowPreview = {
    conversationId: string;
    kind: "nearby" | "direct" | "room";
    conversationName: string;
    senderName: string;
    body: string;
    mentionsMe: boolean;
};

export interface IncomingMiniWindowMessage {
    mine: boolean;
    /** When it was sent (ms). */
    sentAt: number;
    /** When the mini window opened (ms): what came before is history, not news. */
    since: number;
    /** Its conversation is the one open in the mini window. */
    visible: boolean;
    /** Its conversation is muted (a mention still gets through). */
    muted: boolean;
    mentionsMe: boolean;
    doNotDisturb: boolean;
}

/** Whether a message just received shows a preview: the in-app chat's rules (mute, do not disturb). */
export function shouldPreviewMessage(message: IncomingMiniWindowMessage): boolean {
    if (message.mine || message.visible || message.sentAt < message.since || message.doNotDisturb) {
        return false;
    }
    return !message.muted || message.mentionsMe;
}

/** The chat button's badge: the unread messages, red when one of them mentions the user. */
export function chatBadge(conversations: ReadonlyArray<{ unreadCount: number; highlightCount: number }>): {
    count: number;
    mention: boolean;
} {
    return {
        count: conversations.reduce((total, c) => total + Math.max(c.unreadCount, c.highlightCount), 0),
        mention: conversations.some((c) => c.highlightCount > 0),
    };
}
