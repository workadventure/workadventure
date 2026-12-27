import type { BatchToPusherRoomMessage, PusherToBackRoomMessage } from "@workadventure/messages";
import Debug from "debug";
import type { ClientDuplexStream } from "@grpc/grpc-js";
import * as Sentry from "@sentry/node";
import type { WAMFileFormat } from "@workadventure/map-editor";

import { GRPC_MAX_MESSAGE_SIZE } from "../enums/EnvironmentVariable";
import { apiClientRepository } from "../services/ApiClientRepository";
import { socketManager } from "../services/SocketManager";
import type { PusherWebSocket } from "../services/PusherWebSocket";
import { WS_CLOSE_CODE_SESSION_DESTROYED } from "../../common/WebSocketCloseCodes";
import { PositionDispatcher } from "./PositionDispatcher";
import type { ViewportInterface } from "./Websocket/ViewportMessage";
import type { ZoneEventListener } from "./Zone";

const debug = Debug("room");

export class PusherRoom {
    private readonly positionNotifier: PositionDispatcher;
    private versionNumber = 1;

    private backConnection!: ClientDuplexStream<PusherToBackRoomMessage, BatchToPusherRoomMessage>;
    private isClosing = false;
    private listeners: Set<PusherWebSocket> = new Set<PusherWebSocket>();

    private _wamSettings: WAMFileFormat["settings"] = {};
    private backConnectionClosedAbortController: AbortController = new AbortController();

    constructor(
        public readonly roomUrl: string,
        private socketListener: ZoneEventListener,
    ) {
        // A zone is 10 sprites wide.
        this.positionNotifier = new PositionDispatcher(this.roomUrl, 320, 320, this.socketListener, this);
    }

    public setViewport(socket: PusherWebSocket, viewport: ViewportInterface): void {
        if (this.isClosing) {
            throw new Error(`Cannot set viewport in room ${this.roomUrl}, connection is closing`);
        }
        if (!this.listeners.has(socket)) {
            return;
        }
        this.positionNotifier.setViewport(socket, viewport);
    }

    public join(socket: PusherWebSocket): void {
        if (this.isClosing) {
            throw new Error(`Cannot join room ${this.roomUrl}, connection is closing`);
        }
        this.listeners.add(socket);

        socket.getUserData().pusherRoom = this;
    }

    public leave(socket: PusherWebSocket): void {
        this.positionNotifier.removeViewport(socket);
        this.listeners.delete(socket);
        socket.getUserData().pusherRoom = undefined;
    }

    /**
     * A socket is a member of the room from join() until leave(). Zones only appear once the socket sends its
     * first viewport, one back round-trip after joining, so counting zones alone would report the room as empty
     * while a socket is still joining and let a concurrent teardown close it under that socket.
     */
    public isEmpty(): boolean {
        return this.listeners.size === 0 && this.positionNotifier.isEmpty();
    }

    public needsUpdate(versionNumber: number): boolean {
        if (this.versionNumber < versionNumber) {
            this.versionNumber = versionNumber;
            return true;
        } else {
            return false;
        }
    }

    public subscribeToZone(x: number, y: number): void {
        if (this.isClosing) {
            console.warn(`Cannot subscribe to zone (${x},${y}) in room ${this.roomUrl}, connection is closing`);
            return;
        }
        this.backConnection.write({
            message: {
                $case: "subscribeZoneMessage",
                subscribeZoneMessage: {
                    x,
                    y,
                },
            },
        });
    }

    public unsubscribeFromZone(x: number, y: number): void {
        if (this.isClosing) {
            return;
        }
        this.backConnection.write({
            message: {
                $case: "unsubscribeZoneMessage",
                unsubscribeZoneMessage: {
                    x,
                    y,
                },
            },
        });
    }

    /**
     * Creates a connection to the back server to track global messages relative to this room (like variable changes).
     */
    public async init(): Promise<void> {
        debug("Opening connection to room %s on back server", this.roomUrl);
        const apiClient = await apiClientRepository.getClient(this.roomUrl, GRPC_MAX_MESSAGE_SIZE);
        this.backConnection = apiClient.listenRoom();
        // Send init message to transmit the roomId
        this.backConnection.write({
            message: {
                $case: "initRoomMessage",
                initRoomMessage: {
                    roomId: this.roomUrl,
                },
            },
        });
        // Event listeners are valid for the lifetime of the connection
        /* eslint-disable listeners/no-missing-remove-event-listener, listeners/no-inline-function-event-listener */
        this.backConnection.on("data", (batch: BatchToPusherRoomMessage) => {
            try {
                for (const message of batch.payload) {
                    if (!message.message) {
                        Sentry.captureException("Message is undefined for backConnection in PusherRoom" + this.roomUrl);
                        console.error("Message is undefined for backConnection in PusherRoom");
                        continue;
                    }
                    switch (message.message.$case) {
                        case "variableMessage": {
                            const variableMessage = message.message.variableMessage;
                            const readableBy = variableMessage.readableBy;

                            // We need to store all variables to dispatch variables later to the listeners
                            //this.variables.set(variableMessage.name, variableMessage.value, readableBy);

                            // Let's dispatch this variable to all the listeners
                            for (const listener of this.listeners) {
                                const userData = listener.getUserData();
                                if (!readableBy || userData.tags.includes(readableBy)) {
                                    listener.emitInBatch({
                                        message: {
                                            $case: "variableMessage",
                                            variableMessage: variableMessage,
                                        },
                                    });
                                }
                            }
                            break;
                        }
                        case "editMapCommandMessage": {
                            for (const listener of this.listeners) {
                                listener.emitInBatch({
                                    message: {
                                        $case: "editMapCommandMessage",
                                        editMapCommandMessage: message.message.editMapCommandMessage,
                                    },
                                });
                            }
                            break;
                        }
                        case "errorMessage": {
                            const errorMessage = message.message.errorMessage;
                            // Let's dispatch this error to all the listeners
                            for (const listener of this.listeners) {
                                listener.emitInBatch({
                                    message: {
                                        $case: "errorMessage",
                                        errorMessage: errorMessage,
                                    },
                                });
                            }
                            break;
                        }
                        case "receivedEventMessage": {
                            // Let's dispatch this receivedEventMessage to all the listeners
                            for (const listener of this.listeners) {
                                listener.emitInBatch({
                                    message: {
                                        $case: "receivedEventMessage",
                                        receivedEventMessage: message.message.receivedEventMessage,
                                    },
                                });
                            }
                            break;
                        }
                        // Zone-specific messages - forward to PositionDispatcher
                        case "zoneMessage": {
                            this.positionNotifier.handleZoneMessage(message.message.zoneMessage);
                            break;
                        }
                        case "areaPropertyVariableMessage": {
                            // Broadcast area property variable changes to all listeners
                            const areaPropertyVariableMessage = message.message.areaPropertyVariableMessage;
                            for (const listener of this.listeners) {
                                listener.emitInBatch({
                                    message: {
                                        $case: "areaPropertyVariableMessage",
                                        areaPropertyVariableMessage: areaPropertyVariableMessage,
                                    },
                                });
                            }
                            break;
                        }
                        case "entityMessage": {
                            // Entity events are room-wide: a sound carries further than a zone
                            const entityMessage = message.message.entityMessage;
                            for (const listener of this.listeners) {
                                listener.emitInBatch({
                                    message: {
                                        $case: "entityMessage",
                                        entityMessage: entityMessage,
                                    },
                                });
                            }
                            break;
                        }
                        default: {
                            const _exhaustiveCheck: never = message.message;
                        }
                    }
                }
            } catch (err) {
                Sentry.captureException(err, { tags: { roomUrl: this.roomUrl } });
                console.error("Error while processing backConnection message in PusherRoom", err);
            }
        });

        this.backConnection.on("error", (err) => {
            if (!this.isClosing) {
                debug("Error on back connection");
                this.close();
                // Let's close all connections linked to that room
                for (const listener of this.listeners) {
                    socketManager.cleanupSocket(listener);
                    listener.end(WS_CLOSE_CODE_SESSION_DESTROYED, "Connection error between pusher and back server");
                    console.error("Connection error between pusher and back server", err);
                }
                this.backConnectionClosedAbortController.abort();
            }
        });

        this.backConnection.on("close", () => {
            if (!this.isClosing) {
                debug("Close on back connection", this.roomUrl);
                this.close();
                // Let's close all connections linked to that room
                for (const listener of this.listeners) {
                    socketManager.cleanupSocket(listener);
                    listener.end(
                        WS_CLOSE_CODE_SESSION_DESTROYED,
                        "Room connection closed between pusher and back server " +
                            this.roomUrl +
                            " " +
                            new Date().toLocaleString("en-GB"),
                    );
                }
                this.backConnectionClosedAbortController.abort();
            }
        });
    }

    public close(): void {
        debug("Closing connection to room %s on back server", this.roomUrl);
        this.isClosing = true;
        this.backConnection.cancel();
    }

    /**
     * This signal is aborted when the connection to the back for this room is closed (by the back or by a network error).
     * The signal does not trigger if the connection is closed because the pusher is closing it.
     */
    public get backConnectionClosedSignal(): AbortSignal {
        return this.backConnectionClosedAbortController.signal;
    }
}
