import { localStorageRoomPath } from "@workadventure/shared-utils/src/localStorageRoomPath";

export function localWamKey(url: URL | null, origin: string): string | undefined {
    if (!url || url.origin !== origin) {
        return undefined;
    }
    const path = localStorageRoomPath(url);
    if (!path) {
        return undefined;
    }
    // Match the storage key without turning an escaped slash into a directory boundary.
    const parts: string[] = [];
    for (const part of path.split("/")) {
        if (!part) {
            continue;
        }
        let decoded: string;
        try {
            decoded = decodeURIComponent(part);
        } catch {
            // The storage service treats malformed escapes as literal file names.
            decoded = part;
        }
        if (decoded.includes("/") || decoded.includes("\\") || decoded.includes("\0")) {
            return undefined;
        }
        parts.push(decoded);
    }
    const key = parts.join("/");
    return key.endsWith(".wam") && !path.endsWith("/") ? key : undefined;
}
