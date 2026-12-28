import deepEqual from "fast-deep-equal";

/**
 * The properties to show once the area changed (`saved`), without losing what the user is typing. A field is saved
 * when it loses the focus, and meanwhile another property's save comes back as a new copy of the whole area. A
 * property the area still holds as the panel last read it (`lastRead`) keeps the panel's copy (`shown`); the others
 * (the one just saved, an undo, another editor's change) are taken from the area.
 */
export function keepUnsavedEdits<T extends { id: string }>(saved: T[], lastRead: T[], shown: T[]): T[] {
    return saved.map((property) => {
        const before = lastRead.find((candidate) => candidate.id === property.id);
        const current = shown.find((candidate) => candidate.id === property.id);
        return before && current && deepEqual(before, property) ? current : structuredClone(property);
    });
}

/**
 * Whether saving `edited` over `saved` changes nothing. They are compared as the map stores them, in JSON: a key set
 * to undefined is the same as a missing key.
 */
export function isUnchanged(saved: object, edited: object): boolean {
    return deepEqual(JSON.parse(JSON.stringify(saved)), JSON.parse(JSON.stringify(edited)));
}
