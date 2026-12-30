import path from "path";
import type { AreaData, EntityDataProperty, EntityPermissions, WAMFileFormat } from "@workadventure/map-editor";
import { WAMFileFormat as WamSchema } from "@workadventure/map-editor";
import { wamFileMigration } from "@workadventure/map-editor/src/Migrations/WamFileMigration";
import type { UploadFileMessage } from "@workadventure/messages";
import { UploadedFileKind } from "@workadventure/messages";
import pLimit from "p-limit";
import { fileSystem } from "../fileSystem";
import { uploadedFile, uploadPath } from "../Upload/AttachmentReferences";
import type { LoadedMaps } from "../Upload/MatrixRoomReferences";
import { CustomFileService } from "./CustomFileService";
import { decodeServedPath, mapPathUsingDomain, mapPathUsingDomainWithPrefix } from "./PathMapper";

type FileCheck = { access: "attach" | "replace"; key: string };
type FileProperty = Parameters<typeof uploadedFile>[0];

interface Editor {
    userUUID: string;
    tags: string[];
    permissions: EntityPermissions;
}

/**
 * An editor of a few areas may attach files to the entities placed there and upload new ones. What a file already
 * belongs to decides whether they may read it into an attachment or replace it.
 */
export class FileRights {
    constructor(
        private readonly mapKey: string,
        private readonly mapUrl: URL,
        private readonly wam: WAMFileFormat,
        private readonly editor: Editor,
        private readonly maps: LoadedMaps,
    ) {}

    public async assertCanUpload({ name, propertyId, kind }: UploadFileMessage): Promise<void> {
        await this.assertAccess([{ access: "replace", key: this.storageKey(uploadPath(name, propertyId, kind)) }]);
    }

    /** Checks the files that the properties attach to an entity, except those it already had. */
    public async assertCanAttach(previous: EntityDataProperty[], properties: EntityDataProperty[]): Promise<void> {
        const files = new CustomFileService(this.mapUrl.hostname);
        const readable = new Set<string>();
        const replaceable = new Set<string>();
        for (const property of properties) {
            const copy = files.sharedCopy(property);
            if (uploadedFile(property)?.kind === UploadedFileKind.Document) {
                for (const key of [this.linkedKey(property), copy?.from])
                    if (key && this.isPrivate(key)) readable.add(key);
            }
            // Only an added property gets a copy.
            if (copy && !previous.some(({ id }) => id === property.id)) replaceable.add(copy.to);
        }
        const checks: FileCheck[] = [];
        for (const key of readable) {
            if (!previous.some((property) => this.opens(property, key))) checks.push({ access: "attach", key });
        }
        for (const key of replaceable) checks.push({ access: "replace", key });
        await this.assertAccess(checks);
    }

    private async assertAccess(checks: FileCheck[]): Promise<void> {
        // Other maps may change between commands. Index only the requested files, once per command.
        let used: Set<string> | undefined;
        for (const { access, key } of checks) {
            const allowed = this.allowedOnThisMap(access, key);
            if (allowed && access === "attach" && this.openedOnThisMap(key)) continue;
            if (allowed !== false) {
                // eslint-disable-next-line no-await-in-loop
                if (!(await fileSystem.exist(key))) continue;
                // eslint-disable-next-line no-await-in-loop
                used ??= await this.usedByOtherMaps(new Set(checks.map((check) => check.key)), key);
                if (!used.has(key)) continue;
            }
            throw new Error(`User ${this.editor.userUUID} is not allowed to ${access} the file ${key}`);
        }
    }

    /** Every area and entity using the file must allow it. Undefined when nothing on this map uses it. */
    private allowedOnThisMap(access: FileCheck["access"], key: string): boolean | undefined {
        const uses = (item: { properties?: FileProperty[] }) => item.properties?.some((p) => this.refers(p, key));
        const areas = this.wam.areas.filter(uses);
        const entities = Object.values(this.wam.entities).filter(uses);
        if (!areas.length && !entities.length) return undefined;
        if (access === "attach") return areas.every((area) => this.canReadFiles(area));
        // Changing the properties of an area takes the right to edit the map.
        return !areas.length && entities.every((entity) => this.editor.permissions.canEdit(entity));
    }

    private openedOnThisMap(key: string): boolean {
        return [...this.wam.areas, ...Object.values(this.wam.entities)].some((item) =>
            item.properties?.some((property) => this.opens(property, key)),
        );
    }

    /** The rule that VerifyJwt applies to downloads. */
    private canReadFiles(area: AreaData): boolean {
        const rights = area.properties.find((property) => property.type === "restrictedRightsPropertyData");
        return !rights?.readTags.length || rights.readTags.some((tag) => this.editor.tags.includes(tag));
    }

    /** Anyone may read the other files, sounds included. */
    private isPrivate(key: string): boolean {
        return key.slice(this.storageKey("/").length).toLowerCase().startsWith("private/");
    }

    /** Whether downloads serve the file because of this property. Its name and id alone, or a sound, open nothing. */
    private opens(property: FileProperty, key: string): boolean {
        return property.type === "openFile" && this.linkedKey(property) === key;
    }

    private refers(property: FileProperty, key: string): boolean {
        return this.linkedKey(property) === key || this.ownKey(property) === key;
    }

    private ownKey(property: FileProperty): string | undefined {
        const file = uploadedFile(property);
        if (!file?.name) return undefined;
        try {
            return this.storageKey(uploadPath(file.name, property.id, file.kind));
        } catch {
            // Legacy maps may have names that the upload service never accepted.
            return undefined;
        }
    }

    private linkedKey(property: FileProperty): string | undefined {
        const link = uploadedFile(property)?.link;
        if (!link) return undefined;
        try {
            const pathname = decodeServedPath(new URL(link, this.mapUrl).pathname);
            const key = mapPathUsingDomainWithPrefix(pathname, this.mapUrl.hostname);
            return path.posix.normalize(key).replace(/^\/+|\/+$/g, "");
        } catch {
            // Not a link that the storage could serve.
            return undefined;
        }
    }

    private storageKey(filePath: string): string {
        return mapPathUsingDomain(filePath, this.mapUrl.hostname);
    }

    private async usedByOtherMaps(requested: Set<string>, first: string): Promise<Set<string>> {
        const used = new Set<string>();
        const record = (wam: WAMFileFormat) => {
            for (const item of [...wam.areas, ...Object.values(wam.entities)]) {
                for (const property of item.properties ?? []) {
                    const linked = this.linkedKey(property);
                    const owned = this.ownKey(property);
                    if (linked && requested.has(linked)) used.add(linked);
                    if (owned && requested.has(owned)) used.add(owned);
                }
            }
        };
        const world = this.storageKey("/");
        for (const map of this.maps.getLoadedMaps()) {
            if (map === this.mapKey || !map.startsWith(world)) continue;
            const wam = this.maps.getWamFile(map)?.getWam();
            if (wam) record(wam);
            if (used.has(first)) return used;
        }
        const limit = pLimit(10);
        const maps = (await fileSystem.listFiles(world, ".wam")).map((name) => world + name);
        await Promise.all(
            maps
                .filter((map) => map !== this.mapKey)
                .map((map) =>
                    limit(async () => {
                        const wam = parseMap(await fileSystem.readFileAsString(map));
                        if (wam) record(wam);
                    }),
                ),
        );
        return used;
    }
}

/** Nobody can open a file through an invalid map. */
function parseMap(content: string): WAMFileFormat | undefined {
    try {
        return WamSchema.safeParse(wamFileMigration.migrate(JSON.parse(content))).data;
    } catch {
        return undefined;
    }
}
