import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EntitiesCollectionsManager } from "./EntitiesCollectionsManager";

const furniture = { url: "https://example.com/collections/furniture.json", type: "Default" } as const;

function furnitureResponse(): Response {
    return Response.json({
        version: "1.0",
        collectionName: "Furniture",
        tags: [],
        collection: [{ id: "chair", name: "Chair", imagePath: "chair.png", tags: [], direction: "Down", color: "red" }],
    });
}

describe("EntitiesCollectionsManager.loadCollections", () => {
    const fetchMock = vi.fn<typeof fetch>();

    beforeEach(() => {
        vi.useFakeTimers();
        vi.stubGlobal("fetch", fetchMock);
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
        fetchMock.mockReset();
    });

    it("loads furniture without a page reload after a temporary network failure", async () => {
        fetchMock.mockRejectedValueOnce(new TypeError("Failed to fetch")).mockResolvedValueOnce(furnitureResponse());
        const manager = new EntitiesCollectionsManager();
        manager.loadCollections([furniture]);
        await vi.runAllTimersAsync();

        expect(await manager.getEntityPrefab("Furniture", "chair")).toMatchObject({
            imagePath: "https://example.com/collections/chair.png",
        });
        expect(fetchMock).toHaveBeenCalledTimes(2);
    });

    it.each([408, 429, 503])("backs off before retrying HTTP %i", async (status) => {
        fetchMock.mockResolvedValueOnce(new Response(null, { status })).mockResolvedValueOnce(furnitureResponse());
        const manager = new EntitiesCollectionsManager();
        manager.loadCollections([furniture]);

        await vi.advanceTimersByTimeAsync(499);
        expect(fetchMock).toHaveBeenCalledTimes(1);
        await vi.advanceTimersByTimeAsync(1);
        expect(await manager.getEntityPrefab("Furniture", "chair")).toBeDefined();
        expect(fetchMock).toHaveBeenCalledTimes(2);
    });

    it.each([
        ["a missing collection", new Response(null, { status: 404 })],
        ["invalid JSON", new Response("not JSON")],
    ] as const)("does not retry %s", async (_, response) => {
        vi.spyOn(console, "error").mockImplementation(() => {});
        fetchMock.mockResolvedValueOnce(response);
        const manager = new EntitiesCollectionsManager();
        manager.loadCollections([furniture]);
        await vi.runAllTimersAsync();

        expect(await manager.getEntityPrefab("Furniture", "chair")).toBeUndefined();
        expect(fetchMock).toHaveBeenCalledTimes(1);
    });

    it("stops retrying a failed collection and keeps the others available", async () => {
        const log = vi.spyOn(console, "error").mockImplementation(() => {});
        const custom = { url: "https://example.com/custom.json", type: "Custom" } as const;
        fetchMock.mockResolvedValueOnce(furnitureResponse()).mockRejectedValue(new TypeError("Failed to fetch"));
        const manager = new EntitiesCollectionsManager();
        manager.loadCollections([furniture, custom]);
        await vi.runAllTimersAsync();

        expect(await manager.getEntityPrefab("Furniture", "chair")).toBeDefined();
        expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
            furniture.url,
            custom.url,
            custom.url,
            custom.url,
            custom.url,
        ]);
        expect(log).toHaveBeenCalledTimes(1);
    });
});
