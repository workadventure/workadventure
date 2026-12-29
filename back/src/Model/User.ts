import type { ServerDuplexStream } from "@grpc/grpc-js";
import * as Sentry from "@sentry/node";
import type {
    ApplicationMessage,
    CharacterTextureMessage,
    CompanionTextureMessage,
    PusherToBackMessage,
    SayMessage,
    ServerToClientMessage,
    SetPlayerVariableMessage,
    SubMessage,
} from "@workadventure/messages";
import { AvailabilityStatus, SetPlayerDetailsMessage, SetPlayerVariableMessage_Scope } from "@workadventure/messages";
import type { Movable } from "@workadventure/shared-utils";
import { Subject } from "rxjs";
import type { PositionNotifier } from "../Model/PositionNotifier";
import type { Zone } from "../Model/Zone";
import { PlayerVariables } from "../Services/PlayersRepository/PlayerVariables";
import { getPlayersVariablesRepository } from "../Services/PlayersRepository/PlayersVariablesRepository";
import { VoidPlayersVariablesRepository } from "../Services/PlayersRepository/VoidPlayersVariablesRepository";
import type { BrothersFinder } from "./BrothersFinder";
import type { CustomJsonReplacerInterface } from "./CustomJsonReplacerInterface";
import type { Group } from "./Group";
import type { PointInterface } from "./Websocket/PointInterface";

export type UserSocket = ServerDuplexStream<PusherToBackMessage, ServerToClientMessage>;

export class User implements Movable, CustomJsonReplacerInterface {
    private readonly movedSubject = new Subject<PointInterface>();
    public readonly moved$ = this.movedSubject.asObservable();

    public listenedZones: Set<Zone>;
    public group?: Group;
    private _following: User | undefined;
    private followedBy: Set<User> = new Set<User>();
    public disconnected = false;
    private isRoomJoinedMessage = false;
    private pendingMessages: NonNullable<ServerToClientMessage["message"]>[] = [];
    /**
     * A map of abort controllers we can use to abort queries done by this user.
     */
    public readonly queryMessageAbortControllers = new Map<number, AbortController>();

    public constructor(
        public id: number,
        public readonly uuid: string,
        public readonly isLogged: boolean,
        public readonly IPAddress: string,
        private position: PointInterface,
        private positionNotifier: PositionNotifier,
        private availabilityStatus: AvailabilityStatus,
        public readonly socket: UserSocket,
        public readonly tags: string[],
        public readonly canEdit: boolean,
        public readonly visitCardUrl: string | null,
        public readonly name: string,
        public readonly characterTextures: CharacterTextureMessage[],
        private readonly variables: PlayerVariables,
        private readonly brothersFinder: BrothersFinder,
        public readonly companionTexture?: CompanionTextureMessage,
        private outlineColor?: number,
        private voiceIndicatorShown?: boolean,
        public readonly activatedInviteUser?: boolean,
        /** @deprecated This is never set anywhere in the code. */
        public readonly applications?: ApplicationMessage[],
        public chatID?: string,
        private sayMessage?: SayMessage,
        // Unique identifier for the browser tab, used to detect reconnections from the same tab
        public readonly tabId?: string,
    ) {
        this.listenedZones = new Set<Zone>();

        this.positionNotifier.enter(this);
    }

    public static async create(
        id: number,
        uuid: string,
        isLogged: boolean,
        IPAddress: string,
        position: PointInterface,
        positionNotifier: PositionNotifier,
        availabilityStatus: AvailabilityStatus,
        socket: UserSocket,
        tags: string[],
        canEdit: boolean,
        visitCardUrl: string | null,
        name: string,
        characterTextures: CharacterTextureMessage[],
        roomUrl: string,
        roomGroup: string | undefined,
        brothersFinder: BrothersFinder,
        companionTexture?: CompanionTextureMessage,
        outlineColor?: number,
        voiceIndicatorShown?: boolean,
        activatedInviteUser?: boolean,
        applications?: ApplicationMessage[],
        chatID?: string,
        sayMessage?: SayMessage,
        tabId?: string,
    ): Promise<User> {
        const playersVariablesRepository = isLogged
            ? await getPlayersVariablesRepository()
            : new VoidPlayersVariablesRepository();
        const variables = new PlayerVariables(uuid, roomUrl, roomGroup, playersVariablesRepository, isLogged);
        await variables.load();

        return new User(
            id,
            uuid,
            isLogged,
            IPAddress,
            position,
            positionNotifier,
            availabilityStatus,
            socket,
            tags,
            canEdit,
            visitCardUrl,
            name,
            characterTextures,
            variables,
            brothersFinder,
            companionTexture,
            outlineColor,
            voiceIndicatorShown,
            activatedInviteUser,
            applications,
            chatID,
            sayMessage,
            tabId,
        );
    }

    public getPosition(): PointInterface {
        return this.position;
    }

    public setPosition(position: PointInterface): void {
        const oldPosition = this.position;
        this.position = position;
        this.positionNotifier.updatePosition(this, position, oldPosition);
        this.movedSubject.next(position);
    }

    public addFollower(follower: User): void {
        if (follower.following && follower.following !== this) {
            follower.following.detachFollower(follower);
        }
        this.followedBy.add(follower);
        follower._following = this;

        this.write({
            $case: "followConfirmationMessage",
            followConfirmationMessage: {
                follower: follower.id,
                leader: this.id,
            },
        });
    }

    public delFollower(follower: User): void {
        if (follower.following && follower.following !== this) return;
        follower.write(this.detachFollower(follower));
    }

    private detachFollower(follower: User) {
        this.followedBy.delete(follower);
        follower._following = undefined;

        const clientMessage = {
            $case: "followAbortMessage",
            followAbortMessage: {
                follower: follower.id,
                leader: this.id,
            },
        } as const;
        this.write(clientMessage);
        return clientMessage;
    }

    public hasFollowers(): boolean {
        return this.followedBy.size !== 0;
    }

    public get isSpeaking(): boolean {
        return this.voiceIndicatorShown === true;
    }

    public getOutlineColor(): number | undefined {
        return this.outlineColor;
    }

    public getAvailabilityStatus(): AvailabilityStatus {
        return this.availabilityStatus;
    }

    public getSayMessage(): SayMessage | undefined {
        return this.sayMessage;
    }

    public get silent(): boolean {
        return (
            this.availabilityStatus === AvailabilityStatus.DENY_PROXIMITY_MEETING ||
            this.availabilityStatus === AvailabilityStatus.SILENT ||
            this.availabilityStatus === AvailabilityStatus.JITSI ||
            this.availabilityStatus === AvailabilityStatus.BBB ||
            this.availabilityStatus === AvailabilityStatus.SPEAKER ||
            this.availabilityStatus === AvailabilityStatus.DO_NOT_DISTURB ||
            this.availabilityStatus === AvailabilityStatus.BACK_IN_A_MOMENT ||
            this.availabilityStatus === AvailabilityStatus.LIVEKIT ||
            this.availabilityStatus === AvailabilityStatus.LISTENER ||
            this.availabilityStatus === AvailabilityStatus.SOUND_BLOCKED
        );
    }

    get following(): User | undefined {
        return this._following;
    }

    public stopLeading(switchingFollower?: User): User[] {
        const released = [...this.followedBy].filter((user) => user !== switchingFollower);
        for (const follower of released) this.delFollower(follower);
        return released;
    }

    private batchedMessages: SubMessage[] = [];
    private batchTimeout: NodeJS.Timeout | null = null;

    public emitInBatch(payload: SubMessage): void {
        this.batchedMessages.push(payload);

        if (this.batchTimeout === null) {
            this.batchTimeout = setTimeout(() => {
                /*if (socket.disconnecting) {
                    return;
                }*/

                this.write({
                    $case: "batchMessage",
                    batchMessage: {
                        event: "", // FIXME: remove event
                        payload: this.batchedMessages,
                    },
                });
                this.batchedMessages = [];
                this.batchTimeout = null;
            }, 100);
        }
    }

    public updateDetails(details: SetPlayerDetailsMessage) {
        if (details.removeOutlineColor) {
            this.outlineColor = undefined;
        } else if (details.outlineColor !== undefined) {
            this.outlineColor = details.outlineColor;
        }
        if (details.showVoiceIndicator !== undefined) {
            this.voiceIndicatorShown = details.showVoiceIndicator;
        }

        const availabilityStatus = details.availabilityStatus;
        if (availabilityStatus && availabilityStatus !== this.availabilityStatus) {
            this.availabilityStatus = availabilityStatus;
        }

        if (details.chatID !== undefined) {
            this.chatID = details.chatID;
        }

        if (details.setVariable) {
            const setVariable = this.updatePlayerVariable(details.setVariable);
            if (
                !setVariable &&
                details.outlineColor === undefined &&
                !details.removeOutlineColor &&
                details.showVoiceIndicator === undefined &&
                !details.availabilityStatus &&
                details.chatID === undefined &&
                !details.sayMessage
            )
                return;
            details = { ...details, setVariable };
        }

        const sayMessage = details.sayMessage;
        if (sayMessage) {
            if (sayMessage.message) {
                this.sayMessage = sayMessage;
            } else {
                this.sayMessage = undefined;
            }
        }

        this.positionNotifier.updatePlayerDetails(this, details);
    }

    public getVariables(): PlayerVariables {
        return this.variables;
    }

    private updatePlayerVariable(update: SetPlayerVariableMessage): SetPlayerVariableMessage | undefined {
        if (
            update.scope !== SetPlayerVariableMessage_Scope.ROOM &&
            update.scope !== SetPlayerVariableMessage_Scope.WORLD
        ) {
            console.warn("Unrecognized scope for SetPlayerVariableMessage");
            return undefined;
        }
        const siblings = update.persist
            ? [...this.brothersFinder.getBrothers(this)].filter((tab) => tab.isLogged === this.isLogged)
            : [];
        const now = Date.now();
        const visible = this.applyVariable(update, { now, author: true, notifyOwner: siblings.length > 0 });
        for (const tab of siblings) {
            const setVariable = tab.applyVariable(update, { now, author: false, notifyOwner: true });
            if (setVariable) {
                tab.positionNotifier.updatePlayerDetails(tab, SetPlayerDetailsMessage.fromPartial({ setVariable }));
            }
        }
        return visible;
    }

    private applyVariable(
        update: SetPlayerVariableMessage,
        { now, author, notifyOwner }: { now: number; author: boolean; notifyOwner: boolean },
    ): SetPlayerVariableMessage | undefined {
        const { name, value, scope, ttl } = update;
        const world = scope === SetPlayerVariableMessage_Scope.WORLD;
        const wasPublic = this.variables.getVariable(name)?.isPublic;
        const context = { author, now };
        // The local state changes synchronously. Only the author writes to Redis.
        const write = world
            ? this.variables.saveWorldVariable(name, value, update.public, ttl, update.persist, context)
            : this.variables.saveRoomVariable(name, value, update.public, ttl, update.persist, context);
        write.catch((error: unknown) => Sentry.captureException(error));

        const hidden = world && this.variables.overridesWorld(name);
        const current = this.variables.getVariable(name);
        const restored = !world && value === "" && current !== undefined;
        const effective =
            current && (hidden || restored)
                ? {
                      name,
                      value: current.value,
                      public: current.isPublic,
                      scope: hidden ? SetPlayerVariableMessage_Scope.ROOM : SetPlayerVariableMessage_Scope.WORLD,
                      persist: false,
                      ttl: undefined,
                  }
                : update;
        // Guest browsers resolve their own room overrides, including on the authoring tab.
        const sendToOwner = this.isLogged ? (notifyOwner && !hidden) || (author && (hidden || restored)) : !author;
        if (sendToOwner) {
            this.emitInBatch({
                message: {
                    $case: "playerDetailsUpdatedMessage",
                    playerDetailsUpdatedMessage: {
                        userId: this.id,
                        details: SetPlayerDetailsMessage.fromPartial({
                            setVariable: this.isLogged ? effective : update,
                        }),
                    },
                },
            });
        }

        if (hidden) return undefined;
        if (current?.isPublic) return effective;
        if (!wasPublic) return undefined;
        return { ...update, value: "", public: true, persist: false, ttl: undefined };
    }

    public customJsonReplacer(key: unknown, value: unknown): string | undefined {
        if (key === "positionNotifier") {
            return "positionNotifier";
        }
        if (key === "group") {
            const group = value as Group | undefined;
            return group ? `group ${group.getId()}` : "no group";
        }
        return undefined;
    }

    /**
     * Due to race conditions, it is possible that the first call to "write" is not a "roomJoinedMessage".
     * If this is the case, the message is lost on the front side. This method is putting back the messages
     * in the correct order. If the first message is not a "roomJoinedMessage", it is buffered until the
     * "roomJoinedMessage" message is received.
     */
    public write(chunk: NonNullable<ServerToClientMessage["message"]>, cb?: (...args: unknown[]) => void): boolean {
        if (this.isRoomJoinedMessage) {
            return this.socket.write(
                {
                    message: chunk,
                },
                cb,
            );
        }

        if (chunk.$case === "roomJoinedMessage") {
            this.isRoomJoinedMessage = true;

            this.socket.write(
                {
                    message: chunk,
                },
                cb,
            );

            this.pendingMessages.forEach((message) => {
                this.socket.write(
                    {
                        message,
                    },
                    cb,
                );
            });

            this.pendingMessages = [];
            return true;
        }

        this.pendingMessages.push(chunk);
        return true;
    }
}
