import { clearInterval } from "timers";
import type {
    AdminGlobalMessage,
    AdminPusherToBackMessage,
    AdminRoomMessage,
    BanMessage,
    BatchToPusherRoomMessage,
    EventRequest,
    EventResponse,
    ExternalModuleMessage,
    MapStorageClearAfterUploadMessage,
    MapStorageDeleteMessage,
    PingMessage,
    PusherToBackMessage,
    PusherToBackRoomMessage,
    RefreshRoomPromptMessage,
    RoomsList,
    WorldUsersAnswer,
    WorldUsersQuery,
    ServerToAdminClientMessage,
    ServerToClientMessage,
    VariableRequest,
    WorldFullWarningToRoomMessage,
} from "@workadventure/messages";
import type { RoomManagerServer } from "@workadventure/messages/src/ts-proto-generated/services";

import type { sendUnaryData, ServerDuplexStream, ServerUnaryCall, ServerWritableStream } from "@grpc/grpc-js";
import Debug from "debug";
import type { Empty } from "@workadventure/messages/src/ts-proto-generated/google/protobuf/empty";
import * as Sentry from "@sentry/node";
import { asError } from "catch-unknown";
import { decodeRoomVariable } from "./Services/VariablesManager";
import { socketManager } from "./Services/SocketManager";
import {
    emitError,
    emitErrorOnAdminSocket,
    emitErrorOnRoomSocket,
    endUserConnectionWithReason,
} from "./Services/MessageHelpers";
import type { User, UserSocket } from "./Model/User";
import type { GameRoom } from "./Model/GameRoom";
import { Admin } from "./Model/Admin";
import { getMapStorageClient } from "./Services/MapStorageClient";

const debug = Debug("roommanager");

export type AdminSocket = ServerDuplexStream<AdminPusherToBackMessage, ServerToAdminClientMessage>;
export type RoomSocket = ServerDuplexStream<PusherToBackRoomMessage, BatchToPusherRoomMessage>;
export type VariableSocket = ServerWritableStream<VariableRequest, unknown>;
export type EventSocket = ServerWritableStream<EventRequest, EventResponse>;

// Maximum time to wait for a pong answer to a ping before closing connection.
// Note: PONG_TIMEOUT must be less than PING_INTERVAL
const PONG_TIMEOUT = 70000; // PONG_TIMEOUT is > 1 minute because of Chrome heavy throttling. See: https://docs.google.com/document/d/11FhKHRcABGS4SWPFGwoL6g0ALMqrFKapCk5ZTKKupEk/edit#
const PING_INTERVAL = 80000;

// Maximum number of zones a single pusher connection (i.e. a single listenRoom stream) may subscribe to for a room.
// The pusher already bounds the size of a viewport, this is a safety net so that a buggy or hostile pusher cannot
// make the back accumulate an unbounded number of zone listeners. The bound is very generous: it corresponds to a
// map of about 70 000 x 70 000 pixels (roughly 2200 x 2200 tiles) entirely covered by players.
const MAX_SUBSCRIBED_ZONES_PER_ROOM_SOCKET = 50_000;

function wamFileKey(value: string): string | undefined {
    const url = URL.parse(value);
    if (!url || (url.protocol !== "https:" && url.protocol !== "http:")) return undefined;

    // Match map-storage's literal file names while keeping encoded separators inside their segment.
    const path = url.pathname
        .split("/")
        .map((segment) => {
            try {
                return encodeURIComponent(decodeURIComponent(segment));
            } catch {
                return encodeURIComponent(segment);
            }
        })
        .join("/");
    return url.origin + path;
}

async function roomsUsingWam(wamUrl: string): Promise<GameRoom[]> {
    const key = wamFileKey(wamUrl);
    if (!key) return [];
    const rooms = await Promise.all(socketManager.getWorlds().values());
    return rooms.filter((room) => room.wamUrl && wamFileKey(room.wamUrl) === key);
}

const roomManager = {
    connectToRoom: (call: UserSocket): void => {
        let room: GameRoom | null = null;
        let user: User | null = null;
        let pongTimeoutId: NodeJS.Timeout | undefined;
        let messageProcessingPromise = Promise.resolve();
        let closed = false;
        const setRoom = (gameRoom: GameRoom | null) => {
            room = gameRoom;
        };
        const setUser = (myUser: User | null) => {
            user = myUser;
        };

        const handleMessage = async (message: PusherToBackMessage) => {
            if (closed) {
                return;
            }
            if (!message.message) {
                console.error("Empty message received");
                Sentry.captureException(`Empty message received ${JSON.stringify(room)}`);
                return;
            }

            try {
                if (room === null || user === null) {
                    if (message.message.$case === "connectToRoomMessage") {
                        const gameRoom = await socketManager.handleConnectToRoom(
                            call,
                            message.message.connectToRoomMessage,
                        );
                        if (call.writable) {
                            setRoom(gameRoom);
                        } else {
                            // Connection may have been closed before the init was finished, so we have to manually disconnect the user.
                            socketManager.cleanupRoomIfEmpty(gameRoom);
                        }
                    } else if (message.message.$case === "joinRoomMessage") {
                        if (room === null) {
                            const reason = "joinRoomMessage received before connectToRoomMessage";
                            console.error(reason);
                            Sentry.captureMessage(reason);
                            emitError(call, new Error(reason));
                            // closeConnection() also clears the ping interval, which a bare call.end() would leak.
                            closeConnection(reason);
                            return;
                        }
                        const myUser = await socketManager.handleJoinRoom(call, room, message.message.joinRoomMessage);
                        if (call.writable) {
                            setUser(myUser);
                        } else {
                            // Connection may have been closed before the init was finished, so we have to manually disconnect the user.
                            if (room) {
                                socketManager.leaveRoom(room, myUser);
                            }
                        }
                    } else if (message.message.$case !== "pingMessage") {
                        throw new Error(
                            `The first message sent MUST be of type ConnectToRoomMessage and the second message joinRoomMessage. Got ${message.message.$case}`,
                        );
                    }
                } else {
                    switch (message.message.$case) {
                        case "connectToRoomMessage": {
                            throw new Error("Cannot call ConnectToRoomMessage twice!");
                        }
                        case "joinRoomMessage": {
                            throw new Error("Cannot call JoinRoomMessage twice!");
                        }
                        case "userMovesMessage": {
                            socketManager.handleUserMovesMessage(room, user, message.message.userMovesMessage);
                            break;
                        }
                        case "itemEventMessage": {
                            socketManager.handleItemEvent(room, user, message.message.itemEventMessage);
                            break;
                        }
                        case "variableMessage": {
                            await socketManager.handleVariableEvent(room, user, message.message.variableMessage);
                            break;
                        }
                        case "queryMessage": {
                            await socketManager.handleQueryMessage(room, user, message.message.queryMessage);
                            break;
                        }
                        case "abortQueryMessage": {
                            socketManager.handleAbortQueryMessage(room, user, message.message.abortQueryMessage);
                            break;
                        }
                        case "emotePromptMessage": {
                            socketManager.handleEmoteEventMessage(room, user, message.message.emotePromptMessage);
                            break;
                        }
                        case "followRequestMessage": {
                            socketManager.handleFollowRequestMessage(user, message.message.followRequestMessage);
                            break;
                        }
                        case "followConfirmationMessage": {
                            socketManager.handleFollowConfirmationMessage(
                                room,
                                user,
                                message.message.followConfirmationMessage,
                            );
                            break;
                        }
                        case "followAbortMessage": {
                            socketManager.handleFollowAbortMessage(room, user, message.message.followAbortMessage);
                            break;
                        }
                        case "lockGroupPromptMessage": {
                            socketManager.handleLockGroupPromptMessage(
                                room,
                                user,
                                message.message.lockGroupPromptMessage,
                            );
                            break;
                        }
                        case "editMapCommandMessage": {
                            room.forwardEditMapCommandMessage(user, message.message.editMapCommandMessage);
                            break;
                        }
                        case "setPlayerDetailsMessage": {
                            socketManager.handleSetPlayerDetails(room, user, message.message.setPlayerDetailsMessage);
                            break;
                        }
                        case "pingMessage": {
                            // Do nothing (we are already removing the "pong timeout" when any message is received)
                            break;
                        }
                        case "askPositionMessage": {
                            socketManager.handleAskPositionMessage(room, user, message.message.askPositionMessage);
                            break;
                        }
                        case "meetingInvitationRequestMessage": {
                            socketManager.handleMeetingInvitationRequestMessage(
                                room,
                                user,
                                message.message.meetingInvitationRequestMessage,
                            );
                            break;
                        }
                        case "meetingInvitationResponseMessage": {
                            socketManager.handleMeetingInvitationResponseMessage(
                                room,
                                user,
                                message.message.meetingInvitationResponseMessage,
                            );
                            break;
                        }
                        case "publicEvent":
                        case "privateEvent": {
                            throw new Error("Cannot reach here, this is handled by the space manager");
                        }
                        case "setAreaPropertyVariableMessage": {
                            await socketManager.handleSetAreaPropertyVariableEvent(
                                room,
                                user,
                                message.message.setAreaPropertyVariableMessage,
                            );
                            break;
                        }
                        case "entityMessage": {
                            socketManager.handleEntityMessage(room, message.message.entityMessage);
                            break;
                        }
                        default: {
                            const _exhaustiveCheck: never = message.message;
                        }
                    }
                }
            } catch (e) {
                console.error(
                    "An error occurred while managing a message of type PusherToBackMessage:" + message.message.$case,
                    e,
                );
                Sentry.captureException(e);
                emitError(call, e);
                closeConnection(`Error while handling joinRoom message: ${asError(e).message}`);
            }
        };

        call.on("data", (message: PusherToBackMessage) => {
            // On each message, let's reset the pong timeout
            if (pongTimeoutId) {
                clearTimeout(pongTimeoutId);
                pongTimeoutId = undefined;
            }

            messageProcessingPromise = messageProcessingPromise
                .then(() => handleMessage(message))
                .catch((e) => {
                    console.error(e);
                    Sentry.captureException(e);
                });
        });

        const clearPing = () => {
            clearInterval(pingIntervalId);
            if (pongTimeoutId) {
                clearTimeout(pongTimeoutId);
                pongTimeoutId = undefined;
            }
        };

        const closeConnection = (reason?: string) => {
            if (closed) {
                return;
            }
            closed = true;
            if (user !== null && room !== null) {
                socketManager.leaveRoom(room, user);
            }
            clearPing();
            if (reason !== undefined) {
                endUserConnectionWithReason(call, reason);
            } else {
                call.end();
            }
            setRoom(null);
            setUser(null);
        };

        // The stream can end while messages are still queued behind a slow async handler (e.g. the last variable
        // write of a user navigating away). Close only once the queue is drained, or these messages would be dropped.
        // ponytail: a handler that never settles now keeps the user in the room; add a drain timeout if that shows up.
        const closeAfterPendingMessages = () => {
            clearPing();
            messageProcessingPromise = messageProcessingPromise
                .finally(() => closeConnection())
                .catch((e) => {
                    console.error(e);
                    Sentry.captureException(e);
                });
        };

        call.on("end", () => {
            debug("joinRoom ended for user %s", user?.name);
            closeAfterPendingMessages();
        });

        call.on("error", (err: unknown) => {
            // Note: it seems "end" is called before "error" and therefore, user is null
            console.error("An error occurred in joinRoom stream for user", user?.name, ":", err);
            Sentry.captureException(err, {
                user: user ?? undefined,
            });
            closeAfterPendingMessages();
        });

        // Let's set up a ping mechanism
        const serverToClientMessage: ServerToClientMessage = {
            message: {
                $case: "batchMessage",
                batchMessage: {
                    event: "",
                    payload: [
                        {
                            message: {
                                $case: "pingMessage",
                                pingMessage: {},
                            },
                        },
                    ],
                },
            },
        };

        // Ping requests are sent from the server because the setTimeout on the browser is unreliable when the tab is hidden.
        const pingIntervalId = setInterval(() => {
            call.write(serverToClientMessage);

            if (pongTimeoutId) {
                console.warn("Warning, emitting a new ping message before previous pong message was received.");
                clearTimeout(pongTimeoutId);
            }
            const today = new Date();
            pongTimeoutId = setTimeout(() => {
                console.info(
                    "Connection lost with user ",
                    user?.uuid,
                    user?.name,
                    "in room",
                    room?.roomUrl,
                    "at : ",
                    today.toLocaleString("en-GB"),
                );
                const reason =
                    "Connection lost with user. The user did not send a pong message in time. You should never see this message in the browser.";
                call.write({
                    message: {
                        $case: "errorMessage",
                        errorMessage: {
                            message: reason,
                        },
                    },
                });
                closeConnection(reason);
            }, PONG_TIMEOUT);
        }, PING_INTERVAL);
    },

    listenRoom(call: RoomSocket): void {
        debug("listenRoom called");
        let roomId: string | null = null;
        const subscribedZones = new Map<string, { x: number; y: number }>();
        let zoneLimitReported = false;
        let zonesCleanedUp = false;
        // We use this promise to serialize the processing of incoming messages. Only one message is processed at a time.
        let messageProcessingPromise = Promise.resolve();

        call.on("data", (message: PusherToBackRoomMessage) => {
            messageProcessingPromise = messageProcessingPromise
                .then(async () => {
                    if (!message.message) {
                        console.error("Empty message received in listenRoom");
                        Sentry.captureException("Empty message received in listenRoom");
                        return;
                    }

                    try {
                        switch (message.message.$case) {
                            case "initRoomMessage": {
                                const initMessage = message.message.initRoomMessage;
                                roomId = initMessage.roomId;
                                await socketManager.addRoomListener(call, roomId);
                                break;
                            }
                            case "subscribeZoneMessage": {
                                const subscribeMessage = message.message.subscribeZoneMessage;
                                if (roomId === null) {
                                    throw new Error(`subscribeZoneMessage called before initRoomMessage`);
                                }

                                const zoneKey = `${subscribeMessage.x},${subscribeMessage.y}`;
                                if (subscribedZones.has(zoneKey)) {
                                    console.warn(
                                        `WARNING: Double subscription to zone (${subscribeMessage.x},${subscribeMessage.y}) in room ${roomId}. This indicates a bug in the pusher.`,
                                    );
                                    return;
                                }

                                if (subscribedZones.size >= MAX_SUBSCRIBED_ZONES_PER_ROOM_SOCKET) {
                                    // The pusher will keep sending subscriptions, so we only report the first
                                    // refusal (the error is logged, sent to Sentry and pushed back on the socket)
                                    // and stay silent afterwards.
                                    if (!zoneLimitReported) {
                                        zoneLimitReported = true;
                                        throw new Error(
                                            `Too many subscribed zones (${subscribedZones.size}) for room ${roomId}. Refusing subscription to zone (${subscribeMessage.x},${subscribeMessage.y}). This indicates a bug in the pusher or an oversized viewport sent by a client.`,
                                        );
                                    }
                                    return;
                                }

                                subscribedZones.set(zoneKey, { x: subscribeMessage.x, y: subscribeMessage.y });
                                await socketManager.addZoneListener(
                                    call,
                                    roomId,
                                    subscribeMessage.x,
                                    subscribeMessage.y,
                                );
                                break;
                            }
                            case "unsubscribeZoneMessage": {
                                const unsubscribeMessage = message.message.unsubscribeZoneMessage;
                                if (roomId === null) {
                                    throw new Error(`unsubscribeZoneMessage called before initRoomMessage`);
                                }

                                const zoneKey = `${unsubscribeMessage.x},${unsubscribeMessage.y}`;
                                if (!subscribedZones.has(zoneKey)) {
                                    console.warn(
                                        `Attempting to unsubscribe from non-subscribed zone (${unsubscribeMessage.x},${unsubscribeMessage.y})`,
                                    );
                                    return;
                                }

                                subscribedZones.delete(zoneKey);
                                await socketManager.removeZoneListener(
                                    call,
                                    roomId,
                                    unsubscribeMessage.x,
                                    unsubscribeMessage.y,
                                );
                                break;
                            }
                            default: {
                                const _exhaustiveCheck: never = message.message;
                            }
                        }
                    } catch (e) {
                        console.error("An error occurred while managing a listenRoom message:", e);
                        Sentry.captureException(e);
                        emitErrorOnRoomSocket(call, e);
                    }
                })
                .catch((e) => {
                    console.error(e);
                    Sentry.captureException(e, { tags: { roomId: roomId || "unknown" } });
                });
        });

        const cleanupAllZones = async () => {
            // This function is called from the "cancelled", "close" and "error" handlers, which may all fire for a
            // single disconnection. Only the first call does anything: replaying it would call removeRoomListener
            // again, which throws once the room has been deleted by cleanupRoomIfEmpty (pure Sentry noise during
            // disconnect storms).
            if (roomId === null || zonesCleanedUp) {
                return;
            }
            zonesCleanedUp = true;
            const theRoomId = roomId;
            try {
                await socketManager.removeRoomListener(call, theRoomId);
            } finally {
                // No Promise.all here: the removals are synchronous once the room is resolved, and the number of
                // subscribed zones is not bounded by anything we control on this side (Promise.all throws a
                // RangeError above 2^21 elements).
                const zones = Array.from(subscribedZones.values());
                subscribedZones.clear();
                await socketManager.removeZoneListeners(call, theRoomId, zones);
            }
        };

        call.on("cancelled", () => {
            debug("listenRoom cancelled");
            cleanupAllZones()
                .catch((e) => {
                    console.error(e);
                    Sentry.captureException(e);
                })
                .finally(() => {
                    call.end();
                });
        });

        call.on("close", () => {
            debug("listenRoom connection closed");
            cleanupAllZones().catch((e) => {
                console.error(e);
                Sentry.captureException(e);
            });
        }).on("error", (e) => {
            console.error("An error occurred in listenRoom stream:", e);
            Sentry.captureException(`An error occurred in listenRoom stream: ${JSON.stringify(e)}`);
            cleanupAllZones()
                .catch((e) => {
                    console.error(e);
                    Sentry.captureException(e);
                })
                .finally(() => {
                    call.end();
                });
        });
    },

    adminRoom(call: AdminSocket): void {
        const admin = new Admin(call);
        let room: GameRoom | null = null;
        let joinPromise = Promise.resolve();

        call.on("data", (message: AdminPusherToBackMessage) => {
            try {
                if (!message.message) {
                    console.error("Received an empty message in adminRoom");
                    Sentry.captureException(`Received an empty message in adminRoom ${JSON.stringify(room)}`);
                    return;
                }
                if (room === null) {
                    if (message.message.$case === "subscribeToRoom") {
                        const roomId = message.message.subscribeToRoom;
                        joinPromise = socketManager
                            .handleJoinAdminRoom(admin, roomId)
                            .then((gameRoom: GameRoom) => {
                                room = gameRoom;
                            })
                            .catch((e) => {
                                console.error(e);
                                Sentry.captureException(e);
                            });
                    } else {
                        throw new Error("The first message sent MUST be of type subscribeToRoom");
                    }
                }
            } catch (e) {
                emitErrorOnAdminSocket(call, e);
                call.end();
            }
        });

        call.on("end", () => {
            debug("joinRoom ended");
            call.end();
            // Wait for a pending subscription, or the admin would be added to the room after having left it.
            joinPromise
                .then(() => {
                    if (room !== null) {
                        socketManager.leaveAdminRoom(room, admin);
                    }
                    room = null;
                })
                .catch((e) => {
                    console.error(e);
                    Sentry.captureException(e);
                });
        });

        call.on("error", (err: Error) => {
            console.error("An error occurred in joinAdminRoom stream:", err);
            Sentry.captureException(err);
        });
    },
    sendGlobalAdminMessage(call: ServerUnaryCall<AdminGlobalMessage, Empty>, callback: sendUnaryData<Empty>): void {
        throw new Error("Not implemented yet");
        // TODO
        callback(null, {});
    },
    ban(call: ServerUnaryCall<BanMessage, Empty>, callback: sendUnaryData<Empty>): void {
        // FIXME Work in progress
        socketManager
            .banUser(
                call.request.roomId,
                call.request.recipientUuid,
                call.request.message,
                // The type ends up in the ejected user's client: only let through the two it knows.
                call.request.type === "kicked" ? "kicked" : "banned",
            )
            .catch((e) => {
                console.error(e);
                Sentry.captureException(e);
            });

        callback(null, {});
    },
    sendAdminMessageToRoom(call: ServerUnaryCall<AdminRoomMessage, Empty>, callback: sendUnaryData<Empty>): void {
        // FIXME: we could improve return message by returning a Success|ErrorMessage message
        socketManager.sendAdminRoomMessage(call.request).catch((e) => {
            console.error(e);
            Sentry.captureException(e);
        });
        callback(null, {});
    },
    sendWorldFullWarningToRoom(
        call: ServerUnaryCall<WorldFullWarningToRoomMessage, Empty>,
        callback: sendUnaryData<Empty>,
    ): void {
        // FIXME: we could improve return message by returning a Success|ErrorMessage message
        socketManager.dispatchWorldFullWarning(call.request.roomId).catch((e) => {
            console.error(e);
            Sentry.captureException(e);
        });
        callback(null, {});
    },
    sendRefreshRoomPrompt(
        call: ServerUnaryCall<RefreshRoomPromptMessage, Empty>,
        callback: sendUnaryData<Empty>,
    ): void {
        // FIXME: we could improve return message by returning a Success|ErrorMessage message
        socketManager.dispatchRoomRefresh(call.request.roomId).catch((e) => {
            console.error(e);
            Sentry.captureException(e);
        });
        callback(null, {});
    },
    getRooms(call: ServerUnaryCall<Empty, Empty>, callback: sendUnaryData<RoomsList>): void {
        callback(null, socketManager.getAllRooms());
    },
    getWorldUsers(call: ServerUnaryCall<WorldUsersQuery, Empty>, callback: sendUnaryData<WorldUsersAnswer>): void {
        callback(null, socketManager.getWorldUsers(call.request.world));
    },
    ping(call: ServerUnaryCall<PingMessage, Empty>, callback: sendUnaryData<PingMessage>): void {
        callback(null, call.request);
    },
    readVariable(call, callback) {
        socketManager
            .readVariable(call.request.room, call.request.name)
            .then((value) => {
                callback(null, decodeRoomVariable(value));
            })
            .catch((error: unknown) => {
                console.error(error);
                Sentry.captureException(error);
                callback(asError(error));
            });
    },
    listenVariable(call) {
        socketManager.addVariableListener(call).catch((e) => {
            call.end();
        });

        call.on("cancelled", () => {
            socketManager.removeVariableListener(call).catch((e) => {
                console.error(e);
                Sentry.captureException(e);
            });
            call.end();
        });

        call.on("close", () => {
            socketManager.removeVariableListener(call).catch((e) => {
                console.error(e);
                Sentry.captureException(e);
            });
        }).on("error", (e) => {
            socketManager.removeVariableListener(call).catch((e) => {
                console.error(e);
                Sentry.captureException(e);
            });
            call.end(e);
        });
    },
    saveVariable(call, callback) {
        socketManager
            .saveVariable(call.request.room, call.request.name, JSON.stringify(call.request.value) ?? "")
            .then(() => {
                callback(null, {});
            })
            .catch((error: unknown) => {
                console.error(error);
                Sentry.captureException(error);
                callback(asError(error));
            });
    },
    handleMapStorageUploadMapDetected(
        call: ServerUnaryCall<MapStorageClearAfterUploadMessage, Empty>,
        callback: sendUnaryData<Empty>,
    ): void {
        /**
         * We are calling the mapstorage connected to this back server and asking to purge the wamUrl from memory.
         * We are not sure this particular mapstorage has this particular WAM map in memory. But since the message
         * is dispatched to all back servers, one of the back servers will be connected to the correct map storage.
         */
        getMapStorageClient().handleClearAfterUpload(
            {
                wamUrl: call.request.wamUrl,
            },
            (err) => {
                if (err) {
                    console.error(err);
                    Sentry.captureException(err);
                    callback(err);
                    return;
                }
                roomsUsingWam(call.request.wamUrl)
                    .then((gameRooms) => {
                        for (const gameRoom of gameRooms) {
                            gameRoom.sendRefreshRoomMessageToUsers();
                        }
                        callback(null, {});
                    })
                    .catch((error: unknown) => {
                        console.error(error);
                        Sentry.captureException(error);
                        callback(asError(error));
                    });
            },
        );
    },
    handleMapStorageDeleteMapDetected(
        call: ServerUnaryCall<MapStorageDeleteMessage, Empty>,
        callback: sendUnaryData<Empty>,
    ): void {
        roomsUsingWam(call.request.wamUrl)
            .then((gameRooms) => {
                for (const gameRoom of gameRooms) {
                    gameRoom.sendMapDeletedMessageToUsers();
                    socketManager.forceRemoveRoom(gameRoom.roomUrl);
                }
                callback(null, {});
            })
            .catch((error: unknown) => {
                console.error(error);
                Sentry.captureException(error);
                callback(asError(error));
            });
    },
    /** Dispatch an event to all users in the room */
    dispatchEvent(call, callback) {
        socketManager
            .dispatchEvent(call.request.room, call.request.name, call.request.data, call.request.targetUserIds)
            .then(() => {
                callback(null, {});
            })
            .catch((error: unknown) => {
                console.error(error);
                Sentry.captureException(error);
                callback(asError(error));
            });
    },
    /** Listen to events dispatched in the room */
    listenEvent(call) {
        socketManager.addEventListener(call).catch((e) => {
            call.end();
        });

        call.on("cancelled", () => {
            socketManager.removeEventListener(call).catch((e) => {
                console.error(e);
                Sentry.captureException(e);
            });
            call.end();
        });

        call.on("close", () => {
            socketManager.removeEventListener(call).catch((e) => {
                console.error(e);
                Sentry.captureException(e);
            });
        }).on("error", (e) => {
            socketManager.removeEventListener(call).catch((e) => {
                console.error(e);
                Sentry.captureException(e);
            });
            console.error(e);
            Sentry.captureException(e);
            call.end();
        });
    },
    dispatchGlobalEvent(call, callback) {
        try {
            socketManager.dispatchGlobalEvent(call.request.name, call.request.value);
            callback(null, {});
        } catch (error) {
            console.error(error);
            Sentry.captureException(error);
            callback(asError(error));
        }
    },
    /** Dispatch external module event */
    dispatchExternalModuleMessage(
        call: ServerUnaryCall<ExternalModuleMessage, Empty>,
        callback: sendUnaryData<Empty>,
    ): void {
        socketManager
            .handleExternalModuleMessage(call.request)
            .then(() => {
                callback(null, {});
            })
            .catch((e: unknown) => {
                console.error(e);
                Sentry.captureException(e);
                callback(asError(e));
            });
    },
} satisfies RoomManagerServer;

export { roomManager };
