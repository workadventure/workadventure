import pLimit from "p-limit";
import { updateAreaRoom } from "./MatrixAreaRooms";
import { matrixProvider } from "./MatrixProvider";

/** One logical socket keeps its memberships across transport replacement. */
export class ChatRoomAreas {
    private readonly run = pLimit(1);
    private readonly invited = new Map<string, { chatID: string; moderator: boolean }>();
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
        const { chatID, moderator } = membership;
        await updateAreaRoom(roomID, async (members) => {
            const presence = members.get(chatID);
            if (!presence) return;
            presence.tabs--;
            if (moderator) presence.moderators--;
            if (!presence.moderators && presence.restorePower) {
                try {
                    await presence.restorePower();
                    presence.restorePower = undefined;
                } catch (error) {
                    console.error("Could not restore area permissions", error);
                }
            }
            if (!presence.tabs) {
                if (!presence.restorePower) members.delete(chatID);
                await matrixProvider.kickUserFromRoom(chatID, roomID).catch((error) => console.error(error));
            }
        });
    }
}
