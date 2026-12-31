import path from "path";
import type { AreaDataProperty, EntityDataProperty } from "@workadventure/map-editor";
import type { UploadFileMessage, UploadedFileKind } from "@workadventure/messages";
import { fileSystem } from "../fileSystem";
import { pendingAttachmentRemovals, uploadedFile, uploadPath } from "../Upload/AttachmentReferences";
import { deletionLocks } from "../Upload/MatrixRoomReferences";
import { mapPathUsingDomain } from "./PathMapper";

export class CustomFileService {
    private readonly hostname: string;

    constructor(hostname: string) {
        this.hostname = hostname;
    }

    public async uploadFile(uploadFileMessage: UploadFileMessage) {
        const { name, propertyId, kind, file } = uploadFileMessage;
        const mapPath = this.getFilePath(name, propertyId, kind);
        console.info("Uploading file to: ", mapPath);
        await this.write(mapPath, () => fileSystem.writeByteArrayAsFile(mapPath, file));
    }

    public async deleteFile(property: AreaDataProperty | EntityDataProperty) {
        const file = uploadedFile(property);
        if (!file?.name) {
            throw new Error("Property is missing name. Can't find file to delete.");
        }
        await fileSystem.deleteFiles(this.getFilePath(file.name, property.id, file.kind));
    }

    /**
     * A copied property still links to the file uploaded for the property it was copied from (files are named
     * after the property id). Gives it its own copy of that file, so that deleting or replacing one of them
     * leaves the other alone. Returns the link to the copy, or undefined if the property already owns its file.
     */
    public async copySharedFile(property: AreaDataProperty | EntityDataProperty): Promise<string | undefined> {
        const copy = this.sharedCopy(property);
        if (!copy) {
            return undefined;
        }
        await this.write(copy.to, () => fileSystem.copy(copy.from, copy.to));
        return copy.link;
    }

    /** The copy that copySharedFile makes for this property, if any. */
    public sharedCopy(
        property: AreaDataProperty | EntityDataProperty,
    ): { from: string; to: string; link: string } | undefined {
        const file = uploadedFile(property);
        const link = file?.link;
        if (!file?.name || !link) {
            return undefined;
        }
        const { name, ext } = path.parse(file.name);
        const url = new URL(link);
        const linkedFileName = decodeURIComponent(path.posix.basename(url.pathname));
        if (!linkedFileName.startsWith(`${name}-`) || !linkedFileName.endsWith(ext)) {
            return undefined;
        }
        const linkedPropertyId = linkedFileName.slice(name.length + 1, linkedFileName.length - ext.length);
        if (linkedPropertyId === property.id) {
            return undefined;
        }
        const from = this.getFilePath(file.name, linkedPropertyId, file.kind);
        const to = this.getFilePath(file.name, property.id, file.kind);
        url.pathname =
            url.pathname.slice(0, url.pathname.lastIndexOf("/") + 1) +
            encodeURIComponent(`${name}-${property.id}${ext}`);
        return { from, to, link: url.toString() };
    }

    private getFilePath(fileName: string, propertyId: string, kind: UploadedFileKind): string {
        return mapPathUsingDomain(uploadPath(fileName, propertyId, kind), this.hostname);
    }

    private async write(destination: string, write: () => Promise<void>) {
        await deletionLocks.waitForLock(mapPathUsingDomain("/", this.hostname), async () => {
            await write();
            for (const pending of pendingAttachmentRemovals.values()) pending.delete(destination);
        });
    }
}
