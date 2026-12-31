import type {
    FilterType,
    PusherToBackSpaceMessage,
    PublicEventFrontToPusher,
    PrivateEventFrontToPusher,
} from "@workadventure/messages";
import { SpaceUser } from "@workadventure/messages";
import * as Sentry from "@sentry/node";
import Debug from "debug";
import { Color } from "@workadventure/shared-utils";

import { clientEventsEmitter } from "../services/ClientEventsEmitter";
import type { PusherWebSocket } from "../services/PusherWebSocket";
import type { PartialSpaceUser, Space, SpaceUserExtended } from "./Space";
import type { EventProcessor } from "./EventProcessor";
import { isClientPrivateEvent } from "./ClientPrivateEvents";
import type { SocketData } from "./Websocket/SocketData";
import {
    SpaceUserIdNotFoundError,
    UserAlreadyAddedInSpaceError,
    SocketAlreadyRegisteredInSpaceError,
    UserAlreadyInSpaceError,
} from "./SpaceValidationErrors";

const debug = Debug("space-to-back-forwarder");

export interface SpaceToBackForwarderInterface {
    registerUser(client: PusherWebSocket, filterType: FilterType): Promise<void>;
    updateUser(spaceUser: PartialSpaceUser, updateMask: string[]): void;
    unregisterUser(socket: PusherWebSocket): Promise<void>;
    updateMetadata(metadata: { [key: string]: unknown }, senderId: string): void;
    forwardMessageToSpaceBack(pusherToBackSpaceMessage: PusherToBackSpaceMessage["message"]): void;
    syncLocalUsersWithServer(localUsers: SpaceUser[]): void;
    addUserToNotify(user: SpaceUser): void;
    deleteUserFromNotify(user: SpaceUser): void;
    leaveSpace(): void;
    sendPublicEvent(event: PublicEventFrontToPusher, senderSocket: SocketData): void;
    sendPrivateEvent(event: PrivateEventFrontToPusher, senderSocket: SocketData): void;
}

export class SpaceToBackForwarder implements SpaceToBackForwarderInterface {
    constructor(
        private readonly _space: Space,
        private readonly eventProcessor: EventProcessor,
        private readonly _clientEventsEmitter = clientEventsEmitter,
    ) {}
    async registerUser(client: PusherWebSocket, filterType: FilterType): Promise<void> {
        const socketData = client.getUserData();
        const spaceUserId = socketData.spaceUserId;

        if (!spaceUserId) {
            throw new SpaceUserIdNotFoundError();
        }

        if (this._space._localConnectedUser.has(spaceUserId)) {
            throw new UserAlreadyAddedInSpaceError(
                `User ${spaceUserId} already added in space ${this._space.name}`,
                this._space.name,
                spaceUserId,
            );
        }
        if (this._space._localConnectedUserWithSpaceUser.has(client)) {
            throw new SocketAlreadyRegisteredInSpaceError(
                `PusherWebSocket already registered in space ${this._space.name}`,
                this._space.name,
            );
        }
        if (socketData.spaces.has(this._space.name)) {
            throw new UserAlreadyInSpaceError(
                `User ${socketData.name} is trying to join a space they are already in.`,
                this._space.name,
                socketData.name,
            );
        }

        debug(
            `${this._space.name} : user added ${socketData.name}. User count ${this._space._localConnectedUser.size}`,
        );

        const spaceUser: SpaceUserExtended = {
            ...SpaceUser.fromPartial({
                spaceUserId,
                uuid: socketData.userUuid,
                name: socketData.name,
                playUri: socketData.roomId,
                roomName: socketData.roomName === "" ? undefined : socketData.roomName,
                availabilityStatus: socketData.availabilityStatus,
                showVoiceIndicator: this._space.carriesVoiceIndicator && socketData.showVoiceIndicator,
                isLogged: socketData.isLogged,
                color: Color.getColorByString(socketData.name),
                tags: socketData.tags,
                cameraState: false,
                screenSharingState: false,
                microphoneState: false,
                megaphoneState: false,
                characterTextures: socketData.characterTextures,
                visitCardUrl: socketData.visitCardUrl ?? undefined,
                chatID: socketData.displayChatID ?? socketData.chatID,
            }),
            lowercaseName: socketData.name.toLowerCase(),
        };

        try {
            socketData.spaces.add(this._space.name);

            this._space._localConnectedUserWithSpaceUser.set(client, spaceUser);

            this._space._localConnectedUser.set(spaceUserId, client);

            await this._space.query.send({
                $case: "addSpaceUserQuery",
                addSpaceUserQuery: {
                    spaceName: this._space.name,
                    user: spaceUser,
                    filterType: filterType,
                },
            });

            debug(`${this._space.name} : user add sent ${spaceUser.spaceUserId}`);
        } catch (e) {
            socketData.spaces.delete(this._space.name);
            this._space._localConnectedUser.delete(spaceUser.spaceUserId);
            this._space._localWatchers.delete(spaceUser.spaceUserId);
            this._space._localConnectedUserWithSpaceUser.delete(client);
            if (this._space.isEmpty()) {
                this._space.cleanup();
            } else if (e instanceof Error && e.name === "TimeoutError") {
                // The back can still process the query we stopped waiting for. The stream is ordered, so this removal
                // comes after it and before any new attempt.
                this.removeUserFromBack(spaceUserId).catch((error) => {
                    console.error("Error while removing a user whose join timed out", error);
                    Sentry.captureException(error);
                });
            }
            throw e;
        }
    }

    updateUser(spaceUser: PartialSpaceUser, updateMask: string[]): void {
        const spaceUserId = spaceUser.spaceUserId;
        if (!spaceUserId) {
            throw new Error("spaceUserId not found");
        }

        const spaceUserFromPusher = this._space._localConnectedUser.get(spaceUserId);

        if (!spaceUserFromPusher) {
            throw new Error("spaceUser not found");
        }

        this.forwardMessageToSpaceBack({
            $case: "updateSpaceUserMessage",
            updateSpaceUserMessage: {
                spaceName: this._space.name,
                user: SpaceUser.fromPartial(spaceUser),
                updateMask,
            },
        });
    }

    // Unregistering awaits a round trip to the back. A second call for the same socket during that
    // await (e.g. an explicit leave overlapping with the socket-close sweep) must not resend the
    // delete-to-notify / remove messages: the back would receive them after the user is gone.
    private readonly unregisteringSockets = new Map<PusherWebSocket, Promise<void>>();

    unregisterUser(socket: PusherWebSocket): Promise<void> {
        const inFlight = this.unregisteringSockets.get(socket);
        if (inFlight) {
            return inFlight;
        }
        const promise = this.doUnregisterUser(socket).finally(() => {
            this.unregisteringSockets.delete(socket);
        });
        this.unregisteringSockets.set(socket, promise);
        return promise;
    }

    private async doUnregisterUser(socket: PusherWebSocket): Promise<void> {
        const userData = socket.getUserData();

        const spaceUserId = userData.spaceUserId;
        if (!spaceUserId) {
            throw new Error("spaceUserId not found");
        }

        if (!this._space._localConnectedUser.has(spaceUserId)) {
            console.error(`Trying to remove user ${spaceUserId} that does not exist in space ${this._space.name}`);
            Sentry.captureException(
                new Error(`Trying to remove user ${spaceUserId} that does not exist in space ${this._space.name}`),
            );
        }

        // Cancel a pending watch before awaiting removal from the back.
        this._space._localWatchers.delete(spaceUserId);
        const spaceUser = this._space._localConnectedUserWithSpaceUser.get(socket);

        if (spaceUser) {
            this.deleteUserFromNotify(spaceUser);
        }

        try {
            await this.removeUserFromBack(spaceUserId);
        } finally {
            userData.spaces.delete(this._space.name);
            this._space._localConnectedUser.delete(spaceUserId);
            this._space._localWatchers.delete(spaceUserId);
            this._space._localConnectedUserWithSpaceUser.delete(socket);
            if (this._space.isEmpty()) {
                this._space.cleanup();
            }
        }

        debug(
            `${this._space.name} : watcher removed ${userData.name}. Watcher count ${this._space._localConnectedUser.size}`,
        );

        debug(`${this._space.name} : user remove sent ${spaceUserId}`);
    }

    private async removeUserFromBack(spaceUserId: string): Promise<void> {
        await this._space.query.send({
            $case: "removeSpaceUserQuery",
            removeSpaceUserQuery: {
                spaceName: this._space.name,
                spaceUserId,
            },
            // TODO: we should consider adding an abort signal here
        });
    }

    updateMetadata(metadata: { [key: string]: unknown }, senderId: string): void {
        const senderSocket = this._space._localConnectedUser.get(senderId);
        if (!senderSocket) {
            throw new Error("Sender socket not found");
        }

        this.forwardMessageToSpaceBack({
            $case: "updateSpaceMetadataPusherToBackMessage",
            updateSpaceMetadataPusherToBackMessage: {
                spaceName: this._space.name,
                metadata: JSON.stringify(metadata),
                senderId,
            },
        });
    }

    forwardMessageToSpaceBack(pusherToBackSpaceMessage: PusherToBackSpaceMessage["message"]): void {
        if (!this._space.spaceStreamToBackPromise) {
            throw new Error("Space stream to back not found");
        }
        this._space.spaceStreamToBackPromise
            .then((spaceStreamToBack) => {
                if (spaceStreamToBack.closed) {
                    console.warn("Trying to forward message to space back but the connection is closed", {
                        spaceName: this._space.name,
                        messageCase: pusherToBackSpaceMessage?.$case,
                    });
                    return;
                }
                spaceStreamToBack.write(
                    {
                        message: pusherToBackSpaceMessage,
                    },
                    (error: unknown) => {
                        if (error) {
                            console.error("Error while forwarding message to space back", error);
                            Sentry.captureException(error);
                        }
                    },
                );

                if (pusherToBackSpaceMessage && pusherToBackSpaceMessage.$case) {
                    this._clientEventsEmitter.emitSpaceEvent(this._space.name, pusherToBackSpaceMessage.$case);
                }
            })
            .catch((error) => {
                console.error("Error while forwarding message to space back", error);
                Sentry.captureException(error);
            });
    }

    syncLocalUsersWithServer(localUsers: SpaceUser[]): void {
        this.forwardMessageToSpaceBack({
            $case: "syncSpaceUsersMessage",
            syncSpaceUsersMessage: {
                spaceName: this._space.name,
                users: localUsers,
            },
        });
    }

    addUserToNotify(user: SpaceUser): void {
        this.forwardMessageToSpaceBack({
            $case: "addSpaceUserToNotifyMessage",
            addSpaceUserToNotifyMessage: {
                spaceName: this._space.name,
                user,
            },
        });
    }

    deleteUserFromNotify(user: SpaceUser): void {
        this.forwardMessageToSpaceBack({
            $case: "deleteSpaceUserToNotifyMessage",
            deleteSpaceUserToNotifyMessage: {
                spaceName: this._space.name,
                user,
            },
        });
    }
    leaveSpace(): void {
        this.forwardMessageToSpaceBack({
            $case: "leaveSpaceMessage",
            leaveSpaceMessage: {
                spaceName: this._space.name,
            },
        });
    }

    sendPublicEvent(event: PublicEventFrontToPusher, senderSocket: SocketData): void {
        const senderSpaceUser = this._space.users.get(senderSocket.spaceUserId || "");

        if (!event.spaceEvent?.event) {
            throw new Error("Event is required in spaceEvent");
        }

        const processedEvent = this.eventProcessor.processPublicEvent(
            event.spaceEvent.event,
            senderSpaceUser,
            senderSocket,
        );

        this.forwardMessageToSpaceBack({
            $case: "publicEvent",
            publicEvent: {
                senderUserId: senderSocket.spaceUserId,
                spaceEvent: {
                    event: processedEvent,
                },
                spaceName: this._space.name,
            },
        });
    }

    sendPrivateEvent(event: PrivateEventFrontToPusher, senderSocket: SocketData): void {
        const senderSpaceUser = this._space.users.get(senderSocket.spaceUserId);

        if (!event.spaceEvent?.event) {
            throw new Error("Event is required in spaceEvent");
        }

        if (!isClientPrivateEvent(event.spaceEvent.event)) {
            debug(`${senderSocket.spaceUserId} cannot send ${event.spaceEvent.event.$case}, event dropped`);
            return;
        }

        const processedEvent = this.eventProcessor.processPrivateEvent(event.spaceEvent.event, senderSpaceUser);

        this.forwardMessageToSpaceBack({
            $case: "privateEvent",
            privateEvent: {
                senderUserId: senderSocket.spaceUserId,
                receiverUserId: event.receiverUserId,
                spaceEvent: {
                    event: processedEvent,
                },
                spaceName: this._space.name,
            },
        });
    }
}
