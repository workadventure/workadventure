import pLimit from "p-limit";
import { updateAreaRoom } from "./MatrixAreaRooms";
import { matrixProvider } from "./MatrixProvider";

function retryRestore(roomID: string, chatID: string, restore: () => Promise<void>, delay = 1000): void {
    setTimeout(() => {
        updateAreaRoom(roomID, async (members) => {
            const presence = members.get(chatID);
            if (!presence?.tabs || presence.moderators || presence.restorePower !== restore) return;
            try {
                await restore();
                presence.restorePower = undefined;
            } catch (error) {
                console.error("Could not restore area permissions", error);
                retryRestore(roomID, chatID, restore, Math.min(delay * 2, 30000));
            }
        }).catch((error) => console.error(error));
    }, delay);
}

/** One logical socket keeps its memberships across transport replacement. */
export class ChatRoomAreas {
    private readonly run = pLimit(1);
    private readonly invited = new Map<
        string,
        { chatID: string; moderator: boolean } | { chatID: string; leave: () => Promise<void> }
    >();
    private closed = false;

    enter(roomID: string, chatID: string, admin: boolean): Promise<void> {
        return this.run(async () => {
            if (this.closed) {
                throw new Error("Chat session closed");
            }
            if (this.invited.get(roomID)?.chatID === chatID) {
                return;
            }
            await this.remove(roomID);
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
                    if (!presence.tabs) members.delete(chatID);
                    if (this.closed) throw new Error("Chat session closed");
                }
                if (!presence?.tabs) {
                    await matrixProvider.inviteUserToRoom(chatID, roomID);
                    presence = { tabs: 0, moderators: 0 };
                    members.set(chatID, presence);
                }
                presence.tabs++;
                const moderator = admin && !this.closed;
                this.invited.set(roomID, { chatID, moderator });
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
        const { chatID, moderator } = membership;
        await updateAreaRoom(roomID, async (members) => {
            const presence = members.get(chatID);
            if (!presence) return;
            presence.tabs--;
            if (moderator) presence.moderators--;
            const restore = presence.restorePower;
            if (!presence.moderators && restore) {
                try {
                    await restore();
                    presence.restorePower = undefined;
                } catch (error) {
                    console.error("Could not restore area permissions", error);
                    if (moderator && presence.tabs) retryRestore(roomID, chatID, restore);
                }
            }
            if (!presence.tabs) {
                if (!presence.restorePower) members.delete(chatID);
                await matrixProvider.kickUserFromRoom(chatID, roomID).catch((error) => console.error(error));
            }
        });
    }
}
