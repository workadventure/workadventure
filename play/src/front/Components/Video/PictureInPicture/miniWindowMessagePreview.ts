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

/**
 * The chat button's badge: the app's own count of unread Matrix messages (folders and invitations included), plus
 * the bubble's; red when a conversation has an unread mention.
 */
export function chatBadge(
    matrixUnread: number,
    conversations: ReadonlyArray<{ kind: string; unreadCount: number; highlightCount: number }>,
): { count: number; mention: boolean } {
    return {
        count: conversations.reduce(
            (total, c) => (c.kind === "nearby" ? total + Math.max(c.unreadCount, c.highlightCount) : total),
            matrixUnread,
        ),
        mention: conversations.some((c) => c.highlightCount > 0),
    };
}
