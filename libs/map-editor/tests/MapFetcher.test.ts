import { once } from "node:events";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import type { LookupAddress, LookupAllOptions } from "dns";
import dnsPromises from "dns/promises";
import axios, { AxiosHeaders } from "axios";
import type { MockInstance } from "vitest";

import { afterEach, describe, expect, it, vi } from "vitest";
import { mapFetcher } from "../src/MapFetcher";

type LookupWithAll = (hostname: string, options: LookupAllOptions) => Promise<LookupAddress[]>;

const mockLookup = (): MockInstance<LookupWithAll> => vi.spyOn(dnsPromises, "lookup");

describe("MapFetcher", () => {
    afterEach(() => {
        vi.restoreAllMocks();
    });

    it.each([
        ["/maps/", "https://maps.test/maps/a.wam", "/a.wam"],
        ["/maps", "https://maps.test/maps-old/a.wam", "/maps-old/a.wam"],
        ["/", "https://maps.test/maps/a.wam", "/maps/a.wam"],
        ["https://maps.test/maps/", "https://maps.test:443/maps/My%20maps/a.wam?v=1#start", "/My%20maps/a.wam?v=1"],
        ["https://maps.test/maps", "https://other.test/maps/a.wam", "/maps/a.wam"],
        ["https://maps.test/maps", "https://maps.test:8443/maps/a.wam", "/maps/a.wam"],
        ["https://maps.test/my%20maps/", "https://maps.test/my%20maps/a%2520b.wam", "/a%2520b.wam"],
    ])("rewrites the public mount %s for %s", async (mount, url, expected) => {
        const get = vi.spyOn(axios, "get").mockResolvedValue({ data: {} });
        const base = "http://storage.test:3000";
        await mapFetcher.fetchFile(url, true, true, base, mount);
        expect(get).toHaveBeenCalledWith(
            base + expected,
            expect.objectContaining({ headers: { "X-Forwarded-Host": new URL(url).host } }),
        );
    });

    it("reads a WAM through the internal service and resolves its map against the public URL", async () => {
        const requests: unknown[] = [];
        const server = createServer((req, res) => {
            requests.push([req.headers["x-forwarded-host"], req.url]);
            res.setHeader("Content-Type", "application/json");
            res.end(
                JSON.stringify({
                    version: "2.1.0",
                    mapUrl: "./floor.tmj",
                    areas: [],
                    entities: {},
                    entityCollections: [],
                }),
            );
        }).listen(0, "127.0.0.1");
        try {
            await once(server, "listening");
            const internal = "http://127.0.0.1:" + (server.address() as AddressInfo).port + "/internal/";
            const url = "https://maps.test:8443/%6daps/My%20office/floor.wam?v=1#entry";
            const map = await mapFetcher.getMapUrl(undefined, url, internal, "https://maps.test:8443/maps/");
            expect(requests).toEqual([["maps.test:8443", "/internal/My%20office/floor.wam?v=1"]]);
            expect(map).toBe("https://maps.test:8443/%6daps/My%20office/floor.tmj");
        } finally {
            server.close();
        }
    });

    it("should return true on localhost ending URLs", async () => {
        expect(await mapFetcher.isLocalUrl("https://localhost")).toBe(true);
        expect(await mapFetcher.isLocalUrl("https://foo.localhost")).toBe(true);
    });

    it("should return true on DNS resolving to a local domain", async () => {
        mockLookup()
            .mockResolvedValueOnce([{ address: "127.0.0.1", family: 4 }])
            .mockResolvedValueOnce([{ address: "fe80::1", family: 6 }]);

        expect(await mapFetcher.isLocalUrl("https://127.0.0.1.nip.io")).toBe(true);
        expect(await mapFetcher.isLocalUrl("https://fe80--1.sslip.io")).toBe(true);
    });

    it("should return true on an IP resolving to a local domain", async () => {
        expect(await mapFetcher.isLocalUrl("https://127.0.0.1")).toBe(true);
        expect(await mapFetcher.isLocalUrl("https://192.168.0.1")).toBe(true);
        expect(await mapFetcher.isLocalUrl("https://[fd01::1]")).toBe(true);
    });

    it("should return false on an IP resolving to a global domain", async () => {
        expect(await mapFetcher.isLocalUrl("https://51.12.42.42")).toBe(false);
        expect(await mapFetcher.isLocalUrl("https://[2606:4700:4700::1111]")).toBe(false);
    });

    it("should return false on an DNS resolving to a global domain", async () => {
        mockLookup()
            .mockResolvedValueOnce([{ address: "51.12.42.42", family: 4 }])
            .mockResolvedValueOnce([{ address: "2606:4700:4700::1111", family: 6 }]);

        expect(await mapFetcher.isLocalUrl("https://maps.workadventu.re")).toBe(false);
        expect(await mapFetcher.isLocalUrl("https://2606-4700-4700--1111.sslip.io")).toBe(false);
    });

    it("should throw error on invalid domain", async () => {
        vi.spyOn(dnsPromises, "lookup").mockRejectedValueOnce(new Error("ENOTFOUND"));

        await expect(
            mapFetcher.isLocalUrl("https://this.domain.name.doesnotexistfoobgjkgfdjkgldf.com"),
        ).rejects.toThrowError();
    });
});

describe("public map requests", () => {
    const base = new URL("https://maps.example.org/start.tmj");
    const signal = new AbortController().signal;

    function response(status: number, location?: string) {
        return {
            status,
            statusText: "",
            headers: location ? { location } : {},
            config: { headers: new AxiosHeaders() },
            data: "map text",
        };
    }

    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("resolves relative redirects and checks each destination", async () => {
        const lookup = mockLookup().mockResolvedValue([{ address: "51.12.42.42", family: 4 }]);
        const send = vi
            .spyOn(axios, "request")
            .mockResolvedValueOnce(response(302, "./maps/main.tmj"))
            .mockResolvedValueOnce(response(200));
        expect(await mapFetcher.fetchPublicMapText(base.href, signal)).toBe("map text");
        expect(lookup).toHaveBeenCalledTimes(2);
        expect(send.mock.calls[1][0]).toMatchObject({
            url: "https://maps.example.org/maps/main.tmj",
            method: "GET",
            maxRedirects: 0,
            timeout: 10_000,
        });
        expect(send.mock.calls[1][0].signal).toBe(send.mock.calls[0][0].signal);
    });

    it("stops after ten requests for a redirect loop", async () => {
        mockLookup().mockResolvedValue([{ address: "51.12.42.42", family: 4 }]);
        const send = vi.spyOn(axios, "request").mockResolvedValue(response(307, "/start.tmj"));
        expect(await mapFetcher.publicAssetExists(base, "tile.png", signal)).toBe(false);
        expect(send).toHaveBeenCalledTimes(10);
    });

    it.each([302, 304])("does not count a terminal %i as an available asset", async (status) => {
        mockLookup().mockResolvedValue([{ address: "51.12.42.42", family: 4 }]);
        const send = vi.spyOn(axios, "request").mockResolvedValue(response(status));
        expect(await mapFetcher.publicAssetExists(base, "tile.png", signal)).toBe(false);
        expect(send.mock.calls[0][0].method).toBe("HEAD");
    });

    it("does not request a local destination after a redirect", async () => {
        mockLookup().mockResolvedValue([{ address: "51.12.42.42", family: 4 }]);
        const send = vi.spyOn(axios, "request").mockResolvedValue(response(301, "https://localhost/file.png"));
        expect(await mapFetcher.publicAssetExists(base, "tile.png", signal)).toBe(false);
        expect(send).toHaveBeenCalledTimes(1);
    });
});
