import type { AreaDataProperties } from "@workadventure/map-editor";

/**
 * Only the resource hook assigns a Matrix room. A submitted room ID stands when it is the one already stored for that
 * property. Otherwise the stored server data, if any, takes its place: an undo or an outdated editor can send an old
 * ID, and the rest of its edit is still wanted. Returns whether a property changed.
 */
export function keepAssignedChatRooms(stored: AreaDataProperties, submitted: AreaDataProperties): boolean {
    let changed = false;
    for (const property of submitted) {
        if (property.type !== "matrixRoomPropertyData" || !property.serverData?.matrixRoomId) continue;
        const previous = stored.find((candidate) => candidate.id === property.id);
        const assigned =
            previous?.type === "matrixRoomPropertyData" && previous.resourceUrl === property.resourceUrl
                ? previous.serverData
                : undefined;
        if (assigned?.matrixRoomId === property.serverData.matrixRoomId) continue;
        if (assigned) {
            property.serverData = structuredClone(assigned);
        } else {
            delete property.serverData;
        }
        changed = true;
    }
    return changed;
}
