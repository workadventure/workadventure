import dnsPromises from "dns/promises";
import http from "http";
import https from "https";
import path from "path";
import ipaddr from "ipaddr.js";
import axios, { type AxiosResponse } from "axios";
import { ITiledMap } from "@workadventure/tiled-map-type-guard";
import { LocalUrlError } from "./LocalUrlError";
import { WAMFileFormat } from "./types";
import { wamFileMigration } from "./Migrations/WamFileMigration";

class MapFetcher {
    async getMapUrl(
        mapUrl: string | undefined,
        wamUrl: string | undefined,
        internalMapStorageUrl: string | undefined = undefined,
        stripPrefix: string | undefined = undefined,
    ): Promise<string> {
        if (mapUrl) {
            return mapUrl;
        }
        if (!wamUrl) {
            throw new Error("Both mapUrl and wamUrl are undefined. Can't get mapUrl.");
        }
        const mapPath = (await this.fetchWamFile(wamUrl, internalMapStorageUrl, stripPrefix)).mapUrl;
        return new URL(mapPath, wamUrl).toString();
    }

    normalizeMapUrl(mapUrl: string, wamUrl: string): string {
        return path.normalize(`${path.dirname(wamUrl)}/${mapUrl}`);
    }

    async fetchWamFile(
        wamUrl: string,
        internalMapStorageUrl: string | undefined,
        stripPrefix: string | undefined,
    ): Promise<WAMFileFormat> {
        try {
            const result = await this.fetchFile(wamUrl, true, true, internalMapStorageUrl, stripPrefix);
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
        stripPrefix: string | undefined = undefined,
    ): Promise<ITiledMap> {
        const url = await this.getMapUrl(mapUrl, wamUrl, internalMapStorageUrl, stripPrefix);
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
        stripPrefix: string | undefined = undefined,
    ) {
        // Note: mapUrl is provided by the client. A possible attack vector would be to use a rogue DNS server that
        // returns local URLs. Alas, Axios cannot pin a URL to a given IP. So "isLocalUrl" and axios.get could potentially
        // target to different servers (and one could trick axios.get into loading resources on the internal network
        // despite isLocalUrl checking that).
        // We can deem this problem not that important because:
        // - We make sure we are only passing "GET" requests
        // - The result of the query is never displayed to the end user
        const enforcePublicUrl = internalUrl === undefined && !storeVariableForLocalMaps && !canLoadLocalUrl;

        const headers: Record<string, string> = {};
        if (internalUrl) {
            // Let's rewrite the request to hit the internal URL instead. We will use the X-Forwarded-Host header to
            // tell the map-storage the real domain name.

            const urlObj = new URL(url, internalUrl);
            const domainUrl = urlObj.host;

            headers["X-Forwarded-Host"] = domainUrl;

            let path = urlObj.pathname;
            if (stripPrefix && stripPrefix !== "/" && path.startsWith(stripPrefix)) {
                path = path.substring(stripPrefix.length);
            }

            // Rewrite the URL to use the internalUrl instead
            url = internalUrl + path + urlObj.search;
        }

        if (!enforcePublicUrl) {
            return await axios.get<unknown>(url, {
                maxContentLength: 50 * 1024 * 1024, // Max content length: 50MB. Maps should not be bigger
                timeout: 10000, // Timeout after 10 seconds
                headers,
            });
        }

        // Re-validate every hop before following redirects so a public URL cannot 302 into an internal host.
        return await this.fetchPublicWithRedirects(url, headers, 5);
    }

    private async fetchPublicWithRedirects(
        currentUrl: string,
        headers: Record<string, string>,
        remainingRedirects: number,
    ): Promise<AxiosResponse<unknown>> {
        const parsed = new URL(currentUrl);
        if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
            throw new LocalUrlError('URL for map "' + currentUrl + '" uses an unsupported protocol');
        }
        const pinned = await this.resolvePublicAddress(currentUrl);
        const pinnedLookup: http.AgentOptions["lookup"] = pinned
            ? (_hostname, options, callback) => {
                  const cb = typeof options === "function" ? options : callback;
                  if (!cb) {
                      return;
                  }
                  if (typeof options === "object" && options !== null && "all" in options && options.all) {
                      cb(null, [{ address: pinned.address, family: pinned.family }]);
                      return;
                  }
                  (cb as (err: NodeJS.ErrnoException | null, address: string, family: number) => void)(
                      null,
                      pinned.address,
                      pinned.family,
                  );
              }
            : undefined;

        const httpAgent = pinnedLookup ? new http.Agent({ lookup: pinnedLookup, keepAlive: false }) : undefined;
        const httpsAgent = pinnedLookup ? new https.Agent({ lookup: pinnedLookup, keepAlive: false }) : undefined;

        let response: AxiosResponse<unknown>;
        try {
            response = await axios.get<unknown>(currentUrl, {
                maxContentLength: 50 * 1024 * 1024, // Max content length: 50MB. Maps should not be bigger
                timeout: 10000, // Timeout after 10 seconds
                headers,
                maxRedirects: 0,
                validateStatus: (status) => status >= 200 && status < 400,
                ...(httpAgent && httpsAgent ? { httpAgent, httpsAgent } : {}),
            });
        } finally {
            httpAgent?.destroy();
            httpsAgent?.destroy();
        }

        if (response.status >= 300 && response.status < 400) {
            if (remainingRedirects <= 0) {
                throw new Error(`Too many redirects while fetching "${currentUrl}"`);
            }
            const locationHeader: unknown = response.headers?.location;
            if (typeof locationHeader !== "string" || locationHeader.length === 0) {
                throw new Error(`Redirect without Location header while fetching "${currentUrl}"`);
            }
            const nextUrl = new URL(locationHeader, currentUrl).toString();
            return await this.fetchPublicWithRedirects(nextUrl, headers, remainingRedirects - 1);
        }

        return response;
    }

    private async resolvePublicAddress(url: string): Promise<{ address: string; family: 4 | 6 } | undefined> {
        if (
            [
                "http://play.workadventure.localhost/_/global/maps.workadventure.localhost/tests/Variables/shared_variables.json",
                "http://maps.workadventure.localhost/tests/Properties/mapProperties.json",
                "http://play.workadventure.localhost/~/maps/areas.wam",
            ].includes(url)
        ) {
            return undefined;
        }

        const urlObj = new URL(url);
        if (urlObj.hostname === "localhost" || urlObj.hostname.endsWith(".localhost")) {
            throw new LocalUrlError('URL for map "' + url + '" targets a local map');
        }

        let addresses: string[] = [];
        if (urlObj.hostname.startsWith("[") && urlObj.hostname.endsWith("]")) {
            addresses = [urlObj.hostname.slice(1, -1)];
        } else if (!ipaddr.isValid(urlObj.hostname)) {
            addresses = (await dnsPromises.lookup(urlObj.hostname, { all: true })).map((x) => x.address);
        } else {
            addresses = [urlObj.hostname];
        }

        if (addresses.length === 0) {
            throw new LocalUrlError('URL for map "' + url + '" could not be resolved');
        }

        let firstParsed: ipaddr.IPv4 | ipaddr.IPv6 | undefined;
        for (const address of addresses) {
            const addr = ipaddr.parse(address);
            if (addr.range() !== "unicast") {
                throw new LocalUrlError('URL for map "' + url + '" targets a local map');
            }
            if (!firstParsed) {
                firstParsed = addr;
            }
        }

        if (!firstParsed) {
            throw new LocalUrlError('URL for map "' + url + '" could not be resolved');
        }

        return {
            address: firstParsed.toString(),
            family: firstParsed.kind() === "ipv6" ? 6 : 4,
        };
    }

    /**
     * Returns true if the domain name is localhost of *.localhost
     * Returns true if the domain name resolves to an IP address that is "private" (like 10.x.x.x or 192.168.x.x)
     *
     * @private
     */
    async isLocalUrl(url: string): Promise<boolean> {
        try {
            await this.resolvePublicAddress(url);
            return false;
        } catch (err) {
            if (err instanceof LocalUrlError) {
                return true;
            }
            throw err;
        }
    }
}

export const mapFetcher = new MapFetcher();
