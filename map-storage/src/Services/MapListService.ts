import { MapsCacheFileFormat, WAMFileFormat } from "@workadventure/map-editor";
import { WAMVersionHash } from "@workadventure/map-editor/src/WAMVersionHash";
import type { LimitFunction } from "p-limit";
import pLimit from "p-limit";
import * as Sentry from "@sentry/node";
import { wamFileMigration } from "@workadventure/map-editor/src/Migrations/WamFileMigration";
import type { FileSystemInterface } from "../Upload/FileSystemInterface";
import { ENABLE_WEB_HOOK, MAX_SIMULTANEOUS_FS_READS } from "../Enum/EnvironmentVariable";
import { mapPathUsingDomain } from "./PathMapper";
import type { WebHookService } from "./WebHookService";

export function searchCounts(wam: WAMFileFormat) {
    const searchable = (item: { properties?: { type: string }[] }) =>
        item.properties?.some((property) => "searchable" in property && property.searchable === true);
    return {
        areasSearchable: wam.areas.filter(searchable).length,
        entitiesSearchable: Object.values(wam.entities).filter(searchable).length,
    };
}

function mapEntry(wam: WAMFileFormat) {
    return { mapUrl: wam.mapUrl, metadata: { ...wam.metadata, ...searchCounts(wam) }, vendor: wam.vendor };
}

/**
 * Manages the cache file containing the list of maps.
 * Also, will call the webhook automatically when an update is made to the cache file.
 */
export class MapListService {
    /**
     * A map containing a limiter. For a given cache file, one cannot modify if another modification is in process.
     */
    private limiters: Map<string, LimitFunction>;

    public static readonly CACHE_NAME = "__cache.json";

    private static maxReadLimit = pLimit(MAX_SIMULTANEOUS_FS_READS);

    constructor(
        private fileSystem: FileSystemInterface,
        private webHookService: WebHookService,
    ) {
        this.limiters = new Map<string, LimitFunction>();
    }
    public generateCacheFile(domain: string): Promise<void> {
        return this.limit(domain, () => {
            return this.generateCacheFileNoLimit(domain);
        });
    }

    private async generateCacheFileNoLimit(domain: string): Promise<void> {
        const files = await this.fileSystem.listFiles(mapPathUsingDomain("/", domain), ".wam");

        const wamFiles: MapsCacheFileFormat = {
            version: WAMVersionHash,
            maps: {},
        };

        const promises: Promise<{ wamFilePath: string; wam: WAMFileFormat }>[] = [];
        for (const wamFilePath of files) {
            promises.push(
                MapListService.maxReadLimit(async () => {
                    return this.readWamFile(wamFilePath, domain);
                }),
            );
        }

        const settledPromises = await Promise.allSettled(promises);
        for (const outcome of settledPromises) {
            if (outcome.status === "fulfilled") {
                wamFiles.maps[outcome.value.wamFilePath] = mapEntry(outcome.value.wam);
            } else {
                Sentry.captureException(outcome.reason);
                console.error(`[${new Date().toISOString()}]`, outcome.reason);
            }
        }

        await this.writeCacheFileNoLimit(domain, wamFiles);
        if (ENABLE_WEB_HOOK) {
            this.webHookService.callWebHook(domain, undefined, "update");
        }
    }

    private async readWamFile(
        wamFilePath: string,
        domain: string,
    ): Promise<{ wamFilePath: string; wam: WAMFileFormat }> {
        try {
            const virtualPath = mapPathUsingDomain(wamFilePath, domain);
            const wamFileString = await this.fileSystem.readFileAsString(virtualPath);
            return {
                wamFilePath: wamFilePath,
                wam: WAMFileFormat.parse(wamFileMigration.migrate(JSON.parse(wamFileString))),
            };
        } catch (e) {
            throw new Error(
                `Error while trying to read WAM file "${wamFilePath}" to generate cache: ${JSON.stringify(
                    e,
                )}. Skipping this file for cache generation.`,
                { cause: e },
            );
        }
    }

    private async limit<T>(domain: string, fn: () => Promise<T>): Promise<T> {
        const key = mapPathUsingDomain("/" + MapListService.CACHE_NAME, domain);
        let limiter = this.limiters.get(key);
        if (!limiter) {
            limiter = pLimit(1);
            this.limiters.set(key, limiter);
        }
        try {
            return await limiter(fn);
        } finally {
            if (limiter.activeCount === 0 && limiter.pendingCount === 0 && this.limiters.get(key) === limiter) {
                this.limiters.delete(key);
            }
        }
    }

    public async updateWAMFileInCache(domain: string, wamFilePath: string, wamFile: WAMFileFormat): Promise<void> {
        return await this.limit(domain, async () => {
            const cacheFile = await this.readCacheFileNoLimit(domain);
            if (wamFilePath.startsWith("/")) {
                wamFilePath = wamFilePath.substring(1);
            }

            cacheFile.maps[wamFilePath] = mapEntry(wamFile);
            await this.writeCacheFileNoLimit(domain, cacheFile);
            if (ENABLE_WEB_HOOK) {
                this.webHookService.callWebHook(domain, wamFilePath, "update");
            }
        });
    }

    public async deleteWAMFileInCache(domain: string, wamFilePath: string): Promise<void> {
        return await this.limit(domain, async () => {
            const cacheFile = await this.readCacheFileNoLimit(domain);
            if (wamFilePath.startsWith("/")) {
                wamFilePath = wamFilePath.substring(1);
            }
            delete cacheFile.maps[wamFilePath];
            await this.writeCacheFileNoLimit(domain, cacheFile);
            if (ENABLE_WEB_HOOK) {
                this.webHookService.callWebHook(domain, wamFilePath, "delete");
            }
        });
    }

    public readCacheFile(domain: string): Promise<MapsCacheFileFormat> {
        return this.limit(domain, async () => {
            const cache = await this.readCacheFileNoLimit(domain);
            // New exits default to the first room. Match a depth-first disk walk even for
            // S3 keys and older caches. NUL sorts before every valid filename byte.
            const entries = Object.entries(cache.maps).map(([path, map]) => ({
                path,
                map,
                sortKey: Buffer.from(path.replaceAll("/", "\0")),
            }));
            entries.sort((a, b) => a.sortKey.compare(b.sortKey));
            return { ...cache, maps: Object.fromEntries(entries.map(({ path, map }) => [path, map])) };
        });
    }

    private async readCacheFileNoLimit(domain: string, nbTry = 0): Promise<MapsCacheFileFormat> {
        try {
            const cacheFilePath = mapPathUsingDomain("/" + MapListService.CACHE_NAME, domain);
            const cacheFileString = await this.fileSystem.readFileAsString(cacheFilePath);
            const cacheFile = MapsCacheFileFormat.parse(JSON.parse(cacheFileString));
            if (cacheFile.version !== WAMVersionHash) {
                // The cache file might not be up to the latest version. We need to regenerate it.
                throw new Error(
                    "The cache file for domain " +
                        domain +
                        " might not be up to the latest version. We need to regenerate it.",
                );
            }
            return cacheFile;
        } catch (e: unknown) {
            if (nbTry === 0) {
                console.info(`[${new Date().toISOString()}] Trying to regenerate the cache file`);
                // The file does not exist. Let's generate it
                await this.generateCacheFileNoLimit(domain);
                return this.readCacheFileNoLimit(domain, nbTry + 1);
            }
            console.error(
                `[${new Date().toISOString()}] Error while trying to read a cache file for domain ${domain}:`,
                e,
            );
            Sentry.captureException(
                `Error while trying to read a cache file for domain ${domain}: ${JSON.stringify(e)}`,
            );
            throw e;
        }
    }

    private async writeCacheFileNoLimit(domain: string, cacheFile: MapsCacheFileFormat): Promise<void> {
        const cacheFilePath = mapPathUsingDomain("/" + MapListService.CACHE_NAME, domain);
        await this.fileSystem.writeStringAsFile(cacheFilePath, JSON.stringify(cacheFile, null, 2));
    }
}
