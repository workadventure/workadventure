import pLimit from "p-limit";
import type { matrixProvider } from "./MatrixProvider";

export interface Presence {
    tabs: number;
    moderators: number;
    pendingKick?: boolean;
    retry?: ReturnType<typeof setTimeout>;
    restorePower?: () => Promise<void>;
}

class AreaRoom {
    readonly members = new Map<string, Presence>();
    readonly run = pLimit(1);
    pending = 0;
}

const rooms = new Map<string, AreaRoom>();

// Membership is per account, and each power-level write replaces the entire room event.
export async function updateAreaRoom(roomID: string, change: (members: Map<string, Presence>) => Promise<void>) {
    const room = rooms.get(roomID) ?? new AreaRoom();
    rooms.set(roomID, room);
    room.pending++;
    try {
        await room.run(() => change(room.members));
    } finally {
        room.pending--;
        if (!room.pending && !room.members.size) {
            rooms.delete(roomID);
        }
    }
}

export async function finishDeparture(
    matrix: Pick<typeof matrixProvider, "kickUserFromRoom" | "membershipState">,
    roomID: string,
    chatID: string,
): Promise<boolean> {
    try {
        await matrix.kickUserFromRoom(chatID, roomID);
        return true;
    } catch (error) {
        const state = await matrix.membershipState(chatID, roomID).catch(() => undefined);
        if (state === "leave" || state === "ban") return true;
        console.error("Matrix departure pending", error);
        return false;
    }
}
