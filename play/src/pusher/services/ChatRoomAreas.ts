import pLimit from "p-limit";
import {
    finishDeparture,
    type Presence,
    SERVER_CHAT_ID,
    UnconfirmedInvitationError,
    updateAreaRoom,
} from "./MatrixAreaRooms";
import { matrixProvider } from "./MatrixProvider";

async function cleanupVisit(
    roomID: string,
    chatID: string,
    members: Map<string, Presence>,
    delay = 1000,
): Promise<void> {
    const presence = members.get(chatID);
    if (!presence) return;
    if (!presence.moderators && presence.restorePower) {
        try {
            await presence.restorePower();
            presence.restorePower = undefined;
        } catch (error) {
            console.error("Could not restore area permissions", error);
        }
    }
    if (presence.pendingKick) {
        presence.pendingKick = !(await finishDeparture(matrixProvider, roomID, chatID));
    }
    if (!presence.pendingKick && (presence.moderators || !presence.restorePower)) {
        if (!presence.tabs) members.delete(chatID);
        return;
    }
    if (!presence.retry) scheduleRetry(roomID, chatID, presence, delay);
}

function scheduleRetry(roomID: string, chatID: string, presence: Presence, delay: number): void {
    presence.retry = setTimeout(() => {
        updateAreaRoom(roomID, async (current) => {
            if (current.get(chatID) !== presence) return;
            presence.retry = undefined;
            await cleanupVisit(roomID, chatID, current, Math.min(delay * 2, 30000));
        }).catch((error) => console.error(error));
    }, delay);
    presence.retry.unref();
}

/** One logical socket keeps its memberships across transport replacement. */
export class ChatRoomAreas {
    private readonly run = pLimit(1);
    private readonly invited = new Map<
        string,
        { chatID: string; moderator: boolean; presence: Presence } | { chatID: string; leave: () => Promise<void> }
    >();
    private closed = false;

    /** `opens` tells whether the user's current map opens a chat room to them. */
    constructor(private readonly opens: (roomID: string) => Promise<boolean>) {}

    enter(roomID: string, chatID: string, admin: boolean): Promise<void> {
        return this.run(async () => {
            if (this.closed) {
                throw new Error("Chat session closed");
            }
            const allowed = await this.opens(roomID);
            if (allowed && this.invited.get(roomID)?.chatID === chatID) {
                return;
            }
            await this.remove(roomID);
            if (!allowed) {
                throw new Error("No area of this map opens this chat room to the user");
            }
            if (chatID === SERVER_CHAT_ID) {
                throw new Error("The Matrix server account cannot visit an area");
            }
            await matrixProvider.requireAreaRoom(roomID);
            if (matrixProvider.sharedAreas) {
                const leave = await matrixProvider.sharedAreas.enter(roomID, chatID, admin, () => this.closed);
                this.invited.set(roomID, { chatID, leave });
                return;
            }
            await updateAreaRoom(roomID, async (members) => {
                if (this.closed) {
                    throw new Error("Chat session closed");
                }
                let presence = members.get(chatID);
                // A failed restore survives the last tab. Never invite with a stale grant.
                if (presence && !presence.moderators && presence.restorePower) {
                    await presence.restorePower();
                    presence.restorePower = undefined;
                    if (this.closed) throw new Error("Chat session closed");
                }
                if (!presence?.tabs) {
                    try {
                        await matrixProvider.inviteUserToRoom(chatID, roomID);
                    } catch (error) {
                        if (error instanceof UnconfirmedInvitationError) {
                            const departure = { tabs: 0, moderators: 0, pendingKick: true };
                            members.set(chatID, departure);
                            scheduleRetry(roomID, chatID, departure, 1000);
                        }
                        throw error;
                    }
                    presence = { tabs: 0, moderators: 0 };
                    members.set(chatID, presence);
                }
                presence.tabs++;
                const moderator = admin && !this.closed;
                this.invited.set(roomID, { chatID, moderator, presence });
                if (moderator) {
                    presence.moderators++;
                    if (!presence.restorePower) {
                        try {
                            presence.restorePower = await matrixProvider.promoteUserToModerator(chatID, roomID);
                        } catch (error) {
                            console.error("Could not grant area moderation", error);
                        }
                    }
                }
            });
        });
    }

    leave(roomID: string): Promise<void> {
        return this.run(() => this.remove(roomID));
    }

    close(): Promise<void> {
        this.closed = true;
        return this.run(async () => {
            await Promise.all(Array.from(this.invited.keys(), (roomID) => this.remove(roomID)));
        });
    }

    private async remove(roomID: string): Promise<void> {
        const membership = this.invited.get(roomID);
        if (!membership) return;
        this.invited.delete(roomID);
        if ("leave" in membership) return membership.leave();
        const { chatID, moderator, presence } = membership;
        await updateAreaRoom(roomID, async (members) => {
            if (members.get(chatID) !== presence) return;
            presence.tabs--;
            if (moderator) presence.moderators--;
            presence.pendingKick = !presence.tabs;
            await cleanupVisit(roomID, chatID, members);
        });
    }
}
