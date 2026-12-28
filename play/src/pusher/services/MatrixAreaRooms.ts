import pLimit from "p-limit";

interface Presence {
    tabs: number;
    moderators: number;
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
