import { describe, expect, it, vi } from "vitest";
import { AudioIngest } from "@workadventure/messages";
import type { UplinkSocket } from "../../../src/front/AudioCapture/AudioCaptureUplink";
import { AudioCaptureUplink } from "../../../src/front/AudioCapture/AudioCaptureUplink";

class FakeSocket implements UplinkSocket {
    readyState = 0;
    bufferedAmount = 0;
    binaryType: BinaryType = "blob";
    sent: AudioIngest.AudioClientMessage[] = [];
    closed = false;
    onopen: ((event: Event) => void) | null = null;
    onmessage: ((event: MessageEvent) => void) | null = null;
    onclose: ((event: CloseEvent) => void) | null = null;
    send(data: Uint8Array): void {
        this.sent.push(AudioIngest.AudioClientMessage.decode(data));
    }
    close(): void {
        this.closed = true;
    }
    open(): void {
        this.readyState = 1;
        this.onopen?.(new Event("open"));
    }
    receive(message: AudioIngest.AudioServerMessage["message"]): void {
        const bytes = AudioIngest.AudioServerMessage.encode({ message }).finish();
        this.onmessage?.(new MessageEvent("message", { data: bytes.slice().buffer }));
    }
    drop(): void {
        this.readyState = 3;
        this.onclose?.(new Event("close") as CloseEvent);
    }
    framesSeqs(): number[] {
        return this.sent.flatMap((m) => (m.message?.$case === "frames" ? [m.message.frames.seq] : []));
    }
}

function setup(maxUnacked?: number) {
    const sockets: FakeSocket[] = [];
    const requestToken = vi.fn();
    const onStopped = vi.fn();
    const onUnreachable = vi.fn();
    const clockNow = vi.fn((): { perfNowMs: number; sampleIndex: number } | undefined => ({
        perfNowMs: 0,
        sampleIndex: 0,
    }));
    const uplink = new AudioCaptureUplink({
        gatewayUrl: "wss://gateway/audio",
        trackId: "track-1",
        preSkip: 312,
        encoder: "webcodecs",
        maxUnacked,
        encodeStats: () => ({ encodeMsPerSecondP50: 1.5, encodeMsPerSecondP95: 4 }),
        requestToken,
        onStopped,
        onUnreachable,
        clockNow,
        openSocket: () => {
            const socket = new FakeSocket();
            sockets.push(socket);
            return socket;
        },
    });
    return { uplink, sockets, requestToken, onStopped, onUnreachable, clockNow };
}

const packet = (n: number) => [new Uint8Array([n])];

describe("AudioCaptureUplink", () => {
    it("says hello, waits for the gateway's ack, then sends what it buffered", () => {
        const { uplink, sockets } = setup();
        uplink.setToken("token-1");
        uplink.sendFrames(0, packet(1));
        uplink.sendFrames(960, packet(2));
        const socket = sockets[0];
        socket.open();
        expect(socket.sent[0].message).toMatchObject({
            $case: "hello",
            hello: { token: "token-1", trackId: "track-1", preSkip: 312, encoder: "webcodecs" },
        });
        expect(socket.framesSeqs()).toEqual([]);

        socket.receive({ $case: "ack", ack: { seq: 0 } });
        expect(socket.framesSeqs()).toEqual([1, 2]);
        uplink.sendFrames(1920, packet(3));
        expect(socket.framesSeqs()).toEqual([1, 2, 3]);

        socket.receive({ $case: "ack", ack: { seq: 2 } });
        expect(uplink.pendingBatches).toBe(1);
    });

    it("asks for a new token after a cut and replays only what the gateway has not stored", () => {
        vi.useFakeTimers();
        const { uplink, sockets, requestToken } = setup();
        uplink.setToken("token-1");
        sockets[0].open();
        sockets[0].receive({ $case: "ack", ack: { seq: 0 } });
        uplink.sendFrames(0, packet(1));
        uplink.sendFrames(960, packet(2));
        sockets[0].drop();
        uplink.sendFrames(1920, packet(3));
        vi.advanceTimersByTime(2000);
        expect(requestToken).toHaveBeenCalledOnce();

        uplink.setToken("token-2");
        sockets[1].open();
        sockets[1].receive({ $case: "ack", ack: { seq: 1 } }); // seq 1 had made it before the cut.
        expect(sockets[1].framesSeqs()).toEqual([2, 3]);
        vi.useRealTimers();
    });

    it("asks for the token again until it gets one, and no more once stopped", () => {
        vi.useFakeTimers();
        const { uplink, sockets, requestToken } = setup();
        uplink.setToken("token-1");
        sockets[0].drop();
        vi.advanceTimersByTime(2_000);
        expect(requestToken).toHaveBeenCalledTimes(1);
        vi.advanceTimersByTime(20_000);
        expect(requestToken).toHaveBeenCalledTimes(3);

        uplink.setToken("token-2");
        vi.advanceTimersByTime(60_000);
        expect(requestToken).toHaveBeenCalledTimes(3);

        sockets[1].drop();
        vi.advanceTimersByTime(2_000);
        expect(requestToken).toHaveBeenCalledTimes(4);
        uplink.stop("test");
        vi.advanceTimersByTime(60_000);
        expect(requestToken).toHaveBeenCalledTimes(4);
        vi.useRealTimers();
    });

    it("keeps five minutes of batches by default, less than the gateway's Redis stream holds", () => {
        const { uplink } = setup();
        for (let i = 0; i < 3100; i++) {
            uplink.sendSilence(i * 4800, 4800);
        }
        expect(uplink.pendingBatches).toBe(3000);
        expect(uplink.stats.droppedSamples).toBe(100 * 4800);
    });

    it("says once that the gateway is unreachable when no gateway acknowledged it in 30 s", () => {
        vi.useFakeTimers();
        const unreachable = setup();
        unreachable.uplink.setToken("token-1");
        unreachable.sockets[0].drop();
        vi.advanceTimersByTime(60_000);
        expect(unreachable.onUnreachable).toHaveBeenCalledOnce();

        const reached = setup();
        reached.uplink.setToken("token-1");
        reached.sockets[0].open();
        reached.sockets[0].receive({ $case: "ack", ack: { seq: 0 } });
        vi.advanceTimersByTime(60_000);
        expect(reached.onUnreachable).not.toHaveBeenCalled();
        vi.useRealTimers();
    });

    it("answers a Pong with a SyncPoint, but not while the sample counter stands still", () => {
        const { uplink, sockets, clockNow } = setup();
        uplink.setToken("token-1");
        const socket = sockets[0];
        socket.open();
        const syncs = () => socket.sent.filter((m) => m.message?.$case === "sync").length;
        socket.receive({ $case: "pong", pong: { clientPerfNowMs: 0, serverTimeMs: 0 } });
        expect(syncs()).toBe(1);

        clockNow.mockReturnValue(undefined);
        socket.receive({ $case: "pong", pong: { clientPerfNowMs: 0, serverTimeMs: 0 } });
        expect(syncs()).toBe(1);
    });

    it("ends once everything is acknowledged and stops on the gateway's Stop", () => {
        const { uplink, sockets, onStopped } = setup();
        uplink.setToken("token-1");
        sockets[0].open();
        sockets[0].receive({ $case: "ack", ack: { seq: 0 } });
        uplink.sendFrames(0, packet(1));
        uplink.end();
        expect(sockets[0].sent.some((m) => m.message?.$case === "end")).toBe(false);

        sockets[0].receive({ $case: "ack", ack: { seq: 1 } });
        expect(sockets[0].sent.at(-1)?.message).toEqual({
            $case: "end",
            end: {
                lastSeq: 1,
                stats: {
                    encodeMsPerSecondP50: 1.5,
                    encodeMsPerSecondP95: 4,
                    vad: false,
                    heardSamples: 0,
                    voicedSamples: 0,
                    vadMsPerSecond: 0,
                    resentBatches: 0,
                    droppedSamples: 0,
                },
            },
        });

        sockets[0].receive({ $case: "stop", stop: { reason: AudioIngest.Stop_Reason.ENDED } });
        expect(onStopped).toHaveBeenCalledWith("ENDED");
        expect(sockets[0].closed).toBe(true);
    });

    it("counts the batches it sends again after a cut", () => {
        vi.useFakeTimers();
        const { uplink, sockets } = setup();
        uplink.setToken("token-1");
        sockets[0].open();
        sockets[0].receive({ $case: "ack", ack: { seq: 0 } });
        uplink.sendFrames(0, packet(1));
        uplink.sendFrames(960, packet(2));
        sockets[0].drop();
        uplink.setToken("token-2");
        sockets[1].open();
        sockets[1].receive({ $case: "ack", ack: { seq: 0 } });

        expect(sockets[1].framesSeqs()).toEqual([1, 2]);
        expect(uplink.stats.resentBatches).toBe(2);
        vi.useRealTimers();
    });

    it("holds the batches while the socket is congested, and sends them once it drained", () => {
        const { uplink, sockets } = setup();
        uplink.setToken("token-1");
        const socket = sockets[0];
        socket.open();
        socket.receive({ $case: "ack", ack: { seq: 0 } });
        socket.bufferedAmount = 2 * 1024 * 1024;
        uplink.sendFrames(0, packet(1));
        uplink.sendFrames(960, packet(2));
        expect(socket.framesSeqs()).toEqual([]);

        socket.bufferedAmount = 512 * 1024; // Still above the low mark.
        uplink.sendFrames(1920, packet(3));
        expect(socket.framesSeqs()).toEqual([]);

        socket.bufferedAmount = 0;
        uplink.sendFrames(2880, packet(4));
        expect(socket.framesSeqs()).toEqual([1, 2, 3, 4]);
        expect(uplink.stats.resentBatches).toBe(0);
    });

    it("keeps a bounded buffer: past it, new audio is dropped and becomes a gap, not a hole in seq", () => {
        const { uplink, sockets } = setup(2);
        uplink.setToken("token-1");
        uplink.sendFrames(0, packet(1));
        uplink.sendFrames(960, packet(2));
        uplink.sendFrames(1920, [new Uint8Array([3]), new Uint8Array([3])]); // Dropped: the buffer holds 2.
        sockets[0].open();
        sockets[0].receive({ $case: "ack", ack: { seq: 2 } });
        uplink.sendFrames(3840, packet(4));

        const frames = sockets[0].sent.flatMap((m) => (m.message?.$case === "frames" ? [m.message.frames] : []));
        expect(frames.map((f) => [f.seq, f.firstSampleIndex])).toEqual([[3, 3840]]);
        expect(uplink.stats.droppedSamples).toBe(1920);
    });
});
