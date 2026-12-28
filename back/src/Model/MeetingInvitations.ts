import { randomUUID } from "node:crypto";
import type { User } from "./User";

const WINDOW_MS = 10 * 60 * 1000;
const MAX_PER_SENDER = 50;
const MAX_PER_RECIPIENT = 3;

type Tab = Pick<User, "id">;
type Invitation = { id: string; senderId: number };

export class MeetingInvitations {
    private readonly visible = new Map<number, Invitation>();
    private lastSweepMs = 0;
    private readonly sent = new Map<string, { at: number; recipient: string }[]>();

    public create(sender: Pick<User, "id" | "uuid" | "tags">, recipient: string, tabs: Set<Tab>): string | undefined {
        if (!sender.tags.includes("admin")) {
            const now = Date.now();
            const cutoff = now - WINDOW_MS;
            // A sender may never return. Sweep idle senders at most once per window.
            if (this.lastSweepMs <= cutoff) {
                for (const [uuid, log] of this.sent) {
                    if (log[log.length - 1].at <= cutoff) this.sent.delete(uuid);
                }
                this.lastSweepMs = now;
            }
            const recent = (this.sent.get(sender.uuid) ?? []).filter(({ at }) => at > cutoff);
            if (
                recent.length >= MAX_PER_SENDER ||
                recent.filter((entry) => entry.recipient === recipient).length >= MAX_PER_RECIPIENT
            ) {
                return undefined;
            }
            recent.push({ at: now, recipient });
            this.sent.set(sender.uuid, recent);
        }

        const invitation = { id: randomUUID(), senderId: sender.id };
        for (const tab of tabs) {
            if (tab.id !== sender.id) this.visible.set(tab.id, invitation);
        }
        return invitation.id;
    }

    // A response without an ID comes from a legacy client. It still needs a matching sender.
    public respond(
        responder: Tab,
        senders: Set<Tab>,
        message: { requestSenderUserUuid: string; invitationId?: string; accept: boolean },
    ): Invitation | undefined {
        const current = this.visible.get(responder.id);
        if (!current || (message.invitationId !== undefined && message.invitationId !== current.id)) return undefined;
        if (![...senders].some((sender) => sender.id === current.senderId)) return undefined;
        this.visible.delete(responder.id);
        if (message.accept) this.sent.delete(message.requestSenderUserUuid);
        return current;
    }

    public leave(tab: Tab): Map<number, string> {
        this.visible.delete(tab.id);
        const closed = new Map<number, string>();
        for (const [recipientId, invitation] of this.visible) {
            if (invitation.senderId !== tab.id) continue;
            this.visible.delete(recipientId);
            closed.set(recipientId, invitation.id);
        }
        return closed;
    }

    public dismiss(tab: Tab, invitationId: string): boolean {
        return this.visible.get(tab.id)?.id === invitationId && this.visible.delete(tab.id);
    }
}
