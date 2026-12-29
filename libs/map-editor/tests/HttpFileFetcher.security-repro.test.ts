import http from "node:http";
import net from "node:net";
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const { lookupMock } = vi.hoisted(() => ({
    lookupMock: vi.fn(),
}));

vi.mock("dns/promises", () => ({
    default: {
        lookup: lookupMock,
    },
    lookup: lookupMock,
}));

import { HttpFileFetcher } from "../src/GameMap/Validator/HttpFileFetcher";

describe("HttpFileFetcher SSRF security repro", () => {
    let server: http.Server;
    let baseUrl: string;
    let port: number;
    let secretHits = 0;
    let publicHits = 0;

    beforeAll(async () => {
        server = http.createServer((req, res) => {
            if (req.url === "/secret") {
                secretHits++;
                res.writeHead(200);
                res.end();
                return;
            }
            if (req.url === "/redirect-to-secret") {
                res.writeHead(302, { Location: `${baseUrl}/secret` });
                res.end();
                return;
            }
            if (req.url === "/redirect-no-location") {
                res.writeHead(302);
                res.end();
                return;
            }
            if (req.url === "/public-ok") {
                publicHits++;
                res.writeHead(200);
                res.end();
                return;
            }
            res.writeHead(404);
            res.end();
        });

        await new Promise<void>((resolve) => {
            server.listen(0, "127.0.0.1", () => {
                const addr = server.address() as net.AddressInfo;
                port = addr.port;
                baseUrl = `http://127.0.0.1:${port}`;
                resolve();
            });
        });
    });

    afterAll(async () => {
        await new Promise<void>((resolve, reject) => {
            server.close((err) => (err ? reject(err) : resolve()));
        });
    });

    beforeEach(() => {
        secretHits = 0;
        publicHits = 0;
        lookupMock.mockReset();
        vi.restoreAllMocks();
    });

    it("blocks direct loopback IPv4 (127.0.0.1)", async () => {
        lookupMock.mockResolvedValue([{ address: "127.0.0.1", family: 4 }]);
        const fetcher = new HttpFileFetcher(baseUrl);
        const exists = await fetcher.fileExists("/secret");
        expect(exists).toBe(false);
        expect(secretHits).toBe(0);
    });

    it("blocks localhost hostname", async () => {
        lookupMock.mockResolvedValue([{ address: "127.0.0.1", family: 4 }]);
        const fetcher = new HttpFileFetcher(`http://localhost:${port}`);
        const exists = await fetcher.fileExists("/secret");
        expect(exists).toBe(false);
        expect(secretHits).toBe(0);
    });

    it("blocks non-http/https protocols (file:)", async () => {
        const fetcher = new HttpFileFetcher("file:///etc/passwd");
        const exists = await fetcher.fileExists("");
        expect(exists).toBe(false);
    });

    it("blocks redirect to loopback IP", async () => {
        lookupMock.mockImplementation((hostname: string) => {
            if (hostname === "public.example.com") {
                return Promise.resolve([{ address: "93.184.216.34", family: 4 }]);
            }
            return Promise.resolve([{ address: "127.0.0.1", family: 4 }]);
        });

        vi.spyOn(http.Agent.prototype, "createConnection").mockImplementation((_options: http.ClientRequestArgs) => {
            return net.createConnection({ port, host: "127.0.0.1" });
        });

        const fetcher = new HttpFileFetcher(`http://public.example.com:${port}`);
        const exists = await fetcher.fileExists("/redirect-to-secret");
        expect(exists).toBe(false);
        expect(secretHits).toBe(0);
    });

    it("returns false on 302 without Location header", async () => {
        lookupMock.mockResolvedValue([{ address: "93.184.216.34", family: 4 }]);

        vi.spyOn(http.Agent.prototype, "createConnection").mockImplementation((_options: http.ClientRequestArgs) => {
            return net.createConnection({ port, host: "127.0.0.1" });
        });

        const fetcher = new HttpFileFetcher(`http://public.example.com:${port}`);
        const exists = await fetcher.fileExists("/redirect-no-location");
        expect(exists).toBe(false);
    });

    it("blocks DNS rebinding / mixed private+public DNS records", async () => {
        lookupMock.mockResolvedValue([
            { address: "93.184.216.34", family: 4 },
            { address: "127.0.0.1", family: 4 },
        ]);

        const fetcher = new HttpFileFetcher(`http://rebind.example.com:${port}`);
        const exists = await fetcher.fileExists("/secret");
        expect(exists).toBe(false);
        expect(secretHits).toBe(0);
    });

    it("allows valid public URL and preserves dual-stack multi-record lookup", async () => {
        lookupMock.mockResolvedValue([
            { address: "2606:4700:4700::1111", family: 6 },
            { address: "93.184.216.34", family: 4 },
        ]);

        let observedAllRecords: unknown;
        let observedV4Record: unknown;

        type LookupFn = (
            hostname: string,
            opts: { all?: boolean; family?: number },
            cb: (err: unknown, addrs: unknown) => void,
        ) => void;
        vi.spyOn(http.Agent.prototype, "createConnection").mockImplementation(function (
            this: http.Agent,
            options: http.ClientRequestArgs & { lookup?: LookupFn },
        ) {
            if (typeof options.lookup === "function") {
                options.lookup("public.example.com", { all: true }, (_err: unknown, addrs: unknown) => {
                    observedAllRecords = addrs;
                });
                options.lookup("public.example.com", { family: 4 }, (_err: unknown, addr: unknown) => {
                    observedV4Record = addr;
                });
            }
            return net.createConnection({ port, host: "127.0.0.1" });
        });

        const fetcher = new HttpFileFetcher(`http://public.example.com:${port}`);
        const exists = await fetcher.fileExists("/public-ok");

        expect(exists).toBe(true);
        expect(publicHits).toBe(1);
        expect(observedAllRecords).toEqual([
            { address: "2606:4700:4700::1111", family: 6 },
            { address: "93.184.216.34", family: 4 },
        ]);
        expect(observedV4Record).toBe("93.184.216.34");
    });
});
