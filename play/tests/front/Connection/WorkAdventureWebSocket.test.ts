// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../../src/front/Enum/EnvironmentVariable.ts", () => import("../mocks/frontEnvironmentVariableMock"));
vi.mock("../../../src/front/Administration/AnalyticsClient", () => ({
    analyticsClient: { trackAdminEvent: vi.fn() },
}));

import { FrontToPusherWebSocketMessage } from "@workadventure/messages";
import { WS_CLOSE_CODE_SESSION_DESTROYED } from "../../../src/common/WebSocketCloseCodes";
import { WorkAdventureWebSocket } from "../../../src/front/Connection/WorkAdventureWebSocket";

class FakeWebSocket extends EventTarget {
    public static instances: FakeWebSocket[] = [];
    public readyState: number = WebSocket.CONNECTING;
    public binaryType = "blob";
    public send = vi.fn();
    public close = vi.fn();

    constructor(public readonly url: string) {
        super();
        FakeWebSocket.instances.push(this);
    }

    public serverCloses(code: number): void {
        this.readyState = WebSocket.CLOSED;
        this.dispatchEvent(new CloseEvent("close", { code, reason: "", wasClean: true }));
    }
}

describe("WorkAdventureWebSocket close codes", () => {
    let socket: WorkAdventureWebSocket | undefined;

    beforeEach(() => {
        vi.useFakeTimers();
        FakeWebSocket.instances = [];
        WorkAdventureWebSocket.setWebsocketFactory((url) => new FakeWebSocket(url) as unknown as WebSocket);
    });

    afterEach(() => {
        // Detaches the window listeners of whichever fake transport is current.
        socket?.close();
        socket = undefined;
        WorkAdventureWebSocket.setWebsocketFactory(null);
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("sends queued actions on first open and replays them in order after a drop", () => {
        socket = new WorkAdventureWebSocket("ws://pusher/ws/room?tabId=tab");
        const first = FakeWebSocket.instances[0];
        const nonces = (transport: FakeWebSocket) =>
            transport.send.mock.calls.map(([bytes]) => FrontToPusherWebSocketMessage.decode(bytes).nonce);
        socket.send({ message: undefined });
        expect(first.send).not.toHaveBeenCalled();
        first.readyState = WebSocket.OPEN;
        first.dispatchEvent(new Event("open"));
        socket.send({ message: undefined });
        expect(nonces(first)).toEqual([1, 2]);

        first.serverCloses(1006);
        socket.send({ message: undefined });
        vi.advanceTimersByTime(500);
        const replacement = FakeWebSocket.instances[1];
        replacement.readyState = WebSocket.OPEN;
        replacement.dispatchEvent(new Event("open"));
        expect(nonces(replacement)).toEqual([1, 2, 3]);
    });

    it("resumes the transport after a transient close", () => {
        socket = new WorkAdventureWebSocket("ws://pusher/ws/room?tabId=tab");
        const onclose = vi.fn();
        socket.onclose = onclose;

        FakeWebSocket.instances[0].serverCloses(1006);
        vi.advanceTimersByTime(10_000);

        expect(onclose).not.toHaveBeenCalled();
        expect(FakeWebSocket.instances).toHaveLength(2);
        expect(new URL(FakeWebSocket.instances[1].url).searchParams.get("lastReceivedNonce")).toBe("0");
    });

    it("keeps the connection when a navigation is cancelled after beforeunload, closes it on pagehide", () => {
        socket = new WorkAdventureWebSocket("ws://pusher/ws/room?tabId=tab");

        // The desktop app opening a link in the system browser: beforeunload, then no pagehide.
        window.dispatchEvent(new Event("beforeunload"));
        expect(FakeWebSocket.instances[0].close).not.toHaveBeenCalled();

        window.dispatchEvent(new Event("pagehide"));
        expect(FakeWebSocket.instances[0].close).toHaveBeenCalledWith(1000, "Page unloading");
    });

    it.each([1008, WS_CLOSE_CODE_SESSION_DESTROYED])("stops retrying after terminal close %i", (code) => {
        socket = new WorkAdventureWebSocket("ws://pusher/ws/room?tabId=tab");
        const onclose = vi.fn();
        socket.onclose = onclose;

        FakeWebSocket.instances[0].serverCloses(code);
        vi.advanceTimersByTime(10_000);

        expect(onclose).toHaveBeenCalledOnce();
        expect(onclose.mock.calls[0][0].code).toBe(code);
        expect(FakeWebSocket.instances).toHaveLength(1);
    });
});
