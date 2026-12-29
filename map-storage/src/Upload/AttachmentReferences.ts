import path from "path";
import type { AreaDataProperty, EntityDataProperty, WAMFileFormat } from "@workadventure/map-editor";
import { getUploadedFileFormat } from "@workadventure/map-editor";
import { UploadedFileKind } from "@workadventure/messages";
import { decodeServedPath, decodeStoragePath } from "../Services/PathMapper";

export function uploadedFile(property: AreaDataProperty | EntityDataProperty) {
    switch (property.type) {
        case "openFile":
            return { name: property.name, kind: UploadedFileKind.Document, link: property.link };
        case "playAudio":
            return { name: property.audioName, kind: UploadedFileKind.Sound, link: property.audioLink };
        default:
            return undefined;
    }
}

export function uploadPath(fileName: string, propertyId: string, kind: UploadedFileKind): string {
    if (/[/\\]/.test(propertyId)) throw new Error(`Invalid property id: ${propertyId}`);
    const format = getUploadedFileFormat(kind);
    const { name, ext } = path.parse(fileName);
    if (!format?.extensions.test(ext)) throw new Error(`Unsupported file "${fileName}" for kind ${kind}`);
    return `${format.folder}/${name}-${propertyId}${ext}`;
}

export function ownedUploads(wam: WAMFileFormat, tenant: string): Set<string> {
    const paths = new Set<string>();
    for (const item of [...wam.areas, ...Object.values(wam.entities)]) {
        for (const property of item.properties ?? []) {
            const file = uploadedFile(property);
            if (!file?.name) continue;
            try {
                paths.add(tenant + uploadPath(file.name, property.id, file.kind));
            } catch {
                // Legacy maps may have names that the upload service never accepted.
            }
        }
    }
    return paths;
}

/** The file that downloads serve for a link, and the one it names when its "+" is meant literally. */
function linkedPaths(link: string): string[] {
    try {
        const { pathname } = new URL(link, "https://maps.invalid/");
        return [decodeServedPath(pathname), decodeStoragePath(pathname)].map((served) => path.posix.normalize(served));
    } catch {
        // Not a link that the storage could serve.
        return [];
    }
}

export function preserveUploads(wam: WAMFileFormat, tenant: string, pending: Set<string>) {
    if (!pending.size) return;
    for (const path of ownedUploads(wam, tenant)) pending.delete(path);
    // Older copies may still link to the original file under a different property ID.
    for (const item of [...wam.areas, ...Object.values(wam.entities)]) {
        for (const property of item.properties ?? []) {
            if (!pending.size) return;
            const file = uploadedFile(property);
            if (!file?.link) continue;
            for (const pathname of linkedPaths(file.link)) {
                // Uploads sit in a folder of two segments, under whatever prefix the link was served from.
                pending.delete(tenant + pathname.split("/").slice(-3).join("/"));
            }
        }
    }
}

// A successful upload or copy supersedes pending removals from any map in its tenant.
export const pendingAttachmentRemovals = new Map<string, Set<string>>();
