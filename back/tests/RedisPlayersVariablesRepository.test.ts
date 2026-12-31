import { randomUUID } from "node:crypto";
import { createClient } from "redis";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { PlayerVariables } from "../src/Services/PlayersRepository/PlayerVariables";
import { RedisPlayersVariablesRepository } from "../src/Services/PlayersRepository/RedisPlayersVariablesRepository";

const port = process.env.WA_TEST_REDIS_PORT;
const peer = process.env.WA_TEST_PLAYER_PEER;

describe.runIf(port)("player expiry with a disposable Redis", () => {
    const client = createClient({ socket: { host: "127.0.0.1", port: Number(port), reconnectStrategy: false } });
    const repository = new RedisPlayersVariablesRepository(client);
    const subject = randomUUID();
    const room = "https://play.test/~/floor.wam";
    const world = "office";
    const roomKey = `pr_${subject}_|@|_${room}`;
    const worldKey = `pw_${subject}_|@|_${world}`;

    beforeAll(async () => {
        await client.connect();
    });

    afterAll(async () => {
        if (client.isOpen) {
            await client.del([roomKey, worldKey]);
            await client.close();
        }
    });

    it.runIf(peer)(
        "exchanges room overrides and permanent world state with Rust WebSockets",
        async () => {
            if (!peer) throw new Error("Missing Rust peer");
            const origin = "http://play.test";
            const url = origin + "/~/mixed.wam";
            const hash = `pr_${peer}_|@|_${url}`;
            const login = async () => {
                const player = new PlayerVariables(peer, url, origin, repository, true);
                await player.load();
                return player;
            };
            try {
                const tab = await login();
                await tab.saveRoomVariable("badge", "3", false, 120.125, true);
                await tab.saveWorldVariable("badge", '"café:7"', true, undefined, true);
                expect((await client.blPop(peer, 30))?.element).toBe("permanent");

                // This tab predates the Rust write and must not expire the whole room hash.
                await tab.saveRoomVariable("badge", "4", false, 60.5, true);
                expect(await client.pTTL(hash)).toBe(-1);
                const returning = await login();
                expect(returning.getVariable("permanent")).toEqual({ value: '"Rust:✓"', isPublic: false });
                expect(returning.getVariable("badge")?.value).toBe("4");
                await tab.saveRoomVariable("badge", "", false, undefined, true);
                await tab.saveWorldVariable("badge", "8", true, undefined, true);
                expect((await client.blPop(peer, 30))?.element).toBe("receipt");
                const final = await login();
                expect(final.getVariable("badge")).toEqual({ value: "8", isPublic: true });
                expect(final.getVariable("receipt")).toEqual({ value: "9", isPublic: false });
            } finally {
                await client.del([hash, `pw_${peer}_|@|_${origin}`, peer]);
            }
        },
        70000,
    );

    it.each([
        [roomKey, "saveRoomVariable"],
        [worldKey, "saveWorldVariable"],
    ] as const)("preserves permanent fields written by another tab in %s", async (key, save) => {
        const first = new PlayerVariables(subject, room, world, repository, true);
        const second = new PlayerVariables(subject, room, world, repository, true);
        await Promise.all([first.load(), second.load()]);
        await first[save]("name", '"A:B"', false, undefined, true);
        await second[save]("score", "7", true, 60, true);
        expect(await client.pTTL(key)).toBe(-1);
        const returning = new PlayerVariables(subject, room, world, repository, true);
        await returning.load();
        expect(returning.getVariables().get("name")).toEqual({ value: '"A:B"', isPublic: false });
        await first[save]("name", "", false, undefined, true);
        expect(await client.pTTL(key)).toBeGreaterThan(58000);
        await second[save]("score", "8", true, undefined, true);
        expect(await client.pTTL(key)).toBe(-1);
        expect(await client.hGet(key, "score")).toBe(":1:8");
    });

    it("retains the world deadline across a reload and a temporary room override", async () => {
        const deadline = Date.now() + 60_000;
        await repository.saveVariable(worldKey, "banner", "7", true, deadline);
        const tab = new PlayerVariables(subject, room, world, repository, true);
        await tab.load();
        expect(tab.getVariable("banner")?.value).toBe("7");
        await tab.saveRoomVariable("banner", "private", false, undefined, false);
        const now = vi.spyOn(Date, "now").mockReturnValue(deadline);
        try {
            await tab.saveRoomVariable("banner", "", false, undefined, false);
            expect(tab.getVariable("banner")).toBeUndefined();
        } finally {
            now.mockRestore();
        }
    });

    it("only deletes expired fields that still match the snapshot", async () => {
        await client.hSet(roomKey, { expired: "1:1:0", renewed: ":0:42" });
        const read = vi.spyOn(client, "hGetAll").mockResolvedValueOnce({ expired: "1:1:0", renewed: "1:0:1" });
        try {
            expect(await repository.loadVariables(roomKey)).toEqual(new Map());
        } finally {
            read.mockRestore();
        }
        expect(await client.hGet(roomKey, "expired")).toBeNull();
        expect(await client.hGet(roomKey, "renewed")).toBe(":0:42");
    });

    it("sets the exact millisecond deadline and shortens it after replacing the last field", async () => {
        await client.del(roomKey);
        const now = Date.now();
        await repository.saveVariable(roomKey, "a", "1", false, now + 90500);
        await repository.saveVariable(roomKey, "b", "2", true, now + 60123);
        await repository.saveVariable(roomKey, "a", "3", false, now + 10000);
        const remaining = await client.pTTL(roomKey);
        expect(remaining).toBeGreaterThan(59000);
        expect(remaining).toBeLessThanOrEqual(60123);
        expect(await client.hGet(roomKey, "b")).toBe(`${now + 60123}:1:2`);
    });
});
