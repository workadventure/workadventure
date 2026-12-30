import { randomUUID } from "node:crypto";
import { createClient } from "redis";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

const port = process.env.WA_TEST_REDIS_PORT;
const peer = process.env.WA_TEST_MATRIX_PEER;
const synapse = process.env.WA_TEST_SYNAPSE_PORT;

describe.skipIf(!port)("shared Matrix visits on disposable Redis", () => {
    const redis = createClient({ socket: { host: "127.0.0.1", port: Number(port) } });
    beforeAll(async () => {
        // SharedMatrixAreas imports the server account ID before the Synapse test starts.
        if (peer && synapse) {
            vi.doMock("../../src/pusher/enums/EnvironmentVariable", async () => ({
                ...(await import("./mocks/pusherEnvironmentVariableMock")),
                MATRIX_API_URI: `http://127.0.0.1:${synapse}/`,
                MATRIX_ADMIN_USER: "admin",
                MATRIX_ADMIN_PASSWORD: "area-fixture",
                REDIS_HOST: "127.0.0.1",
            }));
        }
        await redis.connect();
        vi.doMock("../../src/pusher/services/RedisClient", () => ({ getRedisClient: () => Promise.resolve(redis) }));
    });
    afterAll(() => {
        vi.doUnmock("../../src/pusher/services/RedisClient");
        vi.doUnmock("../../src/pusher/enums/EnvironmentVariable");
        redis.destroy();
    });

    it("recovers expired grants, retries failed removal, and ignores obsolete departures", async () => {
        const { SharedMatrixAreas } = await import("../../src/pusher/services/SharedMatrixAreas");
        const { MatrixVisitStore } = await import("../../src/pusher/services/MatrixVisitStore");
        const domain = randomUUID();
        const store = new MatrixVisitStore(domain);
        const room = "!visits:d";
        const user = "@alice:d";
        const matrix = {
            inviteUserToRoom: vi.fn().mockResolvedValue(undefined),
            preparePromotion: vi.fn().mockResolvedValue({ previous: 15, apply: vi.fn() }),
            restorePower: vi.fn().mockResolvedValue(undefined),
            kickUserFromRoom: vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue(undefined),
            membershipState: vi.fn().mockResolvedValue("join"),
        };
        const first = new SharedMatrixAreas(domain, matrix);
        const second = new SharedMatrixAreas(domain, matrix);
        const leave = await first.enter(room, user, true, () => false);
        const close = await second.enter(room, user, false, () => false);
        await store.update(room, async (state) => {
            const tabs = Object.values(state.accounts.get(user)?.tabs ?? {});
            expect(tabs).toHaveLength(2);
            for (const tab of tabs) if (tab.moderator) tab.until = 0;
            await state.save();
        });
        await second.sweep();
        expect(matrix.restorePower).toHaveBeenCalledWith(user, room, 15, expect.any(Function));
        await leave();
        expect(matrix.kickUserFromRoom).not.toHaveBeenCalled();
        await close();
        expect(await store.due()).toContain(room);
        await first.sweep();
        expect(matrix.kickUserFromRoom).toHaveBeenCalledTimes(2);
        expect(await store.due()).toEqual([]);
        const last = await first.enter(room, user, false, () => false);
        await second.deleteRoom(room, async () => {});
        await last();
        expect(matrix.kickUserFromRoom).toHaveBeenCalledTimes(2);
        expect(await redis.exists(`wa:matrix:v1:{${domain}}:room:${room}`)).toBe(0);
    });

    it.skipIf(!peer || !synapse)(
        "exchanges moderation with the Rust Synapse bot",
        async () => {
            if (!peer) throw new Error("Missing Matrix peer channel");
            const { ChatRoomAreas } = await import("../../src/pusher/services/ChatRoomAreas");
            const areas = new ChatRoomAreas(() => Promise.resolve(true));
            const control = redis.duplicate();
            await control.connect();
            try {
                const step = async (expected: string) => {
                    const command = await control.blPop(peer, 30);
                    if (!command) throw new Error("Rust peer did not respond");
                    const { action, room } = JSON.parse(command.element) as { action: string; room: string };
                    expect(action).toBe(expected);
                    if (action === "enter") await areas.enter(room, "@alice:matrix.test", true);
                    if (action === "leave") await areas.leave(room);
                    if (action === "close") await areas.close();
                    await control.rPush(peer + ":ack", action);
                };
                await step("enter");
                await step("leave");
                await step("enter");
                await step("close");
            } finally {
                control.destroy();
                await areas.close();
            }
        },
        60000,
    );
});
