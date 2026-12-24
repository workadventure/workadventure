import type { Command } from "@workadventure/map-editor";
import { WamFile, WAMFileFormat } from "@workadventure/map-editor";
import type { EditMapCommandMessage } from "@workadventure/messages";
import * as Sentry from "@sentry/node";
import { wamFileMigration } from "@workadventure/map-editor/src/Migrations/WamFileMigration";
import { LockByKey } from "@workadventure/shared-utils/src/LockByKey";
import { registerDrainableService } from "@workadventure/shared-utils/src/ShutdownDrains";
import { fileSystem } from "./fileSystem";
import { MapListService } from "./Services/MapListService";
import { WebHookService } from "./Services/WebHookService";
import { WEB_HOOK_URL } from "./Enum/EnvironmentVariable";

/**
 * Time after which a map edition lock operation is considered stuck and rejected, so a wedged
 * operation cannot block map edition forever.
 */
const EDITION_LOCK_TIMEOUT_MS = 10_000;

class MapsManager {
    private loadedMaps: Map<string, WamFile>;
    private loadedMapsCommandsQueue: Map<string, EditMapCommandMessage[]>;

    private saveMapIntervals: Map<string, NodeJS.Timeout>;
    private savesInFlight = new Map<string, Promise<void>>();
    private dirtyVersions = new Map<string, number>();
    private flushedVersions = new Map<string, number>();
    private mapLastChangeTimestamp: Map<string, number>;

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
    /**
     * Kill saving map interval after given time of no changes done to the map
     */
    private readonly NO_CHANGE_DETECTED_MS: number = 1 * 20 * 1000; // 20 seconds

    constructor() {
        this.loadedMaps = new Map<string, WamFile>();
        this.loadedMapsCommandsQueue = new Map<string, EditMapCommandMessage[]>();
        this.saveMapIntervals = new Map<string, NodeJS.Timeout>();
        this.mapLastChangeTimestamp = new Map<string, number>();
        this.mapListService = new MapListService(fileSystem, new WebHookService(WEB_HOOK_URL));
    }

    public waitForLock(mapKey: string, callback: () => Promise<void>): Promise<void> {
        return this.editionLocks.waitForLock(mapKey, callback, EDITION_LOCK_TIMEOUT_MS);
    }

    public async executeCommand(mapKey: string, domain: string, command: Command): Promise<void> {
        const wamFile = this.getWamFile(mapKey);
        if (!wamFile) {
            throw new Error('Could not find WAM file with key "' + mapKey + '"');
        }
        this.mapLastChangeTimestamp.set(mapKey, +new Date());
        this.dirtyVersions.set(mapKey, (this.dirtyVersions.get(mapKey) ?? 0) + 1);
        if (!this.saveMapIntervals.has(mapKey)) {
            this.startSavingMapInterval(mapKey, this.AUTO_SAVE_INTERVAL_MS);
        }
        const updatedWamFile = await command.execute();

        // Security check: Check that the map is valid after the change (it should be, but better safe than sorry)
        WAMFileFormat.parse(wamFile.getWam());

        if (updatedWamFile != undefined) {
            this.mapListService
                .updateWAMFileInCache(domain, mapKey.replace(domain, ""), updatedWamFile)
                .catch((e) => console.error(e));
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
            this.mapLastChangeTimestamp.delete(key);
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
                                    this.loadedMaps.delete(mapKey);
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

    private saveMap(key: string): Promise<void> {
        const inFlight = this.savesInFlight.get(key);
        if (inFlight) return inFlight;
        const wamFile = this.loadedMaps.get(key);
        if (!wamFile) return Promise.resolve();
        const targetVersion = this.dirtyVersions.get(key) ?? 0;
        const promise = fileSystem
            .writeStringAsFile(key, JSON.stringify(wamFile.getWam()))
            .then(() => {
                this.flushedVersions.set(key, Math.max(this.flushedVersions.get(key) ?? 0, targetVersion));
            })
            .finally(() => {
                this.savesInFlight.delete(key);
            });
        this.savesInFlight.set(key, promise);
        return promise;
    }

    public stopAllSaveIntervals(): void {
        for (const key of Array.from(this.saveMapIntervals.keys())) {
            this.clearSaveMapInterval(key);
        }
    }

    private async flushKey(key: string): Promise<void> {
        while (
            (this.dirtyVersions.get(key) ?? 0) > (this.flushedVersions.get(key) ?? 0) ||
            this.savesInFlight.has(key)
        ) {
            try {
                // eslint-disable-next-line no-await-in-loop
                await this.saveMap(key);
            } catch (e) {
                console.error(`[${new Date().toISOString()}] Error saving map ${key} during drain`, e);
                Sentry.captureException(e);
                return;
            }
        }
    }

    public async drain(): Promise<void> {
        const keys = new Set<string>([...this.saveMapIntervals.keys(), ...this.savesInFlight.keys()]);
        this.stopAllSaveIntervals();
        await Promise.allSettled(Array.from(keys, (key) => this.flushKey(key)));
    }

    private startSavingMapInterval(key: string, intervalMS: number): void {
        this.saveMapIntervals.set(
            key,
            setInterval(() => {
                (async () => {
                    console.info(`[${new Date().toISOString()}] saving map ${key}`);
                    await this.saveMap(key);
                    const lastChangeTimestamp = this.mapLastChangeTimestamp.get(key);
                    if (lastChangeTimestamp === undefined) {
                        return;
                    }
                    if (lastChangeTimestamp + this.NO_CHANGE_DETECTED_MS < +new Date()) {
                        console.info(
                            `[${new Date().toISOString()}] NO CHANGES ON THE MAP ${key} DETECTED. STOP AUTOSAVING`,
                        );
                        this.clearSaveMapInterval(key);
                    }
                })().catch((e) => {
                    console.error(`[${new Date().toISOString()}]`, e, "STOP AUTOSAVING");
                    this.clearSaveMapInterval(key);
                    Sentry.captureException(e);
                });
            }, intervalMS),
        );
    }
}

export const mapsManager = new MapsManager();

registerDrainableService({
    name: "maps-manager",
    drain: () => mapsManager.drain(),
    stop: () => mapsManager.stopAllSaveIntervals(),
});
