import { afterEach, describe, expect, it, vi } from "vitest";
import { z } from "zod";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));
const decodeMock = vi.hoisted(() => vi.fn());
const encodeMock = vi.hoisted(() =>
    vi.fn((_frame: { nonce: number }) => ({
        finish: () => new Uint8Array([1]),
    })),
);
vi.mock("@workadventure/messages", () => ({
    FrontToPusherWebSocketMessage: {
        decode: decodeMock,
    },
    PusherToFrontWebSocketMessage: {
        encode: encodeMock,
    },
}));

import { CLIENT_DISCONNECTION_RETENTION_MS } from "../../src/pusher/enums/EnvironmentVariable";
import { WS_CLOSE_CODE_SESSION_DESTROYED } from "../../src/common/WebSocketCloseCodes";
import type { SocketData } from "../../src/pusher/models/Websocket/SocketData";
import { PusherRoomSocketController } from "../../src/pusher/services/PusherRoomSocketController";
import { PusherWebSocket, type RawSocket } from "../../src/pusher/services/PusherWebSocket";

type RegisteredHandlers = {
    upgrade: (res: unknown, req: unknown, context: unknown) => void;
    open: (socket: unknown) => void | Promise<void>;
    close: (socket: unknown, code?: number, message?: ArrayBuffer) => void | Promise<void>;
    message: (socket: unknown, data: ArrayBuffer) => void;
    drain: (socket: unknown) => void | Promise<void>;
};

describe("PusherRoomSocketController reconnect retention", () => {
    let registeredHandlers: RegisteredHandlers | undefined;

    afterEach(() => {
        vi.clearAllTimers();
        vi.useRealTimers();
        vi.restoreAllMocks();
        registeredHandlers = undefined;
    });

    it("keeps the tab context until the disconnection retention expires", async () => {
        vi.useFakeTimers();

        const controller = createController((handlers) => {
            registeredHandlers = handlers;
        });

        const socket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(socket);

        expect(getContextMap(controller).has("conn-1")).toBe(true);

        await registeredHandlers?.close(socket);
        await flushMicrotasks();

        expect(getContextMap(controller).has("conn-1")).toBe(true);

        vi.advanceTimersByTime(CLIENT_DISCONNECTION_RETENTION_MS - 1);
        expect(getContextMap(controller).has("conn-1")).toBe(true);

        vi.advanceTimersByTime(1);
        await flushMicrotasks();
        expect(getContextMap(controller).has("conn-1")).toBe(false);
    });

    it("delays logical cleanup so a closed transport can still be replaced", async () => {
        vi.useFakeTimers();

        const close = vi.fn();
        const controller = createController(
            (handlers) => {
                registeredHandlers = handlers;
            },
            vi.fn(),
            close,
        );

        const initialSocket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(initialSocket);

        const initialContext = getContextMap(controller).get("conn-1");
        expect(initialContext).toBeDefined();

        await registeredHandlers?.close(initialSocket);
        await flushMicrotasks();

        expect(close).not.toHaveBeenCalled();

        const reconnectSocket = createSocket({ tabId: "tab-1", clientLastReceivedNonce: 0 });
        await registeredHandlers?.open(reconnectSocket);

        vi.advanceTimersByTime(CLIENT_DISCONNECTION_RETENTION_MS);
        await flushMicrotasks();

        expect(close).not.toHaveBeenCalled();
        expect(getContextMap(controller).get("conn-1")).toBe(initialContext);
    });

    it("cancels the scheduled cleanup when the same tab reconnects in time", async () => {
        vi.useFakeTimers();

        const controller = createController((handlers) => {
            registeredHandlers = handlers;
        });

        const initialSocket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(initialSocket);

        const initialContext = getContextMap(controller).get("conn-1");
        expect(initialContext).toBeDefined();

        await registeredHandlers?.close(initialSocket);
        await flushMicrotasks();

        const reconnectSocket = createSocket({ tabId: "tab-1", clientLastReceivedNonce: 0 });
        await registeredHandlers?.open(reconnectSocket);

        vi.advanceTimersByTime(CLIENT_DISCONNECTION_RETENTION_MS);

        expect(getContextMap(controller).has("conn-1")).toBe(true);
    });

    it("creates a fresh context after the retention window expires", async () => {
        vi.useFakeTimers();

        const open = vi.fn();
        const controller = createController((handlers) => {
            registeredHandlers = handlers;
        }, open);

        const initialSocket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(initialSocket);
        await registeredHandlers?.close(initialSocket);
        await flushMicrotasks();

        vi.advanceTimersByTime(CLIENT_DISCONNECTION_RETENTION_MS);
        await flushMicrotasks();

        const reconnectSocket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(reconnectSocket);

        expect(open).toHaveBeenCalledTimes(2);
        expect(getContextMap(controller).get("conn-1")).toBeDefined();
    });

    it("runs logical cleanup when no replacement arrives before retention expires", async () => {
        vi.useFakeTimers();

        const close = vi.fn();
        createController(
            (handlers) => {
                registeredHandlers = handlers;
            },
            vi.fn(),
            close,
        );

        const initialSocket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(initialSocket);
        await registeredHandlers?.close(initialSocket);
        await flushMicrotasks();

        expect(close).not.toHaveBeenCalled();

        vi.advanceTimersByTime(CLIENT_DISCONNECTION_RETENTION_MS);
        await flushMicrotasks();

        expect(close).toHaveBeenCalledTimes(1);
    });

    it("runs logical cleanup immediately on normal client close", async () => {
        vi.useFakeTimers();

        const close = vi.fn();
        const controller = createController(
            (handlers) => {
                registeredHandlers = handlers;
            },
            vi.fn(),
            close,
        );

        const socket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(socket);
        await registeredHandlers?.close(socket, 1000, new TextEncoder().encode("Page unloading").buffer);
        await flushMicrotasks();

        expect(close).toHaveBeenCalledWith(expect.any(PusherWebSocket), 1000, "Page unloading");
        expect(getContextMap(controller).has("conn-1")).toBe(false);

        vi.advanceTimersByTime(CLIENT_DISCONNECTION_RETENTION_MS);
        await flushMicrotasks();

        expect(close).toHaveBeenCalledTimes(1);
    });

    it("does not retain the tab context after the pusher destroyed the session", async () => {
        vi.useFakeTimers();

        const close = vi.fn();
        const controller = createController(
            (handlers) => {
                registeredHandlers = handlers;
            },
            vi.fn(),
            close,
        );

        const socket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(socket);
        await registeredHandlers?.close(
            socket,
            WS_CLOSE_CODE_SESSION_DESTROYED,
            new TextEncoder().encode("Back lost").buffer,
        );
        await flushMicrotasks();

        expect(close).toHaveBeenCalledWith(expect.any(PusherWebSocket), WS_CLOSE_CODE_SESSION_DESTROYED, "Back lost");
        expect(getContextMap(controller).has("tab-1")).toBe(false);
    });

    it("queues outgoing messages while a transport is closed and flushes them after replacement", async () => {
        vi.useFakeTimers();

        const controller = createController((handlers) => {
            registeredHandlers = handlers;
        });

        const initialSocket = createSocket({ tabId: "tab-1" });
        await registeredHandlers?.open(initialSocket);

        const wrapper = getContextMap(controller).get("conn-1") as PusherWebSocket;
        wrapper.send({ message: undefined });

        const initialContext = getContextMap(controller).get("conn-1");
        expect(initialContext).toBeDefined();

        await registeredHandlers?.close(initialSocket);
        await flushMicrotasks();

        wrapper.send({ message: undefined });
        expect(getSendMock(initialSocket)).toHaveBeenCalledTimes(1);

        const reconnectSocket = createSocket({ tabId: "tab-1", clientLastReceivedNonce: 1 });
        await registeredHandlers?.open(reconnectSocket);

        expect(getSendMock(reconnectSocket)).toHaveBeenCalledTimes(1);
    });

    it("rejects a reconnect when the previous logical connection is no longer retained", async () => {
        vi.useFakeTimers();

        const open = vi.fn();
        createController((handlers) => {
            registeredHandlers = handlers;
        }, open);

        const reconnectSocket = createSocket({ tabId: "tab-1", clientLastReceivedNonce: 4 });
        await registeredHandlers?.open(reconnectSocket);

        expect(open).not.toHaveBeenCalled();
        expect(getEndMock(reconnectSocket)).toHaveBeenCalledWith(
            1008,
            "Cannot replace socket: previous connection not retained",
        );
    });

    it("ignores late frames from replaced and closed transports", async () => {
        vi.useFakeTimers();
        createController((handlers) => {
            registeredHandlers = handlers;
        });
        const old = createSocket();
        const current = createSocket({ clientLastReceivedNonce: 0 });
        await registeredHandlers?.open(old);
        await registeredHandlers?.open(current);
        decodeMock.mockReset().mockReturnValue({ nonce: 1, message: {} });
        registeredHandlers?.message(old, new ArrayBuffer(0));
        await registeredHandlers?.close(old);
        registeredHandlers?.message(old, new ArrayBuffer(0));
        expect(decodeMock).not.toHaveBeenCalled();
        registeredHandlers?.message(current, new ArrayBuffer(0));
        expect(decodeMock).toHaveBeenCalledOnce();
    });

    it("ignores duplicated actions but ends a session missing an earlier action", () => {
        vi.useFakeTimers();
        const socket = createSocket();
        const wrapper = createPusherWebSocket(socket);
        const bytes = new ArrayBuffer(0);
        const action = { message: undefined };
        decodeMock.mockReturnValue({ nonce: 1, message: action });
        expect(wrapper.decodeIncomingMessage(bytes)).toBe(action);
        expect(wrapper.decodeIncomingMessage(bytes)).toBeUndefined();
        expect(getEndMock(socket)).not.toHaveBeenCalled();
        decodeMock.mockReturnValue({ nonce: 3, message: action });
        expect(wrapper.decodeIncomingMessage(bytes)).toBeUndefined();
        expect(getEndMock(socket)).toHaveBeenCalledWith(WS_CLOSE_CODE_SESSION_DESTROYED, "Missing client message");
    });

    it("rejects oversized broadcasts once while allowing subsequent editor uploads", () => {
        vi.useFakeTimers();
        const wrapper = createPusherWebSocket(createSocket());
        const send = vi.spyOn(wrapper, "send");
        const limit = 4 * 1024 * 1024;
        const bytes = new ArrayBuffer(limit + 1);
        const action = { message: { $case: "itemEventMessage" } };
        decodeMock.mockReturnValue({ nonce: 1, message: action });
        expect(wrapper.decodeIncomingMessage(new Uint8Array(bytes, 0, limit))).toBe(action);
        decodeMock.mockReturnValue({ nonce: 2, message: action });
        expect(wrapper.decodeIncomingMessage(bytes)).toBeUndefined();
        expect(wrapper.decodeIncomingMessage(bytes)).toBeUndefined();
        expect(send).toHaveBeenCalledOnce();
        expect(send).toHaveBeenCalledWith({ message: { $case: "errorMessage", errorMessage: expect.anything() } });

        const query = { id: 7, query: { $case: "sendEventQuery" } };
        decodeMock.mockReturnValue({ nonce: 3, message: { message: { $case: "queryMessage", queryMessage: query } } });
        expect(wrapper.decodeIncomingMessage(bytes)).toBeUndefined();
        expect(send).toHaveBeenLastCalledWith({
            message: {
                $case: "answerMessage",
                answerMessage: { id: 7, answer: expect.objectContaining({ $case: "error" }) },
            },
        });
        const upload = { message: { $case: "editMapCommandMessage" } };
        decodeMock.mockReturnValue({ nonce: 4, message: upload });
        expect(wrapper.decodeIncomingMessage(bytes)).toBe(upload);
    });

    it("lets the wrapper flush queued messages on drain even without an application drain handler", async () => {
        const controller = createController((handlers) => {
            registeredHandlers = handlers;
        });

        const socket = createSocket({ tabId: "tab-1" });
        getSendMock(socket).mockReturnValueOnce(0).mockReturnValue(1);

        await registeredHandlers?.open(socket);

        const wrapper = getContextMap(controller).get("conn-1") as PusherWebSocket;
        wrapper.send({ message: undefined });
        wrapper.send({ message: undefined });

        expect(getSendMock(socket)).toHaveBeenCalledTimes(1);

        await registeredHandlers?.drain(socket);

        // The message held behind the backpressured one is flushed; the backpressured one is not sent again.
        expect(getSendMock(socket)).toHaveBeenCalledTimes(2);
    });
});

describe("PusherRoomSocketController transport resume identity", () => {
    afterEach(() => {
        vi.clearAllTimers();
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    const canReplace = (controller: PusherRoomSocketController, query: object, retained?: PusherWebSocket) =>
        (
            controller as unknown as {
                canReplaceTransportWithoutUpgrade: (
                    query: object,
                    protocol: string,
                    retained?: PusherWebSocket,
                ) => boolean;
            }
        ).canReplaceTransportWithoutUpgrade(query, "token", retained);

    it("only resumes onto a retained connection with the same token and room", () => {
        const controller = createController(() => {});
        const retained = createPusherWebSocket(createSocket({ token: "token", roomId: "room-id" }));

        expect(canReplace(controller, { roomId: "room-id" }, retained)).toBe(true);
        expect(canReplace(controller, { roomId: "another-room" }, retained)).toBe(false);
        expect(canReplace(controller, { roomId: "room-id" }, undefined)).toBe(false);
    });

    it("preserves the original room when a renewed token tries to resume in another room", async () => {
        let handlers: RegisteredHandlers | undefined;
        createController((h) => {
            handlers = h;
        });
        const initial = createSocket({ connectionId: "current" });
        await handlers?.open(initial);

        const resume = { connectionId: "current", token: "renewed", clientLastReceivedNonce: 0 };
        const other = createSocket({ ...resume, roomId: "another-room" });
        await handlers?.open(other);
        expect(getEndMock(other)).toHaveBeenCalledWith(1008, "Cannot replace socket: room mismatch");
        expect(getEndMock(initial)).not.toHaveBeenCalled();

        const original = createSocket(resume);
        await handlers?.open(original);
        expect(getEndMock(original)).not.toHaveBeenCalled();
        expect(getEndMock(initial)).toHaveBeenCalledWith(1008, "Replaced by a reconnected socket");
    });

    it("refuses a resume from a WorkAdventureWebSocket that never opened a connection here", async () => {
        let handlers: RegisteredHandlers | undefined;
        const controller = createController((h) => {
            handlers = h;
        });

        const initialSocket = createSocket({ connectionId: "current" });
        await handlers?.open(initialSocket);
        const retained = getContextMap(controller).get("current");

        const stale = createSocket({ connectionId: "stale", clientLastReceivedNonce: 7 });
        await handlers?.open(stale);
        expect(getEndMock(stale)).toHaveBeenCalledWith(1008, "Cannot replace socket: previous connection not retained");
        expect(getContextMap(controller).get("current")).toBe(retained);

        const legitimate = createSocket({ connectionId: "current", clientLastReceivedNonce: 0 });
        await handlers?.open(legitimate);
        expect(getEndMock(legitimate)).not.toHaveBeenCalled();
        expect(getEndMock(initialSocket)).toHaveBeenCalledWith(1008, "Replaced by a reconnected socket");
    });

    it("does not retain a connection from a front that sends no connection id", async () => {
        vi.useFakeTimers();
        let handlers: RegisteredHandlers | undefined;
        const close = vi.fn();
        const controller = createController(
            (h) => {
                handlers = h;
            },
            vi.fn(),
            close,
        );

        const socket = createSocket({ connectionId: undefined });
        await handlers?.open(socket);
        expect(getContextMap(controller).size).toBe(0);

        await handlers?.close(socket, 1006);
        await flushMicrotasks();
        expect(close).toHaveBeenCalledTimes(1);

        const resume = createSocket({ connectionId: undefined, clientLastReceivedNonce: 0 });
        await handlers?.open(resume);
        expect(getEndMock(resume)).toHaveBeenCalledWith(
            1008,
            "Cannot replace socket: previous connection not retained",
        );
    });

    it("rejects a replacement socket carrying a different connection id", () => {
        const previous = createPusherWebSocket(createSocket({ connectionId: "a" }));
        const replacement = createSocket({ connectionId: "b" });

        expect(previous.replaceSocket(replacement, 0)).toBe(false);
        expect(getEndMock(replacement)).toHaveBeenCalledWith(1008, "Cannot replace socket: connection id mismatch");
    });
});

describe("PusherRoomSocketController rejected connection", () => {
    afterEach(() => {
        vi.restoreAllMocks();
    });

    // The front drops any frame numbered at or below the last one it received, and the 1000 close that follows
    // the error frame stops its retries: a resume answered with nonce 1 used to leave the tab silently dead.
    it.each([
        { query: "tabId=tab-1", expectedNonce: 1 },
        { query: "tabId=tab-1&lastReceivedNonce=13", expectedNonce: 14 },
    ])("sends the error frame of $query as nonce $expectedNonce", async ({ query, expectedNonce }) => {
        let handlers: RegisteredHandlers | undefined;
        createController(
            (h) => {
                handlers = h;
            },
            vi.fn(),
            vi.fn(),
            ({ reject }) =>
                reject({ rejected: true, reason: "tokenInvalid", message: "Token expired", roomId: "room-id" }),
        );
        const res = { onAborted: vi.fn(), cork: (callback: () => void) => callback(), upgrade: vi.fn() };
        const req = { getHeader: () => "", getQuery: () => query, getMethod: () => "GET", getUrl: () => "/test" };

        handlers?.upgrade(res, req, {});
        await flushMicrotasks();

        const socket = createSocket(res.upgrade.mock.calls[0][0]);
        await handlers?.open(socket);
        await flushMicrotasks();

        expect(encodeMock.mock.lastCall?.[0]).toMatchObject({
            nonce: expectedNonce,
        });
        expect(getEndMock(socket)).toHaveBeenCalledWith(1000, "Error message sent");
    });

    it("answers a failed upgrade with an internal error without reading req after the handler returned", async () => {
        vi.spyOn(console, "error").mockImplementation(() => {});
        let handlers: RegisteredHandlers | undefined;
        createController(
            (h) => {
                handlers = h;
            },
            vi.fn(),
            vi.fn(),
            () => Promise.reject(new Error("admin unreachable")),
        );
        let handlerReturned = false;
        const read = <T>(value: T) => {
            if (handlerReturned) {
                throw new Error("uWS.HttpRequest must not be accessed after await or route handler return.");
            }
            return value;
        };
        const res = { onAborted: vi.fn(), cork: (callback: () => void) => callback(), upgrade: vi.fn() };
        const req = {
            getHeader: () => read(""),
            getQuery: () => read("tabId=tab-1&lastReceivedNonce=13"),
            getMethod: () => read("GET"),
            getUrl: () => read("/test"),
        };

        handlers?.upgrade(res, req, {});
        handlerReturned = true;
        await flushMicrotasks();

        expect(res.upgrade.mock.calls[0][0]).toMatchObject({
            rejected: true,
            error: { code: "internal_error", details: "admin unreachable" },
            clientLastReceivedNonce: 13,
        });
    });
});

describe("PusherWebSocket backpressure", () => {
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("rejects a future nonce without displacing the active socket", () => {
        vi.useFakeTimers();
        const socket = createSocket();
        const wrapper = createPusherWebSocket(socket);
        wrapper.send({ message: undefined });
        const replacement = createSocket();
        expect(wrapper.replaceSocket(replacement, 2)).toBe(false);
        expect(getEndMock(replacement)).toHaveBeenCalledWith(
            1008,
            "Cannot replace socket: server is missing messages to replay",
        );
        expect(wrapper.isCurrentTransport(socket)).toBe(true);
    });

    it("accepts only an up-to-date client after all stored messages expire", () => {
        vi.useFakeTimers();
        const wrapper = createPusherWebSocket(createSocket());
        wrapper.send({ message: undefined });
        vi.advanceTimersByTime(CLIENT_DISCONNECTION_RETENTION_MS);
        wrapper.handleTransportClosed();

        const stale = createSocket();
        expect(wrapper.replaceSocket(stale, 0)).toBe(false);
        expect(getEndMock(stale)).toHaveBeenCalledWith(
            1008,
            "Cannot replace socket: server is missing messages to replay",
        );
        const current = createSocket();
        expect(wrapper.replaceSocket(current, 1)).toBe(true);
        expect(getSendMock(current)).not.toHaveBeenCalled();
        wrapper.send({ message: undefined });
        expect(getSendMock(current)).toHaveBeenCalledOnce();
    });

    it("ends the session instead of sending a later frame past an expired dropped frame", () => {
        vi.useFakeTimers();
        const socket = createSocket();
        getSendMock(socket).mockReturnValueOnce(2);
        const wrapper = createPusherWebSocket(socket);
        wrapper.send({ message: undefined });
        vi.advanceTimersByTime(CLIENT_DISCONNECTION_RETENTION_MS);
        wrapper.send({ message: undefined });
        wrapper.handleDrain();

        expect(getSendMock(socket)).toHaveBeenCalledOnce();
        expect(getEndMock(socket)).toHaveBeenCalledWith(
            WS_CLOSE_CODE_SESSION_DESTROYED,
            "Cannot deliver expired messages",
        );
    });

    it("records messages without attempting new sends while waiting for drain", () => {
        const socket = createSocket();
        getSendMock(socket).mockReturnValueOnce(0).mockReturnValue(1);
        const wrapper = createPusherWebSocket(socket);

        expect(wrapper.send({ message: undefined })).toBe(0);
        expect(wrapper.send({ message: undefined })).toBe(0);
        expect(getSendMock(socket)).toHaveBeenCalledTimes(1);

        wrapper.handleDrain();

        // Only the second message is sent on drain: the first one is already buffered by uWS.
        expect(getSendMock(socket)).toHaveBeenCalledTimes(2);
    });

    it("never hands a backpressured message to uWS twice, however many drains happen", () => {
        const socket = createSocket();
        getSendMock(socket).mockReturnValue(0);
        const wrapper = createPusherWebSocket(socket);

        wrapper.send({ message: undefined });
        expect(getSendMock(socket)).toHaveBeenCalledTimes(1);

        wrapper.handleDrain();
        wrapper.handleDrain();

        // uWS returned 0: it buffered the payload and will deliver it. Sending it again on every drain
        // delivers it to the client several times (duplicate query answers, ghost users...).
        expect(getSendMock(socket)).toHaveBeenCalledTimes(1);
    });

    it("sends a dropped message again on drain", () => {
        const socket = createSocket();
        getSendMock(socket).mockReturnValueOnce(2).mockReturnValue(1);
        const wrapper = createPusherWebSocket(socket);

        wrapper.send({ message: undefined });
        wrapper.send({ message: undefined });
        expect(getSendMock(socket)).toHaveBeenCalledTimes(1);

        wrapper.handleDrain();

        // uWS returned 2: maxBackpressure was reached and the payload was never queued, so both the
        // dropped message and the one held behind it must be sent.
        expect(getSendMock(socket)).toHaveBeenCalledTimes(3);
    });

    it("resumes at the next unsent message when drain hits backpressure again", () => {
        const socket = createSocket();
        getSendMock(socket).mockReturnValueOnce(0).mockReturnValueOnce(0).mockReturnValue(1);
        const wrapper = createPusherWebSocket(socket);

        wrapper.send({ message: undefined });
        wrapper.send({ message: undefined });
        wrapper.send({ message: undefined });
        expect(getSendMock(socket)).toHaveBeenCalledTimes(1);

        // Second message backpressures too, so the third one stays held.
        wrapper.handleDrain();
        expect(getSendMock(socket)).toHaveBeenCalledTimes(2);

        wrapper.handleDrain();
        expect(getSendMock(socket)).toHaveBeenCalledTimes(3);

        // Every payload reached uWS exactly once.
        expect(new Set(getSendMock(socket).mock.calls.map(([payload]) => payload)).size).toBe(3);
    });
});

function createController(
    registerHandlers: (handlers: RegisteredHandlers) => void,
    openHandler: (socket: unknown) => void | Promise<void> = vi.fn(),
    closeHandler: (socket: unknown) => void | Promise<void> = vi.fn(),
    upgradeHandler: Parameters<PusherRoomSocketController["ws"]>[1]["upgrade"] = vi.fn(),
) {
    const app = {
        ws: vi.fn((_path: string, handlers: unknown) => {
            registerHandlers(handlers as RegisteredHandlers);
        }),
    };

    const controller = new PusherRoomSocketController(app as never);
    controller.ws("/test", {
        queryValidator: z.object({ tabId: z.string() }) as never,
        upgrade: upgradeHandler,
        open: openHandler,
        rejectedOpen: vi.fn(),
        reconnect: vi.fn(),
        message: vi.fn(),
        close: closeHandler,
    });

    return controller;
}

function getContextMap(controller: PusherRoomSocketController): Map<string, unknown> {
    return (controller as unknown as { retainedByConnectionId: Map<string, unknown> }).retainedByConnectionId;
}

function createSocket(overrides: Partial<SocketData> = {}): RawSocket {
    const socketData: SocketData = {
        rejected: false,
        token: "token",
        roomId: "room-id",
        userId: 1,
        userUuid: "user-uuid",
        isLogged: true,
        ipAddress: "127.0.0.1",
        characterTextures: [],
        companionTexture: undefined,
        lastCommandId: undefined,
        tags: [],
        visitCardUrl: null,
        userRoomToken: undefined,
        activatedInviteUser: undefined,
        applications: null,
        canEdit: false,
        spaceUserId: "space-user-id",
        backConnection: undefined,
        joinedRoom: false,
        listenedZones: new Set(),
        pusherRoom: undefined,
        spaces: new Set(),
        joinSpacesPromise: new Map(),
        chatID: undefined,
        world: "world",
        roomName: "room-name",
        microphoneState: false,
        cameraState: false,
        lastActivityAtMs: Date.now(),
        tabId: "tab-1",
        connectionId: "conn-1",
        attendeesState: false,
        queryAbortControllers: new Map(),
        canRecord: false,
        name: "name",
        viewport: {} as never,
        availabilityStatus: "online" as never,
        ...overrides,
    };

    const sendMock = vi.fn().mockReturnValue(1);

    const endMock = vi.fn();

    return {
        getUserData: vi.fn(() => socketData),
        send: sendMock,
        sendMock,
        ping: vi.fn(),
        end: endMock,
        endMock,
        getBufferedAmount: vi.fn().mockReturnValue(0),
    } as unknown as RawSocket;
}

function createPusherWebSocket(socket: RawSocket): PusherWebSocket {
    return new PusherWebSocket(socket);
}

function getSendMock(socket: RawSocket): ReturnType<typeof vi.fn> {
    return (socket as unknown as { sendMock: ReturnType<typeof vi.fn> }).sendMock;
}

function getEndMock(socket: RawSocket): ReturnType<typeof vi.fn> {
    return (socket as unknown as { endMock: ReturnType<typeof vi.fn> }).endMock;
}

async function flushMicrotasks(): Promise<void> {
    await Promise.resolve();
    await Promise.resolve();
}
