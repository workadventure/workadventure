import type { AreaDataProperty, Command } from "@workadventure/map-editor";
import { DeleteAreaCommand, UpdateAreaCommand, WamFile, WAMFileFormat } from "@workadventure/map-editor";
import type { EditMapCommandMessage } from "@workadventure/messages";
import * as Sentry from "@sentry/node";
import { wamFileMigration } from "@workadventure/map-editor/src/Migrations/WamFileMigration";
import { LockByKey } from "@workadventure/shared-utils/src/LockByKey";
import { fileSystem } from "./fileSystem";
import { MapListService, searchCounts } from "./Services/MapListService";
import { WebHookService } from "./Services/WebHookService";
import {
    checkReferences,
    deletionLocks,
    matrixRooms,
    releaseResources,
    releaseUploads,
} from "./Upload/MatrixRoomReferences";
import { ownedUploads, pendingAttachmentRemovals } from "./Upload/AttachmentReferences";
import { USE_DOMAIN_NAME_IN_PATH, WEB_HOOK_URL } from "./Enum/EnvironmentVariable";

/**
 * Time after which a map edition lock operation is considered stuck and rejected, so a wedged
 * operation cannot block map edition forever.
 */
const EDITION_LOCK_TIMEOUT_MS = 10_000;

function tenantFolder(key: string) {
    return USE_DOMAIN_NAME_IN_PATH ? key.split("/")[0] + "/" : "";
}

function covers(target: string, key: string): boolean {
    return !target || key === target || key.startsWith(target.endsWith("/") ? target : target + "/");
}

class MapsManager {
    private loadedMaps: Map<string, WamFile>;
    private loadedMapsCommandsQueue: Map<string, EditMapCommandMessage[]>;

    private saveMapIntervals: Map<string, NodeJS.Timeout>;
    private readonly dirty = new Map<string, { listingDomain?: string }>();
    private readonly removedRooms = new Map<string, Map<string, AreaDataProperty>>();
    private readonly saving = new Set<string>();
    private readonly edits = new Set<{ key: string }>();
    private readonly reservedPaths = new Set<string>();

    private readonly editionLocks = new LockByKey<string>(
        (error, key, timeoutMs) => {
            Sentry.captureException(error, {
                tags: { key: String(key), location: "withTimeout" },
                extra: { timeoutMs },
            });
        },
        (error, key) => {
            console.error(`Edition lock callback failed for key: ${key}`, error);
            Sentry.captureException(error, {
                tags: { key: String(key), location: "editionLockCallback" },
            });
        },
    );

    private mapListService: MapListService;

    /**
     * Attempt to save the map from memory to file every time interval
     */
    private readonly AUTO_SAVE_INTERVAL_MS: number = 15 * 1000; // 15 seconds
    /**
     * Time after which the command will be removed from the commands queue
     */
    private readonly COMMAND_TIME_IN_QUEUE_MS: number = this.AUTO_SAVE_INTERVAL_MS * 2;

    constructor() {
        this.loadedMaps = new Map<string, WamFile>();
        this.loadedMapsCommandsQueue = new Map<string, EditMapCommandMessage[]>();
        this.saveMapIntervals = new Map<string, NodeJS.Timeout>();
        this.mapListService = new MapListService(fileSystem, new WebHookService(WEB_HOOK_URL));
    }

    public waitForLock(mapKey: string, callback: () => Promise<void>): Promise<void> {
        return this.editionLocks.waitForLock(
            mapKey,
            async () => {
                if (Array.from(this.reservedPaths).some((path) => covers(path, mapKey))) {
                    throw new Error("Map storage change in progress");
                }
                // A timeout releases the queue but does not cancel the underlying command.
                const edit = { key: mapKey };
                this.edits.add(edit);
                try {
                    await callback();
                } finally {
                    this.edits.delete(edit);
                }
            },
            EDITION_LOCK_TIMEOUT_MS,
        );
    }

    public reservePaths(...paths: string[]): (() => void) | undefined {
        const pending = [...this.dirty.keys(), ...this.saving, ...Array.from(this.edits, (edit) => edit.key)];
        for (const path of paths) {
            if (
                pending.some((key) => covers(path, key)) ||
                Array.from(this.reservedPaths).some((other) => covers(path, other) || covers(other, path))
            )
                return undefined;
        }
        for (const path of paths) this.reservedPaths.add(path);
        return () => {
            for (const path of paths) this.reservedPaths.delete(path);
        };
    }

    public invalidatePaths(...paths: string[]): void {
        for (const key of this.loadedMaps.keys()) {
            if (paths.some((path) => covers(path, key))) this.clearAfterUpload(key);
        }
    }

    public async executeCommand(mapKey: string, domain: string, command: Command): Promise<void> {
        const wamFile = this.getWamFile(mapKey);
        if (!wamFile) {
            throw new Error('Could not find WAM file with key "' + mapKey + '"');
        }
        const before =
            command instanceof DeleteAreaCommand || command instanceof UpdateAreaCommand
                ? matrixRooms(wamFile.getWam())
                : undefined;
        const tenant = tenantFolder(mapKey);
        const uploads = ownedUploads(wamFile.getWam(), tenant);
        const previousCounts = searchCounts(wamFile.getWam());
        const updatedWamFile = await command.execute();

        // Security check: Check that the map is valid after the change (it should be, but better safe than sorry)
        const validated = WAMFileFormat.parse(wamFile.getWam());
        if (before?.size) {
            const after = matrixRooms(validated);
            const removed = this.removedRooms.get(mapKey) ?? new Map<string, AreaDataProperty>();
            for (const [id, property] of before) {
                if (property.resourceUrl && !after.has(id)) removed.set(id, property);
            }
            if (removed.size) this.removedRooms.set(mapKey, removed);
        }
        if (uploads.size) {
            const retained = ownedUploads(validated, tenant);
            const pending = pendingAttachmentRemovals.get(mapKey) ?? new Set<string>();
            for (const path of uploads) if (!retained.has(path)) pending.add(path);
            if (pending.size) pendingAttachmentRemovals.set(mapKey, pending);
        }
        const counts = searchCounts(validated);
        const listingChanged =
            updatedWamFile != undefined ||
            previousCounts.areasSearchable !== counts.areasSearchable ||
            previousCounts.entitiesSearchable !== counts.entitiesSearchable;
        // Each edit gets a fresh identity. A coalesced save still owes the earlier cache update.
        this.dirty.set(mapKey, { listingDomain: listingChanged ? domain : this.dirty.get(mapKey)?.listingDomain });
        if (!this.saveMapIntervals.has(mapKey)) {
            this.startSavingMapInterval(mapKey, this.AUTO_SAVE_INTERVAL_MS);
        }
    }

    public getCommandsNewerThan(mapKey: string, commandId: string | undefined): EditMapCommandMessage[] {
        // shouldn't we just apply every command on this list to the new client?
        const queue = this.loadedMapsCommandsQueue.get(mapKey);
        if (queue) {
            if (commandId === undefined) {
                return queue;
            }
            const commandIndex = queue.findIndex((command) => command.id === commandId);
            if (commandIndex === -1) {
                // Most of the time, the last command id of the map will not be part of the queue
                // This is always true unless the last change was done less that 30 seconds ago.
                // In this case, let's apply the whole queue.
                return queue;
            }
            return queue.slice(commandIndex + 1);
        }
        return [];
    }

    public async getOrLoadWamFile(key: string): Promise<WamFile> {
        let wamFile = this.getWamFile(key);
        if (!wamFile) {
            wamFile = await this.loadWAMToMemory(key);
        }
        return wamFile;
    }

    public getWamFile(key: string): WamFile | undefined {
        return this.loadedMaps.get(key);
    }

    public getLoadedMaps(): string[] {
        return Array.from(this.loadedMaps.keys());
    }

    public async loadWAMToMemory(key: string): Promise<WamFile> {
        const file = await fileSystem.readFileAsString(key);
        const wam = WAMFileFormat.parse(wamFileMigration.migrate(JSON.parse(file)));

        const wamFile = new WamFile(wam);
        this.loadedMaps.set(key, wamFile);

        return wamFile;
    }

    public clearAfterUpload(key: string): void {
        console.info(`[${new Date().toISOString()}] UPLOAD/DELETE DETECTED. CLEAR CACHE FOR: ${key}`);
        this.loadedMaps.delete(key);
        this.loadedMapsCommandsQueue.delete(key);
        this.removedRooms.delete(key);
        pendingAttachmentRemovals.delete(key);
        this.clearSaveMapInterval(key);
    }

    public addCommandToQueue(mapKey: string, message: EditMapCommandMessage): void {
        let queue = this.loadedMapsCommandsQueue.get(mapKey);
        if (queue === undefined) {
            queue = [];
            this.loadedMapsCommandsQueue.set(mapKey, queue);
        }
        queue.push(message);
        this.setCommandDeletionTimeout(mapKey, message.id);
        this.loadedMaps.get(mapKey)?.updateLastCommandIdProperty(message.id);
    }

    private clearSaveMapInterval(key: string): boolean {
        const interval = this.saveMapIntervals.get(key);
        if (interval) {
            clearInterval(interval);
            this.saveMapIntervals.delete(key);
            this.dirty.delete(key);
            return true;
        }
        return false;
    }

    private setCommandDeletionTimeout(mapKey: string, commandId: string): void {
        setTimeout(() => {
            const queue = this.loadedMapsCommandsQueue.get(mapKey);
            if (!queue || queue.length === 0) {
                return;
            }
            if (queue[0].id === commandId) {
                queue.splice(0, 1);

                // If we don't have any commands anymore, let's remove the map from memory.
                // We acquire the per-map lock to ensure we don't evict while a command is
                // executing or about to be queued (addCommandToQueue is called synchronously
                // after executeCommand inside the same lock).
                if (queue.length === 0) {
                    this.editionLocks
                        .waitForLock(
                            mapKey,
                            () => {
                                // Re-check after acquiring the lock: a new command may have been
                                // added while we were waiting.
                                const currentQueue = this.loadedMapsCommandsQueue.get(mapKey);
                                if (!currentQueue || currentQueue.length === 0) {
                                    this.loadedMapsCommandsQueue.delete(mapKey);
                                    if (!this.dirty.has(mapKey)) this.loadedMaps.delete(mapKey);
                                }
                                return Promise.resolve();
                            },
                            EDITION_LOCK_TIMEOUT_MS,
                        )
                        .catch((e) => {
                            console.error("Error while acquiring or processing lock for cleaning map key ", mapKey, e);
                            Sentry.captureException(e);
                        });
                }
            } else {
                console.error(
                    `[${new Date().toISOString()}] Command with id ${commandId} that is scheduled from removal in the queue is not the first command. This should never happen (unless the queue was purged and recreated within 30 seconds... unlikely.`,
                );
            }
        }, this.COMMAND_TIME_IN_QUEUE_MS);
    }

    private startSavingMapInterval(key: string, intervalMS: number): void {
        this.saveMapIntervals.set(
            key,
            setInterval(() => {
                this.save(key).catch((error) => {
                    console.error("Autosave failed, retrying on the next interval", error);
                    Sentry.captureException(error);
                });
            }, intervalMS),
        );
    }

    private isEditing(key: string): boolean {
        return Array.from(this.edits).some((edit) => edit.key === key);
    }

    private async save(key: string): Promise<void> {
        const revision = this.dirty.get(key);
        const wamFile = this.loadedMaps.get(key);
        if (!revision || !wamFile || this.saving.has(key) || this.isEditing(key)) return;
        this.saving.add(key);
        try {
            const snapshot = JSON.stringify(wamFile.getWam());
            const write = async () => {
                await fileSystem.writeStringAsFile(key, snapshot);
                if (this.dirty.get(key) !== revision) return;
                if (revision.listingDomain !== undefined) {
                    const relative = USE_DOMAIN_NAME_IN_PATH ? key.slice(key.indexOf("/") + 1) : key;
                    await this.mapListService.updateWAMFileInCache(
                        revision.listingDomain,
                        relative,
                        WAMFileFormat.parse(JSON.parse(snapshot)),
                    );
                    if (this.dirty.get(key) !== revision) return;
                }
                this.clearSaveMapInterval(key);
                if (!this.loadedMapsCommandsQueue.has(key) && !this.isEditing(key)) this.loadedMaps.delete(key);
                const matrix = this.removedRooms.get(key) ?? new Map<string, AreaDataProperty>();
                const uploads = pendingAttachmentRemovals.get(key) ?? new Set<string>();
                this.removedRooms.delete(key);
                pendingAttachmentRemovals.delete(key);
                return { matrix, uploads };
            };
            if (!this.removedRooms.has(key) && !pendingAttachmentRemovals.has(key)) {
                await write();
                return;
            }
            const tenant = tenantFolder(key);
            const release = await deletionLocks.waitForLock(tenant, async () => {
                const removed = await write();
                if (!removed) return [];
                await checkReferences(fileSystem, tenant, this, removed.matrix, removed.uploads);
                await releaseUploads(fileSystem, removed.uploads);
                return [...removed.matrix.values()];
            });
            await releaseResources(release);
        } finally {
            this.saving.delete(key);
        }
    }
}

export const mapsManager = new MapsManager();
