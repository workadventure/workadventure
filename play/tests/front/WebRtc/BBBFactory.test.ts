// @vitest-environment jsdom
import { get, writable } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { bbbFactory } from "../../../src/front/WebRtc/BBBFactory";
import { inBbbStore } from "../../../src/front/Stores/MediaStore";
import { coWebsites } from "../../../src/front/Stores/CoWebsiteStore";

vi.mock("../../../src/front/Stores/MediaStore", () => ({ inBbbStore: writable(false) }));
vi.mock("../../../src/front/Stores/CoWebsiteStore", () => ({
    coWebsites: { add: vi.fn(), keepOnly: vi.fn() },
}));
vi.mock("../../../src/front/WebRtc/CoWebsite/BBBCoWebsite", () => ({
    BBBCoWebsite: class {
        constructor(public url: URL) {}
    },
}));

describe("BigBlueButton meeting lifecycle", () => {
    let area: AbortController;
    const answer = { clientURL: "https://meet.test/join" };

    beforeEach(() => {
        area = new AbortController();
        vi.spyOn(bbbFactory, "parametrizeMeetingId").mockResolvedValue("hashed");
    });
    afterEach(() => {
        area.abort();
        vi.restoreAllMocks();
        vi.clearAllMocks();
    });

    it("clears availability when the provider refuses the current join", async () => {
        const query = vi.fn().mockRejectedValue(new Error("refused"));
        await expect(bbbFactory.join("room", query, area.signal)).rejects.toThrow("refused");
        expect(get(inBbbStore)).toBe(false);
        expect(coWebsites.add).not.toHaveBeenCalled();
    });

    it("does not request a link after leaving during hashing", async () => {
        const query = vi.fn();
        const pending = bbbFactory.join("room", query, area.signal);
        area.abort();
        await pending;
        expect(query).not.toHaveBeenCalled();
        expect(get(inBbbStore)).toBe(false);
    });

    it("does not open a returned link after the scene is destroyed", async () => {
        const query = vi.fn().mockResolvedValue(answer);
        const pending = bbbFactory.join("room", query, area.signal);
        await Promise.resolve();
        expect(query).toHaveBeenCalledWith("hashed");
        area.abort();
        await pending;
        expect(coWebsites.add).not.toHaveBeenCalled();
        expect(get(inBbbStore)).toBe(false);
    });

    it.each([true, false])("ignores a stale provider response (rejected = %s)", async (reject) => {
        const previous = new AbortController();
        let finish!: () => void;
        const delayed = new Promise<void>((resolve) => {
            finish = resolve;
        });
        const query = vi.fn(async () => {
            await delayed;
            if (reject) throw new Error("old meeting");
            return { clientURL: "https://meet.test/old" };
        });
        const pending = bbbFactory.join("first", query, previous.signal);
        await Promise.resolve();
        expect(query).toHaveBeenCalledWith("hashed");
        await bbbFactory.join("second", () => Promise.resolve(answer), area.signal);
        previous.abort();
        finish();
        await pending;
        expect(coWebsites.add).toHaveBeenCalledTimes(1);
        expect(coWebsites.keepOnly).not.toHaveBeenCalled();
        expect(get(inBbbStore)).toBe(true);
        area.abort();
        expect(get(inBbbStore)).toBe(false);
        expect(coWebsites.keepOnly).toHaveBeenCalledTimes(1);
    });
});
