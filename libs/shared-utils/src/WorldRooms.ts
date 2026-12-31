/** Match a world URL without including a sibling host, port or path with the same text prefix. */
export function roomInWorld(world: string): (roomUrl: string) => boolean {
    if (!URL.canParse(world)) return () => false;
    const prefix = world.endsWith("/") ? world : world + "/";
    return (roomUrl) => roomUrl === world || roomUrl.startsWith(prefix);
}
