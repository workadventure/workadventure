import dnsPromises from "dns/promises";
import path from "path";
import ipaddr from "ipaddr.js";
import axios, { AxiosError } from "axios";
import { ITiledMap } from "@workadventure/tiled-map-type-guard";
import { LocalUrlError } from "./LocalUrlError";
import { WAMFileFormat } from "./types";
import { wamFileMigration } from "./Migrations/WamFileMigration";

const downloadLimits = {
    maxContentLength: 50 * 1024 * 1024,
    timeout: 10_000,
};

function literalSegment(value: string): string {
    try {
        return decodeURIComponent(value);
    } catch {
        return value;
    }
}

// Older callers supply a pathname. A full public URL also scopes the mount to its origin.
function storagePath(url: URL, publicMount?: string): string {
    if (!publicMount) return url.pathname;
    const base = URL.parse(publicMount);
    if (base && base.origin !== url.origin) return url.pathname;
    const prefix = (base?.pathname ?? publicMount).replace(/\/+$/, "");
    if (!prefix) return url.pathname;
    const mount = prefix.split("/");
    const segments = url.pathname.split("/");
    // Compare literal names, then forward the original encoding of the remaining path.
    if (
        segments.length < mount.length ||
        !mount.every((part, i) => literalSegment(part) === literalSegment(segments[i]))
    ) {
        return url.pathname;
    }
    return "/" + segments.slice(mount.length).join("/");
}

class MapFetcher {
    async getMapUrl(
        mapUrl: string | undefined,
        wamUrl: string | undefined,
        internalMapStorageUrl: string | undefined = undefined,
        publicMount: string | undefined = undefined,
    ): Promise<string> {
        if (mapUrl) {
            return mapUrl;
        }
        if (!wamUrl) {
            throw new Error("Both mapUrl and wamUrl are undefined. Can't get mapUrl.");
        }
        const mapPath = (await this.fetchWamFile(wamUrl, internalMapStorageUrl, publicMount)).mapUrl;
        return new URL(mapPath, wamUrl).toString();
    }

    normalizeMapUrl(mapUrl: string, wamUrl: string): string {
        return path.normalize(`${path.dirname(wamUrl)}/${mapUrl}`);
    }

    async fetchWamFile(
        wamUrl: string,
        internalMapStorageUrl: string | undefined,
        publicMount: string | undefined,
    ): Promise<WAMFileFormat> {
        try {
            const result = await this.fetchFile(wamUrl, true, true, internalMapStorageUrl, publicMount);
            const migratedResult = wamFileMigration.migrate(result.data);
            const parseResult = WAMFileFormat.safeParse(migratedResult);

            if (!parseResult.success) {
                throw new LocalUrlError(`Invalid wam file format for: ${wamUrl}`);
            }
            return parseResult.data;
        } catch {
            throw new LocalUrlError(`Invalid wam file format for: ${wamUrl}`);
        }
    }

    async fetchMap(
        mapUrl: string | undefined,
        wamUrl: string | undefined,
        canLoadLocalUrl = false,
        storeVariableForLocalMaps = false,
        internalMapStorageUrl: string | undefined = undefined,
        publicMount: string | undefined = undefined,
    ): Promise<ITiledMap> {
        const url = await this.getMapUrl(mapUrl, wamUrl, internalMapStorageUrl, publicMount);
        // Before trying to make the query, let's verify the map is actually on the open internet (and not a local test map)

        const res = await this.fetchFile(url, canLoadLocalUrl, storeVariableForLocalMaps);

        const parseResult = ITiledMap.safeParse(res.data);
        if (!parseResult.success) {
            //TODO fixme
            //throw new Error("Invalid map format for map " + mapUrl);
            console.error("Invalid map format for map '" + url + "':", parseResult.error);
        }

        return res.data as ITiledMap;
    }

    public async fetchFile(
        url: string,
        canLoadLocalUrl = false,
        storeVariableForLocalMaps = false,
        internalUrl: string | undefined = undefined,
        publicMount: string | undefined = undefined,
    ) {
        if (internalUrl === undefined && !storeVariableForLocalMaps && !canLoadLocalUrl) {
            await this.requirePublicUrl(url);
        }

        const headers: Record<string, string> = {};
        if (internalUrl) {
            const source = new URL(url, internalUrl);
            headers["X-Forwarded-Host"] = source.host;
            const target = new URL(internalUrl);
            target.pathname = target.pathname.replace(/\/+$/, "") + storagePath(source, publicMount);
            target.search = source.search;
            target.hash = "";
            url = target.href;
        }

        return axios.get<unknown>(url, { ...downloadLimits, headers });
    }

    // Preserve the original text so validation distinguishes malformed JSON from a valid JSON string.
    public async fetchPublicMapText(url: string, signal: AbortSignal): Promise<string> {
        return this.publicRequest(new URL(url), "GET", signal);
    }

    public async publicAssetExists(base: URL, path: string, signal: AbortSignal): Promise<boolean> {
        signal.throwIfAborted();
        const url = URL.parse(path, base);
        if (!url) {
            return false;
        }
        try {
            await this.publicRequest(url, "HEAD", signal);
            return true;
        } catch (error) {
            signal.throwIfAborted();
            if (error instanceof LocalUrlError || isDownloadError(error)) {
                return false;
            }
            throw error;
        }
    }

    private async publicRequest(url: URL, method: "GET" | "HEAD", validation: AbortSignal): Promise<string> {
        const signal = AbortSignal.any([validation, AbortSignal.timeout(downloadLimits.timeout)]);
        return this.requestHop(url, method, signal, 0);
    }

    private async requestHop(url: URL, method: "GET" | "HEAD", signal: AbortSignal, attempt: number): Promise<string> {
        // Match the Rust client's ten requests including the initial one.
        if (attempt >= 10) {
            throw new AxiosError("Too many map redirects");
        }
        if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) {
            throw new AxiosError("Invalid map URL");
        }
        const host = url.hostname.replace(/^\[|\]$/g, "");
        const addresses = await publicAddresses(host);
        if (!addresses) {
            if (attempt === 0) {
                throw new LocalUrlError(`URL for map "${url.href}" targets a local map`);
            }
            throw new AxiosError("Invalid map redirect");
        }
        if (signal.aborted) {
            throw new AxiosError("Map request timed out");
        }
        const response = await axios.request<string>({
            ...downloadLimits,
            url: url.href,
            method,
            signal,
            responseType: "text",
            maxRedirects: 0,
            proxy: false,
            // Connect only to the addresses checked for this specific hop.
            lookup: (_host, _options, done) => done(null, addresses),
            validateStatus: (status) => status >= 200 && status < 400,
        });
        if (response.status < 300) {
            return response.data;
        }
        const location: unknown = response.headers.location;
        if (![301, 302, 303, 307, 308].includes(response.status) || typeof location !== "string" || !location) {
            throw new AxiosError("Invalid map redirect");
        }
        const next = URL.parse(location, url);
        if (!next) {
            throw new AxiosError("Invalid map redirect");
        }
        return this.requestHop(next, method, signal, attempt + 1);
    }

    private async requirePublicUrl(url: string): Promise<void> {
        // Axios resolves the host again when connecting. This check does not pin its destination.
        if (await this.isLocalUrl(url)) {
            throw new LocalUrlError('URL for map "' + url + '" targets a local map');
        }
    }

    /**
     * Returns true if the domain name is localhost of *.localhost
     * Returns true if the domain name resolves to an IP address that is "private" (like 10.x.x.x or 192.168.x.x)
     *
     * @private
     */
    async isLocalUrl(url: string): Promise<boolean> {
        if (
            [
                "http://play.workadventure.localhost/_/global/maps.workadventure.localhost/tests/Variables/shared_variables.json",
                "http://maps.workadventure.localhost/tests/Properties/mapProperties.json",
                "http://play.workadventure.localhost/~/maps/areas.wam",
            ].includes(url)
        ) {
            // This is an ugly exception case needed for the E2E test at "tests/tests/variables.spec.ts"
            // Otherwise, we cannot test locally maps that are... not local.
            return false;
        }

        const host = new URL(url).hostname.replace(/^\[|\]$/g, "");
        return !(await publicAddresses(host));
    }
}

async function publicAddresses(host: string): Promise<string[] | undefined> {
    if (host === "localhost" || host.endsWith(".localhost")) {
        return;
    }
    const addresses = await dnsPromises.lookup(host, { all: true });
    if (addresses.length > 0 && addresses.every(({ address }) => ipaddr.parse(address).range() === "unicast")) {
        return addresses.map(({ address }) => address);
    }
    return undefined;
}

export function isDownloadError(error: unknown): boolean {
    return (
        axios.isAxiosError(error) || (error instanceof Error && "syscall" in error && error.syscall === "getaddrinfo")
    );
}

export const mapFetcher = new MapFetcher();
