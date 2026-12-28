// A /~/ inside an external map URL belongs to that map, even on a prefixed deployment.
export function localStorageRoomPath(url: URL): string | undefined {
    const storage = url.pathname.indexOf("/~/");
    const external = url.pathname.indexOf("/_/");
    if (storage < 0 || (external >= 0 && external < storage)) {
        return undefined;
    }
    return url.pathname.slice(storage + 3) || undefined;
}
