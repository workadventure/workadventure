import { Metadata } from "@grpc/grpc-js";
import type { RoomsList } from "@workadventure/messages";
import { localWamKey } from "../../common/localWamKey";
import { apiClientRepository } from "./ApiClientRepository";

export async function liveRoomCounts(maxMessageSize: number): Promise<Map<string, number>> {
    const backs = await apiClientRepository.getAllClients(maxMessageSize);
    const deadline = Date.now() + 1000;
    const results = await Promise.allSettled(
        backs.map(
            (back) =>
                new Promise<RoomsList>((resolve, reject) => {
                    back.getRooms({}, new Metadata(), { deadline }, (error, result) =>
                        error ? reject(error) : resolve(result),
                    );
                }),
        ),
    );

    const rooms = new Map<string, number>();
    for (const result of results) {
        if (result.status === "rejected") {
            console.warn("A back server failed to list its rooms", result.reason);
            continue;
        }
        for (const room of result.value.roomDescription) {
            rooms.set(room.roomId, room.nbUsers);
        }
    }
    return rooms;
}

export async function localWorldTargets(
    sender: string,
    listedRooms: string[],
    maxMessageSize: number,
): Promise<string[]> {
    const origin = new URL(sender).origin;
    const keys = new Set(listedRooms.map((room) => localWamKey(URL.parse(room), origin)));
    keys.delete(undefined);
    if (!keys.size) {
        return [];
    }
    // The back indexes rooms by the exact URL used to join, including legacy spellings.
    const rooms = await liveRoomCounts(maxMessageSize);
    return Array.from(rooms.keys()).filter((room) => keys.has(localWamKey(URL.parse(room), origin)));
}
