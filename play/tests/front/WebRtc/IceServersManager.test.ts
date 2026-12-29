import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../../src/front/Enum/EnvironmentVariable", () => ({ TURN_CREDENTIALS_RENEWAL_TIME: 1_000 }));

const RENEWAL_TIME = 1_000;

import { iceServersManager } from "../../../src/front/WebRtc/IceServersManager";

function iceServersAnswer(username: string) {
    return { iceServers: [{ urls: ["turn:turn.example.com:3478"], username, credential: "secret" }] };
}

describe("IceServersManager", () => {
    afterEach(() => {
        iceServersManager.finalize();
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("starts a fresh lookup when another room opens during the initial request", async () => {
        vi.useFakeTimers();
        let finish!: (result: ReturnType<typeof iceServersAnswer>) => void;
        const first = new Promise<ReturnType<typeof iceServersAnswer>>((resolve) => {
            finish = resolve;
        });
        const queryIceServers = vi.fn().mockReturnValueOnce(first).mockResolvedValue(iceServersAnswer("current"));
        const room = { queryIceServers } as never;
        iceServersManager.init(room);
        iceServersManager.init(room);
        finish(iceServersAnswer("stale"));
        expect((await iceServersManager.getIceServersConfig())[0].username).toBe("current");
        expect(queryIceServers).toHaveBeenCalledTimes(2);
        expect((await iceServersManager.getIceServersConfig())[0].username).toBe("current");
    });

    it("does not let the old scene abort renewal for the new room", async () => {
        vi.useFakeTimers();
        const previous = new AbortController();
        const queryIceServers = vi.fn().mockResolvedValue(iceServersAnswer("renewed"));
        iceServersManager.init({ queryIceServers } as never, previous.signal, []);
        iceServersManager.init({ queryIceServers } as never, undefined, []);
        previous.abort();
        await vi.advanceTimersByTimeAsync(RENEWAL_TIME);
        expect(queryIceServers).toHaveBeenCalledTimes(1);
    });

    it.each([true, false])("does not restart renewal after abort (success = %s)", async (success) => {
        vi.useFakeTimers();
        vi.spyOn(console, "error").mockImplementation(() => {});
        const controller = new AbortController();
        const queryIceServers = success
            ? vi.fn().mockResolvedValue(iceServersAnswer("expired"))
            : vi.fn().mockRejectedValue(new Error("disconnected"));
        iceServersManager.init({ queryIceServers } as never, controller.signal);
        controller.abort();
        await vi.advanceTimersByTimeAsync(30_000);
        expect(queryIceServers).toHaveBeenCalledTimes(1);
        await expect(iceServersManager.getIceServersConfig()).rejects.toThrow("not initialized");
    });

    it("queries fresh credentials at each renewal instead of serving the cached set", async () => {
        vi.useFakeTimers();
        const queryIceServers = vi
            .fn()
            .mockResolvedValueOnce(iceServersAnswer("first"))
            .mockResolvedValueOnce(iceServersAnswer("second"));

        iceServersManager.init({ queryIceServers } as never);

        expect((await iceServersManager.getIceServersConfig())[0].username).toBe("first");

        await vi.advanceTimersByTimeAsync(RENEWAL_TIME);

        expect(queryIceServers).toHaveBeenCalledTimes(2);
        expect((await iceServersManager.getIceServersConfig())[0].username).toBe("second");
    });

    it("keeps serving the previous credentials while a renewal is in flight", async () => {
        vi.useFakeTimers();
        let resolveSecond: (value: unknown) => void = () => {};
        const queryIceServers = vi
            .fn()
            .mockResolvedValueOnce(iceServersAnswer("first"))
            .mockImplementationOnce(
                () =>
                    new Promise((resolve) => {
                        resolveSecond = resolve;
                    }),
            );

        iceServersManager.init({ queryIceServers } as never);
        await iceServersManager.getIceServersConfig();

        await vi.advanceTimersByTimeAsync(RENEWAL_TIME);

        expect((await iceServersManager.getIceServersConfig())[0].username).toBe("first");
        resolveSecond(iceServersAnswer("second"));
        await vi.advanceTimersByTimeAsync(0);
        expect((await iceServersManager.getIceServersConfig())[0].username).toBe("second");
    });
});
