import type { AreaDataProperty, EntityDataProperty } from "@workadventure/map-editor";

// The live map may already include later edits. Keep the original sources in history for redo.
export function mergeServerProperties<T extends AreaDataProperty | EntityDataProperty>(
    current: T[] | undefined,
    sent: T[] | undefined,
    received: T[],
): T[] | undefined {
    if (!current || !sent) {
        return undefined;
    }
    const properties = current.map((property) => {
        const before = sent.find((p) => p.id === property.id);
        const after = received.find((p) => p.id === property.id);
        if (
            property.type === "openFile" &&
            before?.type === "openFile" &&
            after?.type === "openFile" &&
            property.link === before.link &&
            before.link !== after.link
        ) {
            return { ...property, link: after.link };
        }
        if (
            property.type === "playAudio" &&
            before?.type === "playAudio" &&
            after?.type === "playAudio" &&
            property.audioLink === before.audioLink &&
            before.audioLink !== after.audioLink
        ) {
            return { ...property, audioLink: after.audioLink };
        }
        if (
            property.type === "matrixRoomPropertyData" &&
            before?.type === "matrixRoomPropertyData" &&
            after?.type === "matrixRoomPropertyData" &&
            property.serverData?.matrixRoomId === before.serverData?.matrixRoomId &&
            after.serverData?.matrixRoomId !== undefined
        ) {
            return { ...property, serverData: after.serverData };
        }
        return property;
    });
    return properties.some((property, index) => property !== current[index]) ? properties : undefined;
}
