import { Subject } from "rxjs";
import { describe, expect, it, vi } from "vitest";
import { FilterType } from "@workadventure/messages";
import { SpaceRegistry } from "../SpaceRegistry/SpaceRegistry";
import { MockRoomConnectionForSpaces } from "./MockRoomConnectionForSpaces";

const destroy = vi.hoisted(() => vi.fn());
vi.mock("@sentry/svelte", () => ({ captureException: vi.fn() }));
vi.mock("@workadventure/messages", () => ({ FilterType: { ALL_USERS: 0 } }));
vi.mock("../../Connection/ConnectionManager", () => ({ connectionManager: {} }));
vi.mock("../Space", () => ({
    Space: {
        create: async (name: string) => ({
            getName: () => name,
            destroy,
        }),
    },
}));

describe("space registration lifetime", () => {
    const setup = () => {
        destroy.mockReset().mockResolvedValue(undefined);
        const registry = new SpaceRegistry(new MockRoomConnectionForSpaces(), new Subject());
        const join = () => registry.joinSpace("hall", FilterType.ALL_USERS, [], new AbortController().signal);
        return { registry, join };
    };

    it("ignores a late leave from a previous visit to the same space", async () => {
        const { registry, join } = setup();
        const first = await join();
        await registry.leaveSpace(first);
        const second = await join();
        await registry.leaveSpace(first);
        expect(destroy).toHaveBeenCalledTimes(1);
        expect(registry.get("hall")).toBe(second);
        await registry.leaveSpace(second);
        await registry.destroy();
    });

    it("shares the pending leave between callers before allowing a rejoin", async () => {
        const { registry, join } = setup();
        const first = await join();
        let finish!: () => void;
        destroy.mockReturnValueOnce(
            new Promise<void>((resolve) => {
                finish = resolve;
            }),
        );
        const leaving = registry.leaveSpace(first);
        const duplicate = registry.leaveSpace(first);
        const rejoining = join();
        expect(destroy).toHaveBeenCalledTimes(1);
        finish();
        await Promise.all([leaving, duplicate]);
        const second = await rejoining;
        expect(registry.get("hall")).toBe(second);
        await registry.leaveSpace(second);
        await registry.destroy();
    });
});
