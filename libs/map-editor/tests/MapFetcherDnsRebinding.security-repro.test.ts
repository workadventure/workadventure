import http from "http";
import net from "net";
import { createRequire } from "module";
import type dns from "dns";
import dnsPromises from "dns/promises";
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { mapFetcher } from "../src/MapFetcher";
import { LocalUrlError } from "../src/LocalUrlError";

const require = createRequire(import.meta.url);
const cjsDns = require("dns") as typeof dns;

describe("MapFetcher DNS rebinding security repro", () => {
    let localServer: http.Server;
    let localPort: number;
    let localHits = 0;
    const savedProxyEnv: Record<string, string | undefined> = {};

    beforeAll(async () => {
        for (const key of ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"]) {
            savedProxyEnv[key] = process.env[key];
            delete process.env[key];
        }
        localServer = http.createServer((_req, res) => {
            localHits += 1;
            res.writeHead(200, { "Content-Type": "application/json" });
            res.end(JSON.stringify({ secret: "internal-metadata" }));
        });
        await new Promise<void>((resolve) => {
            localServer.listen(0, "127.0.0.1", () => {
                const address = localServer.address();
                if (address && typeof address !== "string") {
                    localPort = address.port;
                }
                resolve();
            });
        });
    });

    afterAll(async () => {
        for (const [key, val] of Object.entries(savedProxyEnv)) {
            if (val === undefined) {
                delete process.env[key];
            } else {
                process.env[key] = val;
            }
        }
        await new Promise<void>((resolve, reject) => {
            localServer.close((err) => (err ? reject(err) : resolve()));
        });
    });

    beforeEach(() => {
        localHits = 0;
        vi.restoreAllMocks();
    });

    it("pins first public lookup (51.12.42.42) at socket layer even when dns.lookup would rebind to 127.0.0.1", async () => {
        vi.spyOn(dnsPromises, "lookup").mockResolvedValue([{ address: "51.12.42.42", family: 4 }] as unknown as Awaited<
            ReturnType<typeof dnsPromises.lookup>
        >);

        // Spy on CJS dns.lookup (the module Node's net.Socket uses when no custom agent lookup is provided).
        // Pre-fix MapFetcher calls this on the socket phase and gets rebound to 127.0.0.1.
        // Post-fix MapFetcher passes pinnedLookup to the agent, so cjsDns.lookup is never called.
        const dnsLookupSpy = vi
            .spyOn(cjsDns, "lookup")
            .mockImplementation((_hostname: string, options: unknown, callback?: unknown) => {
                const cb = (typeof options === "function" ? options : callback) as (
                    err: NodeJS.ErrnoException | null,
                    address: string | dns.LookupAddress[],
                    family?: number,
                ) => void;
                if (
                    typeof options === "object" &&
                    options !== null &&
                    "all" in options &&
                    (options as { all?: boolean }).all
                ) {
                    cb(null, [{ address: "127.0.0.1", family: 4 }]);
                    return;
                }
                cb(null, "127.0.0.1", 4);
            });

        const socketResolvedIps: string[] = [];
        const origConnect = Reflect.get(net.Socket.prototype, "connect") as (
            this: net.Socket,
            ...a: unknown[]
        ) => net.Socket;
        vi.spyOn(net.Socket.prototype, "connect").mockImplementation(function (this: net.Socket, ...args: unknown[]) {
            const normalized = Array.isArray(args[0]) ? (args[0] as unknown[]) : args;
            const opts = normalized[0] as
                | (net.SocketConnectOpts & { host?: string; lookup?: typeof dns.lookup })
                | undefined;
            if (opts && typeof opts === "object" && opts.host === "rebind.example.com") {
                const agentLookup = opts.lookup;
                opts.lookup = ((hostname: string, lookupOpts: unknown, cb: unknown) => {
                    const actualCb = (typeof lookupOpts === "function" ? lookupOpts : cb) as (
                        err: NodeJS.ErrnoException | null,
                        addressOrList: string | dns.LookupAddress[],
                        family?: number,
                    ) => void;
                    const wrappedCb = (
                        err: NodeJS.ErrnoException | null,
                        addressOrList: string | dns.LookupAddress[],
                        family?: number,
                    ) => {
                        if (err) {
                            actualCb(err, addressOrList, family);
                            return;
                        }
                        const ip = Array.isArray(addressOrList) ? addressOrList[0]?.address : addressOrList;
                        if (ip) {
                            socketResolvedIps.push(ip);
                        }
                        // Never emit a real external TCP SYN to 51.12.42.42: fail fast with synthetic ECONNREFUSED.
                        if (ip === "51.12.42.42") {
                            const refused = Object.assign(new Error("connect ECONNREFUSED 51.12.42.42"), {
                                code: "ECONNREFUSED",
                                errno: -61,
                                syscall: "connect",
                            });
                            actualCb(refused, addressOrList, family);
                            return;
                        }
                        actualCb(null, addressOrList, family);
                    };
                    if (agentLookup) {
                        if (typeof lookupOpts === "function") {
                            return (agentLookup as (...a: unknown[]) => void)(hostname, wrappedCb);
                        }
                        return (agentLookup as (...a: unknown[]) => void)(hostname, lookupOpts, wrappedCb);
                    }
                    if (typeof lookupOpts === "function") {
                        return cjsDns.lookup(hostname, wrappedCb as never);
                    }
                    return cjsDns.lookup(hostname, lookupOpts as dns.LookupOptions, wrappedCb as never);
                }) as typeof dns.lookup;
            }
            return origConnect.apply(this, args);
        });

        const url = `http://rebind.example.com:${localPort}/secret.json`;

        let outcome: "fetched_local" | "network_error" | "blocked" = "network_error";
        let fetchedBody: unknown;
        try {
            const res = await mapFetcher.fetchFile(url, false, false);
            outcome = "fetched_local";
            fetchedBody = res.data;
        } catch (err) {
            if (err instanceof LocalUrlError) {
                outcome = "blocked";
            }
        }

        console.log(
            `[repro:dns-rebinding] outcome=${outcome} localHits=${localHits} dnsLookupCalls=${dnsLookupSpy.mock.calls.length} socketIps=${JSON.stringify(socketResolvedIps)} body=${JSON.stringify(fetchedBody ?? null)}`,
        );
        expect(localHits).toBe(0);
        expect(dnsLookupSpy).not.toHaveBeenCalled();
        expect(socketResolvedIps).toEqual(["51.12.42.42"]);
        expect(outcome).toBe("network_error");
    });
});
