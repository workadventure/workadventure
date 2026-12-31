import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PlayersVariablesRepositoryInterface } from "../src/Services/PlayersRepository/PlayersVariablesRepositoryInterface";

const environment = vi.hoisted(() => ({ PLAYER_VARIABLES_MAX_TTL: -1 }));
vi.mock("../src/Enum/EnvironmentVariable", () => environment);

const { PlayerVariables } = await import("../src/Services/PlayersRepository/PlayerVariables");

const NOW = new Date("2026-01-01T00:00:00.000Z").getTime();
const FIVE_MINUTES = 5 * 60;
const ONE_HOUR = 60 * 60;
const ONE_DAY = 24 * ONE_HOUR;

describe("PlayerVariables", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.setSystemTime(NOW);
    });

    afterEach(() => {
        vi.useRealTimers();
        environment.PLAYER_VARIABLES_MAX_TTL = -1;
    });

    async function getSavedTtl(
        scope: "room" | "world",
        maxTtl: number,
        requestedTtl: number | undefined,
    ): Promise<number | undefined> {
        environment.PLAYER_VARIABLES_MAX_TTL = maxTtl;
        const saveVariable = vi.fn<PlayersVariablesRepositoryInterface["saveVariable"]>().mockResolvedValue();
        const repository: PlayersVariablesRepositoryInterface = {
            loadVariables: () => Promise.resolve(new Map()),
            saveVariable,
        };
        const variables = new PlayerVariables("user", "http://play.test/~/room.wam", "world", repository, true);
        await variables.load();

        if (scope === "room") {
            await variables.saveRoomVariable("key", "value", false, requestedTtl, true);
        } else {
            await variables.saveWorldVariable("key", "value", false, requestedTtl, true);
        }

        expect(saveVariable).toHaveBeenCalledOnce();
        const expire = saveVariable.mock.calls[0][4];
        return expire === undefined ? undefined : (expire - NOW) / 1000;
    }

    it("keeps guest state in memory without loading or writing account data", async () => {
        const repository = { loadVariables: vi.fn(), saveVariable: vi.fn() };
        const guest = new PlayerVariables("user", "room", "world", repository, false);
        await guest.load();
        await guest.saveWorldVariable("score", "7", true, undefined, true);
        expect(guest.getVariable("score")?.value).toBe("7");
        expect(repository.loadVariables).not.toHaveBeenCalled();
        expect(repository.saveVariable).not.toHaveBeenCalled();
    });

    it.each(["room", "world"])("drops a %s value that expires while the other scope loads", async (scope) => {
        const repository: PlayersVariablesRepositoryInterface = {
            loadVariables: async (key) => {
                const room = key.startsWith("pr_");
                if (room === (scope === "room")) {
                    const expiring = { value: "1", isPublic: false, expiresAt: NOW + 10 };
                    return new Map([
                        ["score", expiring],
                        ["badge", expiring],
                    ]);
                }
                await Promise.resolve();
                vi.setSystemTime(NOW + 10);
                return new Map([["score", { value: "2", isPublic: true, expiresAt: NOW + 11 }]]);
            },
            saveVariable: vi.fn(),
        };
        const player = new PlayerVariables("user", "room", "world", repository, true);
        await player.load();

        expect(player.getVariables().has("badge")).toBe(false);
        expect(player.getVariable("score")?.value).toBe("2");
        expect(player.overridesWorld("score")).toBe(scope === "world");
    });

    it("reveals the world value again after deleting a private room override", async () => {
        const saveVariable = vi.fn<PlayersVariablesRepositoryInterface["saveVariable"]>().mockResolvedValue();
        const variables = new PlayerVariables(
            "user",
            "room",
            "world",
            {
                loadVariables: () => Promise.resolve(new Map()),
                saveVariable,
            },
            true,
        );
        await variables.load();
        await variables.saveWorldVariable("score", "1", true, undefined, true);
        await variables.saveRoomVariable("score", "2", false, undefined, false);
        expect(variables.getVariables().get("score")).toEqual({ value: "2", isPublic: false });
        await variables.saveRoomVariable("score", "", false, undefined, false);
        expect(variables.getVariables().get("score")).toEqual({ value: "1", isPublic: true });
        expect(saveVariable).toHaveBeenCalledOnce();
    });

    describe.each(["room", "world"] as const)("TTL of a %s variable", (scope) => {
        it("uses whole milliseconds and treats negative requested TTLs as immediate expiry", async () => {
            expect(await getSavedTtl(scope, 1.5009, undefined)).toBe(1.5);
            expect(await getSavedTtl(scope, -1, -5)).toBe(0);
        });
        it("should be capped to the maximum when it is longer", async () => {
            expect(await getSavedTtl(scope, ONE_HOUR, ONE_DAY)).toBe(ONE_HOUR);
        });

        it("should be kept when it is shorter than the maximum", async () => {
            expect(await getSavedTtl(scope, ONE_HOUR, FIVE_MINUTES)).toBe(FIVE_MINUTES);
        });

        it("should be the maximum when none is requested", async () => {
            expect(await getSavedTtl(scope, ONE_HOUR, undefined)).toBe(ONE_HOUR);
        });

        it("should not be limited when the maximum is -1", async () => {
            expect(await getSavedTtl(scope, -1, ONE_DAY)).toBe(ONE_DAY);
            expect(await getSavedTtl(scope, -1, undefined)).toBeUndefined();
        });
    });
});
