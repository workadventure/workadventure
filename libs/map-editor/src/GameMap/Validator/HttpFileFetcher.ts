import axios from "axios";
import { lookup as dnsLookup } from "dns/promises";
import http from "node:http";
import https from "node:https";
import type { LookupAddress } from "node:dns";
import ipaddr from "ipaddr.js";
import type { FileFetcherInterface } from "./FileFetcherInterface";

const MAX_REDIRECT_HOPS = 5;

class LocalUrlError extends Error {
    constructor(message: string) {
        super(message);
        this.name = "LocalUrlError";
    }
}

function isUnicastIp(address: string): boolean {
    try {
        const parsed = ipaddr.parse(address);
        return parsed.range() === "unicast";
    } catch {
        return false;
    }
}

function createPinnedLookup(pinnedAddresses: LookupAddress[]) {
    return (
        _hostname: string,
        options:
            | { family?: number; all?: boolean }
            | ((err: NodeJS.ErrnoException | null, address: string | LookupAddress[], family?: number) => void),
        callback?: (err: NodeJS.ErrnoException | null, address: string | LookupAddress[], family?: number) => void,
    ): void => {
        const cb = typeof options === "function" ? options : callback;
        if (!cb) {
            return;
        }
        const opts = typeof options === "function" ? {} : options;
        const filtered =
            opts.family === 4 || opts.family === 6
                ? pinnedAddresses.filter((entry) => entry.family === opts.family)
                : pinnedAddresses;

        if (filtered.length === 0) {
            const err = Object.assign(new Error("No pinned address matches requested family"), {
                code: "ENOTFOUND",
            }) as NodeJS.ErrnoException;
            cb(err, opts.all ? [] : "");
            return;
        }

        if (opts.all) {
            cb(null, filtered);
            return;
        }

        cb(null, filtered[0].address, filtered[0].family);
    };
}

async function validateAndResolveUrl(url: URL): Promise<LookupAddress[]> {
    if (url.protocol !== "http:" && url.protocol !== "https:") {
        throw new LocalUrlError(`Unsupported protocol: ${url.protocol}`);
    }

    const hostname = url.hostname.toLowerCase();
    if (!hostname || hostname === "localhost" || hostname.endsWith(".localhost")) {
        throw new LocalUrlError(`Blocked localhost hostname: ${hostname}`);
    }

    const normalizedHost = hostname.startsWith("[") && hostname.endsWith("]") ? hostname.slice(1, -1) : hostname;
    if (ipaddr.isValid(normalizedHost)) {
        if (!isUnicastIp(normalizedHost)) {
            throw new LocalUrlError(`Blocked non-unicast IP: ${normalizedHost}`);
        }
        const family = ipaddr.parse(normalizedHost).kind() === "ipv6" ? 6 : 4;
        return [{ address: normalizedHost, family }];
    }

    const addresses = await dnsLookup(hostname, { all: true });
    if (!Array.isArray(addresses) || addresses.length === 0) {
        throw new LocalUrlError(`DNS lookup returned no addresses for ${hostname}`);
    }

    for (const entry of addresses) {
        if (!isUnicastIp(entry.address)) {
            throw new LocalUrlError(`Blocked non-unicast resolved IP: ${entry.address}`);
        }
    }

    return addresses;
}

/**
 * Checks if files exist on the web.
 */
export class HttpFileFetcher implements FileFetcherInterface {
    constructor(private mapUrl: string) {}

    async fileExists(filePath: string): Promise<boolean> {
        try {
            let currentUrl = new URL(filePath, this.mapUrl);

            for (let hop = 0; hop <= MAX_REDIRECT_HOPS; hop++) {
                const pinnedAddresses = await validateAndResolveUrl(currentUrl);
                const lookup = createPinnedLookup(pinnedAddresses);
                const isHttps = currentUrl.protocol === "https:";
                const agent = isHttps
                    ? new https.Agent({ keepAlive: false, lookup: lookup as https.AgentOptions["lookup"] })
                    : new http.Agent({ keepAlive: false, lookup: lookup as http.AgentOptions["lookup"] });

                try {
                    const response = await axios.head(currentUrl.toString(), {
                        ...(isHttps ? { httpsAgent: agent } : { httpAgent: agent }),
                        maxRedirects: 0,
                        maxBodyLength: 1000, // A HEAD request should not have a body anyway
                        maxContentLength: 1_000_000, // Protection, just in case someone wants to send a large response to crash the server
                        timeout: 10_000, // 10 seconds should be more than enough for a HEAD request
                        validateStatus: () => true, // We don't want to throw an error if the file does not exist
                    });

                    if (response.status >= 300 && response.status < 400 && response.headers.location) {
                        if (hop === MAX_REDIRECT_HOPS) {
                            return false;
                        }
                        currentUrl = new URL(response.headers.location, currentUrl);
                        continue;
                    }

                    return response.status < 400;
                } finally {
                    agent.destroy();
                }
            }

            return false;
        } catch {
            return false;
        }
    }
}
