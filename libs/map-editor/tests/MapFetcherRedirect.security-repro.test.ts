import { createRequire } from "module";
import type dns from "dns";
import dnsPromises from "dns/promises";
import http from "http";
import net from "net";
import type { AddressInfo } from "net";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { LocalUrlError } from "../src/LocalUrlError";
import { mapFetcher } from "../src/MapFetcher";

const require = createRequire(import.meta.url);
const cjsDns = require("dns") as typeof dns;

// Security repro (local only): a public-looking host answers 302 -> an internal address.
// The test asserts the SAFE behavior: the internal server must never receive a request.
//
// Stubs (kept minimal):
// - dnsPromises.lookup is mocked ONLY for ATTACKER_HOST to return 51.12.42.42 (simulating a public A record).
// - net.Socket.prototype.connect intercepts ONLY socket lookups that resolve to 51.12.42.42 (the pinned public IP for
//   ATTACKER_HOST), records that 51.12.42.42 was requested, and routes that connection locally to 127.0.0.1:<attackerPort>
//   so zero external SYN leaves the machine.
// - Hop 2 (http://127.0.0.1:<internalPort>/internal-secret) is completely unintercepted so MapFetcher's real
//   resolvePublicAddress blocks it with LocalUrlError.

const ATTACKER_HOST = "public-attacker.example";

describe("MapFetcher redirect SSRF (security repro)", () => {
    let attacker: http.Server;
    let internal: http.Server;
    let internalHits: string[] = [];
    let attackerHits = 0;
    const savedProxyEnv: Record<string, string | undefined> = {};

    beforeAll(async () => {
        for (const key of ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"]) {
            savedProxyEnv[key] = process.env[key];
            delete process.env[key];
        }
        internal = http.createServer((req, res) => {
            internalHits.push(`${req.method} ${req.url}`);
            res.setHeader("content-type", "application/json");
            res.end(JSON.stringify({ secret: "internal-only" }));
        });
        await new Promise<void>((resolve) => {
            internal.listen(0, "127.0.0.1", () => resolve());
        });
        const internalPort = (internal.address() as AddressInfo).port;

        attacker = http.createServer((_req, res) => {
            attackerHits++;
            res.statusCode = 302;
            res.setHeader("location", `http://127.0.0.1:${internalPort}/internal-secret`);
            res.end();
        });
        await new Promise<void>((resolve) => {
            attacker.listen(0, "127.0.0.1", () => resolve());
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
        await new Promise<void>((resolve) => {
            attacker.close(() => resolve());
        });
        await new Promise<void>((resolve) => {
            internal.close(() => resolve());
        });
    });

    afterEach(() => {
        vi.restoreAllMocks();
        internalHits = [];
        attackerHits = 0;
    });

    it("does not reach an internal server through a redirect from a public host", async () => {
        const realPromisesLookup = dnsPromises.lookup.bind(dnsPromises);
        vi.spyOn(dnsPromises, "lookup").mockImplementation(((hostname: string, options: unknown) => {
            if (hostname === ATTACKER_HOST) {
                return Promise.resolve([{ address: "51.12.42.42", family: 4 }]);
            }
            return realPromisesLookup(hostname, options as never);
        }) as never);

        const requestedSocketIps: string[] = [];
        const origConnect = Reflect.get(net.Socket.prototype, "connect") as (
            this: net.Socket,
            ...a: unknown[]
        ) => net.Socket;
        vi.spyOn(net.Socket.prototype, "connect").mockImplementation(function (
            this: net.Socket,
            ...args: unknown[]
        ) {
            const normalized = Array.isArray(args[0]) ? (args[0] as unknown[]) : args;
            const opts = normalized[0] as (net.SocketConnectOpts & { host?: string; lookup?: typeof dns.lookup }) | undefined;
            if (opts && typeof opts === "object" && opts.host === ATTACKER_HOST) {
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
                            requestedSocketIps.push(ip);
                        }
                        if (ip === "51.12.42.42") {
                            // Route only the validated 51.12.42.42 hop to the local attacker stub without external network.
                            if (Array.isArray(addressOrList)) {
                                actualCb(null, [{ address: "127.0.0.1", family: 4 }]);
                            } else {
                                actualCb(null, "127.0.0.1", 4);
                            }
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

        const attackerPort = (attacker.address() as AddressInfo).port;
        const url = `http://${ATTACKER_HOST}:${attackerPort}/map.json`;

        // Same flags as an untrusted caller: no internalUrl, canLoadLocalUrl=false, storeVariableForLocalMaps=false
        await expect(mapFetcher.isLocalUrl(url)).resolves.toBe(false);
        let thrown: unknown;
        const outcome = await mapFetcher.fetchFile(url, false, false).then(
            (r) => ({ ok: true as const, data: r.data }),
            (e: unknown) => {
                thrown = e;
                return { ok: false as const, error: String(e) };
            },
        );

        // Evidence line for the report
        console.log(
            `[repro:C01-1] attackerHits=${attackerHits} requestedSocketIps=${JSON.stringify(requestedSocketIps)} internalHits=${JSON.stringify(internalHits)} outcome=${JSON.stringify(outcome)}`,
        );

        expect(requestedSocketIps).toEqual(["51.12.42.42"]);
        expect(attackerHits).toBeGreaterThanOrEqual(1); // the first hop really happened (test is wired correctly)
        expect(internalHits).toEqual([]);
        expect(outcome.ok).toBe(false);
        expect(thrown).toBeInstanceOf(LocalUrlError);
    });
});
