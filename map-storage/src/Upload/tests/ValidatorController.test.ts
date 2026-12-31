import type { Server } from "node:http";
import { once } from "node:events";
import express from "express";
import passport from "passport";
import { AxiosError } from "axios";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { mapFetcher } from "@workadventure/map-editor/src/MapFetcher";
import { passportStrategies } from "../../Services/Authentication";
import { ValidatorController } from "../ValidatorController";

vi.mock("../../Enum/EnvironmentVariable", () => ({
    ENV_VARS: { ENABLE_BEARER_AUTHENTICATION: true, AUTHENTICATION_TOKEN: "fixture" },
}));

describe("GET /validate", () => {
    let server: Server;
    let endpoint: string;
    const headers = { Authorization: "Bearer fixture" };
    beforeAll(async () => {
        const app = express();
        for (const strategy of passportStrategies) {
            passport.use(strategy);
        }
        app.use(passport.initialize());
        new ValidatorController(app);
        server = app.listen(0, "127.0.0.1");
        await once(server, "listening");
        const address = server.address();
        if (!address || typeof address === "string") {
            throw new Error("Missing HTTP listener");
        }
        endpoint = `http://127.0.0.1:${address.port}/validate`;
    });
    afterAll(() => {
        server.close();
    });
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("authenticates before parsing the URL", async () => {
        expect((await fetch(endpoint)).status).toBe(401);
    });

    it("cancels outstanding work when the validation deadline expires", async () => {
        vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
        const load = vi.spyOn(mapFetcher, "fetchPublicMapText").mockImplementation((_url, signal) => {
            return new Promise((_resolve, reject) => {
                signal.addEventListener("abort", () => reject(new Error("cancelled")), { once: true });
            });
        });
        const pending = fetch(`${endpoint}?mapUrl=https://maps.example.org/slow.tmj`, { headers });
        await vi.waitFor(() => expect(load).toHaveBeenCalledOnce());
        const signal = load.mock.calls[0][1];
        expect(signal.aborted).toBe(false);
        await vi.advanceTimersByTimeAsync(30_000);
        expect(signal.aborted).toBe(true);
        const response = await pending;
        expect(response.status).toBe(400);
        expect(await response.json()).toEqual({
            ok: false,
            error: { map: [{ type: "error", message: "Map validation timed out.", details: "" }] },
        });
    });

    it.each(["relative.tmj", "file:///map.tmj", "https://user:example@localhost/map.tmj"])(
        "refuses invalid URLs before fetching case %#",
        async (url) => {
            const load = vi.spyOn(mapFetcher, "fetchPublicMapText");
            const response = await fetch(`${endpoint}?mapUrl=${encodeURIComponent(url)}`, { headers });
            expect(load).not.toHaveBeenCalled();
            expect(response.status).toBe(400);
            expect(await response.json()).toEqual({
                ok: false,
                error: { map: [{ type: "error", message: "Invalid map URL.", details: "" }] },
            });
        },
    );

    it.each([
        ["not JSON", "The provided map is not in a valid JSON format."],
        ['"not a map"', "Your map file contains an invalid JSON structure."],
    ])("distinguishes malformed input from a JSON string case %#", async (body, message) => {
        vi.spyOn(mapFetcher, "fetchPublicMapText").mockResolvedValue(body);
        const response = await fetch(`${endpoint}?mapUrl=https://maps.example.org/map.tmj`, { headers });
        expect(response.status).toBe(400);
        expect(await response.json()).toMatchObject({ ok: false, error: { map: [{ message }] } });
    });

    it.each([
        new AxiosError("Request failed with status code 404"),
        Object.assign(new Error("DNS lookup failed"), { syscall: "getaddrinfo" }),
    ])("returns a map error when the remote file cannot be loaded case %#", async (error) => {
        vi.spyOn(mapFetcher, "fetchPublicMapText").mockRejectedValue(error);
        const response = await fetch(`${endpoint}?mapUrl=https://maps.example.org/missing.tmj`, { headers });
        expect(response.status).toBe(400);
        expect(await response.json()).toEqual({
            ok: false,
            error: { map: [{ type: "error", message: "Unable to load the map.", details: "" }] },
        });
    });
});
