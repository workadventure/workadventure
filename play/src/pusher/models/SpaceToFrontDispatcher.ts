import type {
    BackToPusherSpaceMessage,
    InitSpaceUsersMessage,
    NonUndefinedFields,
    PrivateEventBackToPusher,
    PublicEvent,
    SubMessage,
} from "@workadventure/messages";
import { noUndefined, SpaceUser } from "@workadventure/messages";
import * as Sentry from "@sentry/node";
import debug from "debug";
import { applyFieldMask } from "protobuf-fieldmask";
import { z } from "zod";
import { Deferred, spaceStateSchema } from "@workadventure/shared-utils";
import type { Operation } from "fast-json-patch";
// Default import: under Node ESM this CommonJS package exposes no named exports.
import jsonpatch from "fast-json-patch";
import { asError } from "catch-unknown";
import { mergeSpaceUser } from "../../common/mergeSpaceUser";
import type { PusherWebSocket } from "../services/PusherWebSocket";
import type { EventProcessor } from "./EventProcessor";
import type { SpaceUserExtended, Space, PartialSpaceUser } from "./Space";
import type { SpaceNotificationContext, SpaceNotificationStrategy } from "./SpaceNotificationStrategy";
import { SpaceNotificationStrategyFactory } from "./SpaceNotificationStrategy";

export interface SpaceToFrontDispatcherInterface {
    handleMessage(message: BackToPusherSpaceMessage): void;
    notifyMe(watcher: PusherWebSocket, subMessage: SubMessage): void;
    notifyMeAddUser(watcher: PusherWebSocket, user: SpaceUserExtended): void;
    waitForInit(): Promise<void>;
    notifyMeInit(watcher: PusherWebSocket): void;
    notifyMeState(socket: PusherWebSocket): Promise<void>;
    /**
     * Notify all watchers in this space. Notification is done only to watchers.
     */
    notifyAll(subMessage: SubMessage): void;
    /**
     * Notify everybody in this space, including non-watchers. Used to propagate the "disconnect" message.
     */
    notifyAllIncludingNonWatchers(subMessage: SubMessage): void;
}

export class SpaceToFrontDispatcher implements SpaceToFrontDispatcherInterface, SpaceNotificationContext {
    private initDeferred = new Deferred<void>();
    private readonly strategy: SpaceNotificationStrategy;

    constructor(
        private readonly _space: Space,
        private readonly eventProcessor: EventProcessor,
    ) {
        this.strategy = SpaceNotificationStrategyFactory.getStrategy(_space.filterType);
    }

    // ==================== SpaceNotificationContext Implementation ====================

    get spaceName(): string {
        return this._space.name;
    }

    get localName(): string {
        return this._space.localName;
    }

    get users(): Map<string, SpaceUserExtended> {
        return this._space.users;
    }

    get localWatchers(): Set<string> {
        return this._space._localWatchers;
    }

    get localConnectedUser(): Map<string, PusherWebSocket> {
        return this._space._localConnectedUser;
    }

    get localConnectedUserWithSpaceUser(): Map<PusherWebSocket, SpaceUserExtended> {
        return this._space._localConnectedUserWithSpaceUser;
    }
    handleMessage(message: BackToPusherSpaceMessage): void {
        if (!message.message) {
            console.warn("spaceStreamToBack => Empty message received.", message);
            return;
        }

        try {
            switch (message.message.$case) {
                case "initSpaceUsersMessage": {
                    const initSpaceUsersMessage = noUndefined(message.message.initSpaceUsersMessage);
                    this.initSpaceUsersMessage(initSpaceUsersMessage);
                    break;
                }
                case "addSpaceUserMessage": {
                    const addSpaceUserMessage = noUndefined(message.message.addSpaceUserMessage);
                    this.addUser(addSpaceUserMessage.user);
                    break;
                }
                case "updateSpaceUserMessage": {
                    const updateSpaceUserMessage = noUndefined(message.message.updateSpaceUserMessage);
                    try {
                        this.updateUser(updateSpaceUserMessage.user, updateSpaceUserMessage.updateMask);
                    } catch (err) {
                        console.warn("User not found, maybe left the space", err);
                    }
                    break;
                }
                case "removeSpaceUserMessage": {
                    this.removeUser(message.message.removeSpaceUserMessage.spaceUserId);
                    break;
                }
                case "updateSpaceMetadataMessage": {
                    const updateSpaceMetadataMessage = message.message.updateSpaceMetadataMessage;

                    const isMetadata = z
                        .record(z.string(), z.unknown())
                        .safeParse(JSON.parse(updateSpaceMetadataMessage.metadata));
                    if (!isMetadata.success) {
                        Sentry.captureException(`Invalid metadata received. ${updateSpaceMetadataMessage.metadata}`);
                        console.error("Invalid metadata received.", updateSpaceMetadataMessage.metadata);
                        return;
                    }

                    this.updateMetadata(isMetadata.data);
                    break;
                }
                case "spaceStatePatchMessage": {
                    this.applyStatePatch(message.message.spaceStatePatchMessage.patch);
                    break;
                }
                case "pingMessage": {
                    throw new Error(`${message.message.$case} should not be received by the dispatcher`);
                }
                case "kickOffMessage": {
                    debug("[space] kickOffSMessage received");
                    this._space.forwarder.forwardMessageToSpaceBack({
                        $case: "kickOffMessage",
                        kickOffMessage: {
                            userId: message.message.kickOffMessage.userId,
                            spaceName: message.message.kickOffMessage.spaceName,
                        },
                    });
                    break;
                }
                case "publicEvent": {
                    debug("[space] publicEvent received");
                    this.sendPublicEvent(noUndefined(message.message.publicEvent));
                    break;
                }
                case "privateEvent": {
                    debug("[space] privateEvent received");
                    const privateEvent = message.message.privateEvent;
                    this.sendPrivateEvent(noUndefined(privateEvent));
                    break;
                }
                case "spaceAnswerMessage": {
                    if (message.message.spaceAnswerMessage.answer === undefined) {
                        console.error("Invalid message received. Answer missing.", message.message.spaceAnswerMessage);
                        throw new Error("Invalid message received. Answer missing.");
                    }
                    this._space.query.receiveAnswer(
                        message.message.spaceAnswerMessage.id,
                        message.message.spaceAnswerMessage.answer,
                    );
                    break;
                }
                default: {
                    const _exhaustiveCheck: never = message.message;
                }
            }
        } catch (error) {
            console.error(error);
            Sentry.captureException(error);
        }
    }

    // This function is called when we received a message from the back (initialization of the user list)
    private initSpaceUsersMessage(initMessage: InitSpaceUsersMessage) {
        const { users: spaceUsers, metadata: metadataJson, state: stateJson } = initMessage;

        for (const spaceUser of spaceUsers) {
            if (this._space.users.has(spaceUser.spaceUserId)) {
                throw new Error(
                    `During init... user ${spaceUser.spaceUserId} already exists in space ${this._space.name}`,
                );
            }

            // Check if this is a local user - if so, reuse the existing object from _localConnectedUserWithSpaceUser
            // This ensures both maps point to the same object and updates are synchronized
            const localSocket = this._space._localConnectedUser.get(spaceUser.spaceUserId);
            let user: SpaceUserExtended;

            if (localSocket) {
                const existingLocalUser = this._space._localConnectedUserWithSpaceUser.get(localSocket);
                if (existingLocalUser) {
                    // Reuse the existing local user object and merge any updates from the back
                    mergeSpaceUser(existingLocalUser, spaceUser);
                    user = existingLocalUser;
                } else {
                    // This indicates an unexpected state - socket exists but user object doesn't
                    console.warn(
                        `[SpaceToFrontDispatcher.initSpaceUsersMessage] Local socket found but no user in ` +
                            `_localConnectedUserWithSpaceUser for ${spaceUser.spaceUserId}. Creating new object.`,
                    );
                    Sentry.captureMessage(
                        `Local socket found but no user in _localConnectedUserWithSpaceUser for ${spaceUser.spaceUserId}`,
                        "warning",
                    );
                    user = { ...spaceUser, lowercaseName: spaceUser.name.toLowerCase() };
                }
            } else {
                // Remote user - create a new object
                user = { ...spaceUser, lowercaseName: spaceUser.name.toLowerCase() };
            }

            this._space.users.set(spaceUser.spaceUserId, user);
            debug(`${this._space.name} : user added during init ${spaceUser.spaceUserId}.`);
        }

        debug(`${this._space.name} : init done. User count ${this._space.users.size}`);

        try {
            if (stateJson) {
                this._space.state = spaceStateSchema.parse(JSON.parse(stateJson));
            }
            if (metadataJson) {
                const parsedMetadata = JSON.parse(metadataJson);
                const isMetadata = z.record(z.string(), z.unknown()).safeParse(parsedMetadata);

                if (isMetadata.success) {
                    for (const [key, value] of Object.entries(isMetadata.data)) {
                        this._space.metadata.set(key, value);
                    }
                }
            }
        } catch (error) {
            const err = asError(error);
            const message = `[SpaceToFrontDispatcher.initSpaceUsersMessage] Failed to parse metadata JSON for space ${this._space.name}`;
            // Log to console for visibility in logs
            console.error(message, err);
            // Report to Sentry for monitoring
            Sentry.captureException(err);
        } finally {
            this.initDeferred.resolve();
        }
    }

    // This function is called when we received a message from the back
    private addUser(spaceUser: SpaceUser) {
        if (this._space.users.has(spaceUser.spaceUserId)) {
            console.warn(`User ${spaceUser.spaceUserId} already exists in space ${this._space.name}`);
            return;
        }

        // Check if this is a local user - if so, reuse the existing object from _localConnectedUserWithSpaceUser
        const localSocket = this._space._localConnectedUser.get(spaceUser.spaceUserId);
        let user: SpaceUserExtended;

        if (localSocket) {
            const existingLocalUser = this._space._localConnectedUserWithSpaceUser.get(localSocket);
            if (existingLocalUser) {
                mergeSpaceUser(existingLocalUser, spaceUser);
                user = existingLocalUser;
            } else {
                // This indicates an unexpected state - socket exists but user object doesn't
                console.warn(
                    `[SpaceToFrontDispatcher.addUser] Local socket found but no user in ` +
                        `_localConnectedUserWithSpaceUser for ${spaceUser.spaceUserId}. Creating new object.`,
                );
                Sentry.captureMessage(
                    `Local socket found but no user in _localConnectedUserWithSpaceUser for ${spaceUser.spaceUserId}`,
                    "warning",
                );
                user = { ...spaceUser, lowercaseName: spaceUser.name.toLowerCase() };
            }
        } else {
            user = { ...spaceUser, lowercaseName: spaceUser.name.toLowerCase() };
        }

        this._space.users.set(spaceUser.spaceUserId, user);

        // Use strategy to notify watchers about the new user
        this.strategy.onUserAdded(this, user);
    }

    // This function is called when we received a message from the back
    private updateUser(spaceUser: PartialSpaceUser, updateMask: string[]) {
        const user = this._space.users.get(spaceUser.spaceUserId);
        if (!user) {
            throw new Error(`User not found in this space ${spaceUser.spaceUserId}`);
        }

        // For LiveStreaming strategy, track role changes BEFORE applying the update
        const liveStreamingStrategy = SpaceNotificationStrategyFactory.getLiveStreamingStrategy();
        const previousRole = liveStreamingStrategy.getUserRole(user);

        const updateValues = applyFieldMask(spaceUser, updateMask);
        mergeSpaceUser(user, updateValues);

        if (spaceUser.name) user.lowercaseName = spaceUser.name.toLowerCase();
        debug(`${this._space.name} : user updated ${spaceUser.spaceUserId}`);

        // Check for role change and handle it specially for LiveStreaming
        const newRole = liveStreamingStrategy.getUserRole(user);
        if (previousRole !== newRole && this.strategy === liveStreamingStrategy) {
            liveStreamingStrategy.handleRoleChange(this, user, previousRole, newRole, updateMask);
            return;
        }

        // Use strategy to notify watchers about the update
        this.strategy.onUserUpdated(this, user, spaceUser, updateMask);
    }

    // ==================== SpaceNotificationContext Message Helpers ====================

    public createAddUserMessage(user: SpaceUserExtended): SubMessage {
        return {
            message: {
                $case: "addSpaceUserMessage",
                addSpaceUserMessage: {
                    spaceName: this._space.localName,
                    user: this.toSpaceUser(user),
                },
            },
        };
    }

    public createUpdateUserMessage(user: SpaceUserExtended, updateMask: string[]): SubMessage {
        return {
            message: {
                $case: "updateSpaceUserMessage",
                updateSpaceUserMessage: {
                    spaceName: this._space.localName,
                    user: this.toSpaceUser(user),
                    updateMask,
                },
            },
        };
    }

    public createRemoveUserMessage(spaceUserId: string): SubMessage {
        return {
            message: {
                $case: "removeSpaceUserMessage",
                removeSpaceUserMessage: {
                    spaceName: this._space.localName,
                    spaceUserId,
                },
            },
        };
    }

    // This function is called when we received a message from the back
    private removeUser(spaceUserId: string) {
        const user = this._space.users.get(spaceUserId);
        if (user) {
            // Use strategy to notify watchers about the removal BEFORE deleting the user
            this.strategy.onUserRemoved(this, user);

            this._space.users.delete(spaceUserId);
            debug(`${this._space.name} : user removed ${spaceUserId}. User count ${this._space.users.size}`);
        } else {
            console.warn(`User not found in this space ${spaceUserId}`);
        }
    }

    private updateMetadata(metadata: { [key: string]: unknown }) {
        // Set all value of metadata in the space
        for (const [key, value] of Object.entries(metadata)) {
            this._space.metadata.set(key, value);
        }

        const subMessage: SubMessage = {
            message: {
                $case: "updateSpaceMetadataMessage",
                updateSpaceMetadataMessage: {
                    spaceName: this._space.localName,
                    metadata: JSON.stringify(metadata),
                },
            },
        };

        this.notifyAllMetadata(subMessage);
    }

    private applyStatePatch(patchJson: string) {
        const patch = JSON.parse(patchJson) as Operation[];
        this._space.state = jsonpatch.applyPatch(this._space.state, patch).newDocument;

        // Like metadata, the state goes to every user connected to the space, watching or not.
        this._space._localConnectedUser.forEach((socket) => {
            socket.emitInBatch({
                message: {
                    $case: "spaceStatePatchMessage",
                    spaceStatePatchMessage: {
                        spaceName: this._space.localName,
                        patch: patchJson,
                    },
                },
            });
        });
    }

    private notifyAllMetadata(subMessage: SubMessage) {
        this._space._localConnectedUser.forEach((watcher) => {
            const socketData = watcher.getUserData();
            if (subMessage.message?.$case === "updateSpaceMetadataMessage") {
                debug(`${this._space.name} : metadata update sent to ${socketData.name}`);
                subMessage.message.updateSpaceMetadataMessage.spaceName = this._space.localName;

                watcher.emitInBatch(subMessage);
            }
        });
    }

    /**
     * Notify all watchers in this space. Notification is done only to watchers.
     * To tell watchers about a user, call the strategy instead: with LIVE_STREAMING_USERS_WITH_FEEDBACK, not every
     * watcher sees every user.
     */
    public notifyAll(subMessage: SubMessage) {
        this._space._localWatchers.forEach((watcherId) => {
            const watcher = this._space._localConnectedUser.get(watcherId);

            if (!watcher) {
                console.error(`Watcher ${watcherId} not found`);
                Sentry.captureException(`Watcher ${watcherId} not found`);
                return;
            }

            this.notifyMe(watcher, subMessage);
        });
    }

    /**
     * Notify everybody in this space, including non-watchers. Used to propagate the "disconnect" message.
     */
    public notifyAllIncludingNonWatchers(subMessage: SubMessage) {
        this._space._localConnectedUser.forEach((socket) => {
            this.notifyMe(socket, subMessage);
        });
    }

    public notifyMe(watcher: PusherWebSocket, subMessage: SubMessage) {
        watcher.emitInBatch(subMessage);
    }

    public notifyMeAddUser(watcher: PusherWebSocket, user: SpaceUserExtended) {
        const subMessage: SubMessage = {
            message: {
                $case: "addSpaceUserMessage",
                addSpaceUserMessage: {
                    spaceName: this._space.localName,
                    user,
                },
            },
        };
        this.notifyMe(watcher, subMessage);
    }

    public notifyMeInit(watcher: PusherWebSocket): void {
        let users = Array.from(this._space.users.values());

        // Use strategy to filter users for this observer
        const observer = this._space._localConnectedUserWithSpaceUser.get(watcher);
        if (observer) {
            users = this.strategy.filterUsersForObserver(this, observer, users);
        }

        const subMessage: SubMessage = {
            message: {
                $case: "initSpaceUsersMessage",
                initSpaceUsersMessage: {
                    spaceName: this._space.localName,
                    users,
                    metadata: JSON.stringify(Object.fromEntries(this._space.metadata)),
                    // The front gets the state when it joins the space (notifyMeState), not when it watches it.
                    state: "",
                },
            },
        };

        this.notifyMe(watcher, subMessage);
    }

    /**
     * Sends the whole state to a user who just joined the space, as a patch replacing the root. The patches that
     * follow reach every user of the space, watching it or not, so from then on their copy stays up to date.
     */
    public async notifyMeState(socket: PusherWebSocket) {
        const member = this.localConnectedUserWithSpaceUser.get(socket);
        await this.waitForInit();
        if (!member || this.localConnectedUserWithSpaceUser.get(socket) !== member) {
            return;
        }
        socket.emitInBatch({
            message: {
                $case: "spaceStatePatchMessage",
                spaceStatePatchMessage: {
                    spaceName: this._space.localName,
                    patch: JSON.stringify([{ op: "replace", path: "", value: this._space.state }]),
                },
            },
        });
    }

    private sendPublicEvent(message: NonUndefinedFields<PublicEvent>) {
        const spaceEvent = noUndefined(message.spaceEvent);

        // FIXME: this should be unnecessary because of the noUndefined call above
        // noUndefined does not seem to return an appropriate type
        if (!spaceEvent.event) {
            throw new Error("Event is required in spaceEvent");
        }

        this.notifyAllUsers(
            {
                message: {
                    $case: "publicEvent",
                    publicEvent: {
                        senderUserId: message.senderUserId,
                        spaceEvent: {
                            event: spaceEvent.event,
                        },
                        // The name of the space in the browser is the local name (i.e. the name without the "world" prefix)
                        spaceName: this._space.localName,
                    },
                },
            },
            message.senderUserId,
        );
    }

    private sendPrivateEvent(message: NonUndefinedFields<PrivateEventBackToPusher>) {
        const spaceEvent = noUndefined(message.spaceEvent);

        // FIXME: this should be unnecessary because of the noUndefined call above
        // noUndefined does not seem to return an appropriate type
        if (!spaceEvent.event) {
            throw new Error("Event is required in spaceEvent");
        }

        const receiver = this._space._localConnectedUser.get(message.receiverUserId);

        if (!receiver) {
            console.warn(
                `Private message receiver ${message.receiverUserId} not found in space ${this._space.name}. Possibly disconnected or left the space.`,
            );
            return;
        }

        const receiverSpaceUser = this._space._localConnectedUserWithSpaceUser.get(receiver);
        if (!receiverSpaceUser) {
            console.warn(
                `Private message receiver ${message.receiverUserId} not found in space ${this._space.name}. Possibly disconnected or left the space.`,
            );
            return;
        }

        const receiverSocket = this._space._localConnectedUser.get(message.receiverUserId);

        if (!receiverSocket) {
            console.warn(`Private message receiver ${message.receiverUserId} not connected to this pusher`);
            return;
        }

        const extendedSender = {
            ...message.sender,
            lowercaseName: message.sender.name.toLowerCase(),
        };

        receiverSocket.emitInBatch({
            message: {
                $case: "privateEvent",
                privateEvent: {
                    sender: extendedSender,
                    receiverUserId: message.receiverUserId,
                    spaceEvent: {
                        event: this.eventProcessor.processPrivateEvent(spaceEvent.event, extendedSender),
                    },
                    // The name of the space in the browser is the local name (i.e. the name without the "world" prefix)
                    spaceName: this._space.localName,
                },
            },
        });
    }
    /**
     * Notify all users in this space expect the sender. Notification is done despite users watching or not.
     * It is used solely for public events.
     */
    private notifyAllUsers(subMessage: SubMessage, senderId: string) {
        for (const [socket, spaceUser] of this._space._localConnectedUserWithSpaceUser.entries()) {
            if (spaceUser.spaceUserId !== senderId) {
                socket.emitInBatch(subMessage);
            }
        }
    }

    public waitForInit(): Promise<void> {
        return this.initDeferred.promise;
    }

    /**
     * Converts a SpaceUserExtended to a SpaceUser by removing the extra properties.
     */
    public toSpaceUser(user: SpaceUserExtended): SpaceUser {
        // Destructure to remove lowercaseName and keep only SpaceUser properties
        // eslint-disable-next-line @typescript-eslint/no-unused-vars
        const { lowercaseName, ...spaceUser } = user;
        return SpaceUser.fromPartial(spaceUser);
    }
}
