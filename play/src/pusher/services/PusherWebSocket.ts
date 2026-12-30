import type { WebSocket } from "uWebSockets.js";
import {
    FrontToPusherWebSocketMessage,
    PusherToFrontWebSocketMessage,
    type ServerToClientMessage,
    type ClientToServerMessage,
} from "@workadventure/messages";
import * as Sentry from "@sentry/node";
import { CLIENT_DISCONNECTION_RETENTION_MS } from "../enums/EnvironmentVariable";
import { WS_CLOSE_CODE_SESSION_DESTROYED } from "../../common/WebSocketCloseCodes";
import { NoncedMessageStore, type NoncedMessage } from "../../common/NoncedMessageStore";
import type { SocketData } from "../models/Websocket/SocketData";
import { encodeBatchFrame, type BatchEntry } from "./BatchFrame";

export type RawSocket = WebSocket<SocketData>;

// Keep this wire limit aligned with the Rust reader. Uploads retain the full frame allowance.
const MAX_BROADCAST_BYTES = 4 * 1024 * 1024;

function oversizedBroadcastError(action: ClientToServerMessage["message"]): ServerToClientMessage | undefined {
    const error = { message: "Broadcast exceeds 4 MiB" };
    switch (action?.$case) {
        case "queryMessage": {
            const { id, query } = action.queryMessage;
            if (query?.$case !== "sendEventQuery" && query?.$case !== "spaceStateQuery") return undefined;
            return {
                message: { $case: "answerMessage", answerMessage: { id, answer: { $case: "error", error } } },
            };
        }
        case "itemEventMessage":
        case "variableMessage":
        case "setAreaPropertyVariableMessage":
        case "entityMessage":
        case "emotePromptMessage":
        case "playGlobalMessage":
        case "setPlayerDetailsMessage":
        case "publicEvent":
        case "updateSpaceMetadataMessage":
        case "updateSpaceUserMessage":
            return { message: { $case: "errorMessage", errorMessage: error } };
        default:
            return undefined;
    }
}

export class PusherWebSocket {
    private static readonly KEEP_ALIVE_INTERVAL_MS = 25_000;

    private socket: RawSocket;
    private _isDisconnecting = false;
    private _isPermanentlyDisconnected = false;
    private keepAliveInterval: NodeJS.Timeout | undefined;
    private batchTimeout: NodeJS.Timeout | undefined;
    private pingBackpressured = false;
    private batchedMessages: BatchEntry[] = [];
    private nextOutgoingNonce = 1;
    private lastSentNonce = 0;
    private waitingForDrain = false;
    private lastReceivedNonce = 0;
    private transportAvailable = true;
    private readonly outgoingMessagesStore = new NoncedMessageStore<Uint8Array<ArrayBuffer>>(
        CLIENT_DISCONNECTION_RETENTION_MS,
    );

    public constructor(socket: RawSocket) {
        this.socket = socket;
        this.startKeepAlive();
    }

    public getUserData(): SocketData {
        return this.socket.getUserData();
    }

    public send(message: ServerToClientMessage): ReturnType<RawSocket["send"]> {
        return this.sendFrame((nonce) => PusherToFrontWebSocketMessage.encode({ nonce, message }).finish());
    }

    public handleDrain(): void {
        if (!this.transportAvailable || this.isDisconnecting()) {
            return;
        }
        const pending = this.outgoingMessagesStore.replayAfter(this.lastSentNonce, this.nextOutgoingNonce - 1);
        if (!pending) {
            this.end(WS_CLOSE_CODE_SESSION_DESTROYED, "Cannot deliver expired messages");
            return;
        }
        this.drain(pending);
    }

    private drain(pending: NoncedMessage<Uint8Array<ArrayBuffer>>[]): void {
        this.waitingForDrain = false;
        for (const { nonce, payload } of pending) {
            if (this.sendStoredPayload(nonce, payload) !== 1) {
                return;
            }
        }

        if (this.pingBackpressured && this.socket.ping() === 1) {
            this.pingBackpressured = false;
        }
    }

    public emitInBatch(payload: BatchEntry): void {
        this.batchedMessages.push(payload);

        if (this.batchTimeout) {
            return;
        }

        this.batchTimeout = setTimeout(() => this.flushBatch(), 100);
    }

    /**
     * Sends the pending batch now. Use it before a message that must not overtake what was batched before it
     * (e.g. the answer to a space state query, which must arrive after the patch it caused).
     */
    public flushBatch(): void {
        if (this.batchTimeout) {
            clearTimeout(this.batchTimeout);
            this.batchTimeout = undefined;
        }
        if (this.isDisconnecting()) {
            this.resetBatch();
            return;
        }
        if (this.batchedMessages.length === 0) {
            return;
        }

        const batch = this.batchedMessages;
        this.resetBatch();
        this.sendFrame((nonce) => encodeBatchFrame(nonce, batch));
    }

    public decodeIncomingMessage(payload: ArrayBuffer | ArrayBufferView): ClientToServerMessage | undefined {
        const bytes =
            payload instanceof ArrayBuffer
                ? new Uint8Array(payload)
                : new Uint8Array(payload.buffer, payload.byteOffset, payload.byteLength);
        const frame = FrontToPusherWebSocketMessage.decode(bytes);
        if (!frame.message) {
            throw new Error("Invalid websocket payload: missing client message");
        }
        if (frame.nonce <= this.lastReceivedNonce) {
            return undefined;
        }
        if (frame.nonce !== this.lastReceivedNonce + 1) {
            this.end(WS_CLOSE_CODE_SESSION_DESTROYED, "Missing client message");
            return undefined;
        }
        this.lastReceivedNonce = frame.nonce;
        if (bytes.byteLength > MAX_BROADCAST_BYTES) {
            const refusal = oversizedBroadcastError(frame.message.message);
            if (refusal) {
                this.send(refusal);
                return undefined;
            }
        }
        return frame.message;
    }

    public ping(...args: Parameters<RawSocket["ping"]>): ReturnType<RawSocket["ping"]> {
        return this.socket.ping(...args);
    }

    public end(...args: Parameters<RawSocket["end"]>): void {
        if (this._isDisconnecting) {
            console.trace("end already called on websocket");
            return;
        }
        this._isDisconnecting = true;
        this.stopKeepAlive();
        this.stopBatching();

        if (this.transportAvailable) {
            // TODO: send last batched messages?
            return this.socket.end(...args);
        }
    }

    public getBufferedAmount(): number {
        return this.socket.getBufferedAmount();
    }

    public isDisconnecting(): boolean {
        return this._isDisconnecting;
    }

    /**
     * Marks this logical connection as gone for good: the transport closed and no reconnect retry
     * will replace it (either a normal client close, or the reconnection retention window expired).
     */
    public markPermanentlyDisconnected(): void {
        this._isPermanentlyDisconnected = true;
    }

    /**
     * Returns true once the connection can no longer be revived by a reconnecting transport
     * (see replaceSocket). Useful to tell an expected teardown apart from an unexpected drop.
     */
    public isPermanentlyDisconnected(): boolean {
        return this._isPermanentlyDisconnected;
    }

    public startDisconnecting(): boolean {
        if (this._isDisconnecting) {
            return false;
        }

        this._isDisconnecting = true;
        this.stopKeepAlive();
        this.stopBatching();
        return true;
    }

    public isCurrentTransport(rawSocket: RawSocket): boolean {
        return this.socket === rawSocket;
    }

    public handleTransportClosed(): void {
        this.transportAvailable = false;
        this.stopKeepAlive();
    }

    public replaceSocket(newSocket: RawSocket, clientLastReceivedNonce: number): boolean {
        const socketData = this.socket.getUserData();
        console.info(
            `Replacing WebSocket transport for user ${socketData.userUuid} on tab ${socketData.tabId} (lastReceivedNonce=${clientLastReceivedNonce})`,
        );

        const lastGenerated = this.nextOutgoingNonce - 1;
        const replay = this.outgoingMessagesStore.replayAfter(clientLastReceivedNonce, lastGenerated);
        if (!replay) {
            const message = "Cannot replace WebSocket transport: incomplete replay";
            const extra = { clientLastReceivedNonce, lastGenerated };
            console.warn(message, extra);
            Sentry.captureMessage(message, { extra });
            newSocket.end(1008, "Cannot replace socket: server is missing messages to replay");
            return false;
        }

        const previousSocket = this.socket;
        const previousSocketData = previousSocket.getUserData();
        const newSocketData = newSocket.getUserData();

        if (previousSocketData.userUuid !== newSocketData.userUuid) {
            console.warn(
                `Cannot replace WebSocket transport: user UUID mismatch (previous=${previousSocketData.userUuid}, new=${newSocketData.userUuid})`,
            );
            Sentry.captureMessage(
                `Cannot replace WebSocket transport: user UUID mismatch (previous=${previousSocketData.userUuid}, new=${newSocketData.userUuid})`,
                {
                    tags: {
                        previousUserUuid: previousSocketData.userUuid,
                        newUserUuid: newSocketData.userUuid,
                    },
                },
            );
            newSocket.end(1008, "Cannot replace socket: user UUID mismatch");
            return false;
        }

        if (previousSocketData.connectionId !== newSocketData.connectionId) {
            console.warn(
                `Cannot replace WebSocket transport for user ${socketData.userUuid} on tab ${socketData.tabId}: connection id mismatch (previous=${previousSocketData.connectionId}, new=${newSocketData.connectionId})`,
            );
            newSocket.end(1008, "Cannot replace socket: connection id mismatch");
            return false;
        }

        if (previousSocketData.roomId !== newSocketData.roomId) {
            newSocket.end(1008, "Cannot replace socket: room mismatch");
            return false;
        }

        // Keep logical connection state (room/back stream/subscriptions) while swapping only the transport.
        Object.assign(newSocketData, previousSocketData);

        this.socket = newSocket;
        this.transportAvailable = true;
        this.lastSentNonce = clientLastReceivedNonce;

        this.startKeepAlive();
        this.drain(replay);

        // Close the old transport only after rebinding so the logical connection keeps running.
        try {
            previousSocket.end(1008, "Replaced by a reconnected socket");
        } catch {
            // Ignore errors when closing the previous socket, as it might have already been closed by the client.
        }

        return true;
    }

    private startKeepAlive(): void {
        if (this.keepAliveInterval) {
            return;
        }

        // Keep the pusher WebSocket active across proxies/load balancers; app-level ping can be delayed by browsers.
        this.keepAliveInterval = setInterval(() => {
            if (this.isDisconnecting() || this.pingBackpressured) {
                return;
            }

            if (this.socket.ping() !== 1) {
                this.pingBackpressured = true;
            }
        }, PusherWebSocket.KEEP_ALIVE_INTERVAL_MS);
    }

    private stopKeepAlive(): void {
        if (!this.keepAliveInterval) {
            return;
        }

        clearInterval(this.keepAliveInterval);
        this.keepAliveInterval = undefined;
    }

    private stopBatching(): void {
        if (!this.batchTimeout) {
            this.resetBatch();
            return;
        }

        clearTimeout(this.batchTimeout);
        this.batchTimeout = undefined;
        this.resetBatch();
    }

    private resetBatch(): void {
        this.batchedMessages = [];
    }

    /** Numbers the frame `encode` makes, keeps it for a reconnection to replay, and sends it unless the socket is behind. */
    private sendFrame(encode: (nonce: number) => Uint8Array<ArrayBuffer>): ReturnType<RawSocket["send"]> {
        const nonce = this.nextOutgoingNonce;
        const payloadWithNonce = encode(nonce);
        this.nextOutgoingNonce += 1;
        this.outgoingMessagesStore.add(nonce, payloadWithNonce);

        if (!this.transportAvailable || this.waitingForDrain || nonce > this.lastSentNonce + 1) {
            return 0;
        }

        return this.sendStoredPayload(nonce, payloadWithNonce);
    }

    private sendStoredPayload(nonce: number, payload: Uint8Array<ArrayBuffer>): ReturnType<RawSocket["send"]> {
        if (!this.transportAvailable) {
            return 0;
        }

        const sendStatus = this.socket.send(payload, true);
        // uWS send: 1 = written, 0 = buffered as backpressure (uWS still delivers it, in order), 2 = dropped
        // because maxBackpressure was reached. Only a dropped message may be sent again on drain: resending
        // a buffered one delivers it twice to the client.
        if (sendStatus !== 2) {
            this.lastSentNonce = nonce;
        }
        if (sendStatus !== 1) {
            // Stop feeding uWS until it drains, otherwise we pile up past maxBackpressure and get dropped.
            this.waitingForDrain = true;
        }
        return sendStatus;
    }
}
