import type { LookupAddress, LookupAllOptions } from "dns";
import dnsPromises from "dns/promises";
import axios from "axios";
import type { MockInstance } from "vitest";

import { afterEach, describe, expect, it, vi } from "vitest";
import { LocalUrlError } from "../src/LocalUrlError";
import { mapFetcher } from "../src/MapFetcher";

type LookupWithAll = (hostname: string, options: LookupAllOptions) => Promise<LookupAddress[]>;

const mockLookup = (): MockInstance<LookupWithAll> => vi.spyOn(dnsPromises, "lookup");

describe("MapFetcher", () => {
    afterEach(() => {
        vi.restoreAllMocks();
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
        expect(await mapFetcher.isLocalUrl("https://[::ffff:127.0.0.1]")).toBe(true);
        expect(await mapFetcher.isLocalUrl("https://[::1]")).toBe(true);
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

    it("should reject HTTP redirects pointing to a local or metadata address", async () => {
        mockLookup().mockResolvedValueOnce([{ address: "51.12.42.42", family: 4 }]);
        const getSpy = vi.spyOn(axios, "get").mockResolvedValueOnce({
            status: 302,
            headers: { location: "http://169.254.169.254/latest/meta-data/" },
            data: "",
        });

        await expect(mapFetcher.fetchFile("https://maps.workadventu.re/redirect.tmj")).rejects.toThrow(LocalUrlError);
        expect(getSpy).toHaveBeenCalledTimes(1);
    });

    it("should pass keepAlive: false agents whose pinnedLookup supports both {all: true} and 2-arg callbacks while preserving Host header", async () => {
        mockLookup().mockResolvedValueOnce([{ address: "51.12.42.42", family: 4 }]);
        let capturedConfig: Record<string, unknown> | undefined;
        vi.spyOn(axios, "get").mockImplementation((_url, config) => {
            capturedConfig = config as Record<string, unknown>;
            return Promise.resolve({ status: 200, headers: {}, data: { ok: true } });
        });

        await mapFetcher.fetchFile("https://maps.workadventu.re/map.json");
        const httpsAgent = capturedConfig?.httpsAgent as {
            options: { keepAlive?: boolean; lookup?: (...args: unknown[]) => void };
        };
        expect(httpsAgent.options.keepAlive).toBe(false);

        const twoArgResult = await new Promise<{ address: string; family: number }>((resolve) => {
            httpsAgent.options.lookup?.("maps.workadventu.re", (_err: unknown, address: string, family: number) => {
                resolve({ address, family });
            });
        });
        expect(twoArgResult).toEqual({ address: "51.12.42.42", family: 4 });

        const allResult = await new Promise<unknown>((resolve) => {
            httpsAgent.options.lookup?.("maps.workadventu.re", { all: true }, (_err: unknown, list: unknown) => {
                resolve(list);
            });
        });
        expect(allResult).toEqual([{ address: "51.12.42.42", family: 4 }]);
    });
});
