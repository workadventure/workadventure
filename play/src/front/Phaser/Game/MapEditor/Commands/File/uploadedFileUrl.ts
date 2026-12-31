import { UPLOADED_FILE_FORMATS, type UploadableFileKind } from "@workadventure/map-editor";

export function uploadedFileUrl(root: URL, kind: UploadableFileKind, name: string, propertyId: string): string {
    const dot = name.lastIndexOf(".");
    const filename = `${name.slice(0, dot)}-${propertyId}${name.slice(dot)}`;
    return new URL(`${UPLOADED_FILE_FORMATS[kind].folder}/${encodeURIComponent(filename)}`, root).toString();
}
