import pLimit from "p-limit";
import { matrixProvider } from "./MatrixProvider";

/** One logical socket keeps its memberships across transport replacement. */
export class ChatRoomAreas {
    private readonly run = pLimit(1);
    private readonly invited = new Map<string, string>();
    private closed = false;

    enter(roomID: string, chatID: string, admin: boolean): Promise<void> {
        return this.run(async () => {
            if (this.closed) {
                throw new Error("Chat session closed");
            }
            if (this.invited.get(roomID) === chatID) {
                return;
            }
            await this.remove(roomID);
            await matrixProvider.inviteUserToRoom(chatID, roomID);
            this.invited.set(roomID, chatID);
            if (admin && !this.closed) {
                await matrixProvider.promoteUserToModerator(chatID, roomID).catch((error) => console.error(error));
            }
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
        const chatID = this.invited.get(roomID);
        if (chatID) {
            this.invited.delete(roomID);
            await matrixProvider.kickUserFromRoom(chatID, roomID).catch((error) => console.error(error));
        }
    }
}
