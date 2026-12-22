import { derived, get, readable, writable, type Readable, type Unsubscriber } from "svelte/store";
import { AvailabilityStatus, AskPositionMessage_AskType } from "@workadventure/messages";
import { availabilityStatusStore, requestedStatusStore } from "../../../Stores/MediaStore";
import { resetAllStatusStoreExcept } from "../../../Rules/StatusRules/statusChangerFunctions";
import type { RequestedStatus } from "../../../Rules/StatusRules/statusRules";
import { isInActiveConversationStore } from "../../../Stores/StreamableCollectionStore";
import { idleStore } from "../../../Stores/IdleStore";
import { requestedScreenSharingState } from "../../../Stores/ScreenSharingStore";
import { gameSceneIsLoadedStore, gameSceneStore } from "../../../Stores/GameSceneStore";
import { meetingInvitationRequestStore } from "../../../Stores/MeetingInvitationStore";
import { calendarEventsStore, isActivatedStore as isCalendarActivatedStore } from "../../../Stores/CalendarStore";
import { isActivatedStore as isTodoListActivatedStore, todoListsStore } from "../../../Stores/TodoListStore";
import { playersStore } from "../../../Stores/PlayersStore";
import { currentPlayerWokaStore } from "../../../Stores/CurrentPlayerWokaStore";
import { chatVisibilityStore, isMatrixChatEnabledStore } from "../../../Stores/ChatStore";
import { selectedRoomStore } from "../../../Chat/Stores/SelectRoomStore";
import { gameManager } from "../../../Phaser/Game/GameManager";
import { startBackgroundBootPump } from "../../../Phaser/Services/BackgroundBootPump";
import { isInsidePersonalAreaStore, personalAreaDataStore } from "../../../Stores/PersonalDeskStore";
import { CharacterLayerManager } from "../../../Phaser/Entity/CharacterLayerManager";
import type { PlayerInterface } from "../../../Phaser/Game/PlayerInterface";
import {
    hasChatRoomNotificationControl,
    type ChatConnectionInterface,
    type ChatMessage,
    type ChatRoom,
} from "../../../Chat/Connection/ChatConnection";
import { mentionsToPlainText } from "../../../Chat/Mentions";
import { decodeHtmlEntities } from "../../../Chat/decodeHtmlEntities";
import { buildMiniWindowAgenda, type MiniWindowAgenda } from "../../../Api/Desktop/MiniWindowAgenda";
import { LL } from "../../../../i18n/i18n-svelte";
import { createSceneRecordingMenuStateStore } from "../../ActionBar/MenuIcons/RecordingActions";
import type { RecordingMenuState } from "../../ActionBar/MenuIcons/RecordingMenuUtils";
import { getColorHexOfStatus, getStatusLabel } from "../../../Utils/AvailabilityStatus";
import { shouldPreviewMessage, type MiniWindowPreview } from "./miniWindowMessagePreview";

/** The availability statuses the user picks, as the mini window's status dots name them. */
export type MiniWindowStatus = "online" | "busy" | "back_in_a_moment" | "do_not_disturb";

export type MiniWindowUser = {
    id: string;
    name: string;
    /** A MiniWindowStatus, or "away". */
    status: string;
    isSelf: boolean;
    /** Data URL of the user's Woka; the row falls back to an initials disc. */
    woka?: string;
};

export type MiniWindowConversation = {
    id: string;
    name: string;
    kind: "nearby" | "direct" | "room";
    preview: string;
    lastActivityAt: number;
    unreadCount: number;
    highlightCount: number;
    woka?: string;
};

export type MiniWindowMedia = {
    screenSharing: boolean;
    inMeeting: boolean;
    status: MiniWindowStatus;
    /** The user's availability as the app names it ("Away", "In a meeting"...). */
    statusLabel: string;
    statusLocked: boolean;
};

export const NEARBY_CONVERSATION_ID = "nearby";

// WA locks the status in a meeting or a silent zone: the mini window's status menu grays out.
const STATUS_LOCKED_SET: ReadonlySet<AvailabilityStatus> = new Set([
    AvailabilityStatus.LISTENER,
    AvailabilityStatus.SPEAKER,
    AvailabilityStatus.JITSI,
    AvailabilityStatus.LIVEKIT,
    AvailabilityStatus.BBB,
    AvailabilityStatus.DENY_PROXIMITY_MEETING,
    AvailabilityStatus.SILENT,
]);

function requestedStatusKey(status: RequestedStatus | null): MiniWindowStatus {
    switch (status) {
        case AvailabilityStatus.BUSY:
            return "busy";
        case AvailabilityStatus.BACK_IN_A_MOMENT:
            return "back_in_a_moment";
        case AvailabilityStatus.DO_NOT_DISTURB:
            return "do_not_disturb";
        default:
            return "online";
    }
}

/** Any availability as a status dot: meeting and silent statuses read as busy, AWAY keeps its colour. */
function availabilityKey(status: AvailabilityStatus): string {
    switch (status) {
        case AvailabilityStatus.BUSY:
        case AvailabilityStatus.SILENT:
        case AvailabilityStatus.DENY_PROXIMITY_MEETING:
        case AvailabilityStatus.JITSI:
        case AvailabilityStatus.BBB:
        case AvailabilityStatus.LIVEKIT:
        case AvailabilityStatus.SPEAKER:
        case AvailabilityStatus.LISTENER:
            return "busy";
        case AvailabilityStatus.DO_NOT_DISTURB:
            return "do_not_disturb";
        case AvailabilityStatus.BACK_IN_A_MOMENT:
        case AvailabilityStatus.SOUND_BLOCKED:
            return "back_in_a_moment";
        case AvailabilityStatus.AWAY:
        case AvailabilityStatus.IDLE:
            return "away";
        default:
            return "online";
    }
}

/** A status dot's color: the app's own color for the status the dot stands for. */
export function statusDotColor(dot: string): string {
    const statuses: Record<string, AvailabilityStatus> = {
        busy: AvailabilityStatus.BUSY,
        back_in_a_moment: AvailabilityStatus.BACK_IN_A_MOMENT,
        do_not_disturb: AvailabilityStatus.DO_NOT_DISTURB,
        away: AvailabilityStatus.AWAY,
    };
    return getColorHexOfStatus(statuses[dot] ?? AvailabilityStatus.ONLINE);
}

export function setMiniWindowStatus(status: MiniWindowStatus): void {
    const requested: Record<MiniWindowStatus, RequestedStatus | null> = {
        online: null,
        busy: AvailabilityStatus.BUSY,
        back_in_a_moment: AvailabilityStatus.BACK_IN_A_MOMENT,
        do_not_disturb: AvailabilityStatus.DO_NOT_DISTURB,
    };
    resetAllStatusStoreExcept(requested[status]);
    // Picking a status, even from the mini window without coming back to WorkAdventure, ends idle.
    idleStore.set(false);
}

export const miniWindowMediaStore: Readable<MiniWindowMedia> = derived(
    [isInActiveConversationStore, requestedScreenSharingState, requestedStatusStore, availabilityStatusStore],
    ([$inMeeting, $share, $requested, $availability]) => ({
        screenSharing: Boolean($share),
        inMeeting: Boolean($inMeeting),
        status: requestedStatusKey($requested),
        statusLabel: getStatusLabel($availability),
        statusLocked: STATUS_LOCKED_SET.has($availability),
    }),
);

export const miniWindowAgendaStore: Readable<MiniWindowAgenda | undefined> = derived(
    [
        isCalendarActivatedStore,
        calendarEventsStore,
        isTodoListActivatedStore,
        todoListsStore,
        LL,
        // "In 12 minutes" and what is in progress go stale: recomputed twice a minute.
        readable(new Date(), (set) => {
            const interval = setInterval(() => set(new Date()), 30_000);
            return () => clearInterval(interval);
        }),
    ],
    ([$calendarOn, $events, $todoOn, $lists, $LL, $now]) =>
        buildMiniWindowAgenda({
            events: $calendarOn ? $events.values() : undefined,
            lists: $todoOn ? $lists.values() : undefined,
            now: $now,
            labels: {
                inProgress: $LL.desktop.miniWindow.inProgress(),
                until: (time) => $LL.desktop.miniWindow.until({ time }),
            },
        }),
);

/** Woka avatars, by character-texture signature (many players share one); generating one renders a snapshot. */
const wokaCache = writable(new Map<string, string>());
const wokaInFlight = new Set<string>();

function wokaSignature(textures: PlayerInterface["characterTextures"]): string {
    return textures.map((texture) => texture.id).join("|");
}

function ensureWoka(signature: string, textures: PlayerInterface["characterTextures"]): void {
    if (!signature || textures.length === 0 || get(wokaCache).has(signature) || wokaInFlight.has(signature)) return;
    if (!get(gameSceneIsLoadedStore)) return;
    wokaInFlight.add(signature);
    // wokaBase64 only reads {id, url} from each texture.
    CharacterLayerManager.wokaBase64(textures as unknown as Parameters<typeof CharacterLayerManager.wokaBase64>[0])
        .then((dataUrl) => wokaCache.update((cache) => new Map(cache).set(signature, dataUrl)))
        .catch(() => {
            /* the initials disc stays */
        })
        .finally(() => wokaInFlight.delete(signature));
}

/** The people of the world, the user first. */
export const miniWindowUsersStore: Readable<MiniWindowUser[]> = derived(
    [playersStore, availabilityStatusStore, currentPlayerWokaStore, wokaCache],
    ([$players, $availability, $selfWoka, $wokas]) => {
        const self: MiniWindowUser = {
            id: "self",
            name: gameManager.getPlayerName() || "",
            status: availabilityKey($availability),
            isSelf: true,
            woka: $selfWoka,
        };
        const others = [...$players.values()].map((player): MiniWindowUser => {
            const signature = wokaSignature(player.characterTextures);
            ensureWoka(signature, player.characterTextures);
            return {
                id: String(player.userId),
                name: player.name,
                status: availabilityKey(player.availabilityStatus),
                isSelf: false,
                woka: $wokas.get(signature),
            };
        });
        return [self, ...others];
    },
);

function playerOf(userId: string): PlayerInterface | undefined {
    return get(playersStore).get(Number(userId));
}

/** Walk to someone, like the app's user list "Go to". */
export function locateUser(userId: string): void {
    const player = playerOf(userId);
    if (!player) return;
    const scene = gameManager.getCurrentGameScene();
    scene.connection?.emitAskPosition(player.userUuid, scene.roomUrl, AskPositionMessage_AskType.MOVE, player.userId);
}

/** The recordings around the user, as the app's recording button knows them; follows the user from map to map. */
export const miniWindowRecordingStore: Readable<RecordingMenuState | undefined> = derived(
    gameSceneStore,
    ($scene, set) => {
        if (!$scene) {
            set(undefined);
            return;
        }
        return createSceneRecordingMenuStateStore($scene).subscribe(set);
    },
    undefined as RecordingMenuState | undefined,
);

/** Where the user's personal desk is: none claimed, the user is at it, or elsewhere. */
export const miniWindowDeskStore: Readable<"none" | "here" | "away"> = derived(
    [personalAreaDataStore, isInsidePersonalAreaStore],
    ([desk, inside]) => (desk === null ? "none" : inside ? "here" : "away"),
);

/** Walk to the personal desk, like the map menu's "Go to my desk": resolves when the player gets there. */
export async function walkToMyDesk(): Promise<void> {
    const scene = gameManager.getCurrentGameScene();
    // The world window is usually hidden behind the mini window, and a hidden window gets no frames: without a
    // clock of its own, the player would only set off once the user comes back to it.
    let arrived = false;
    const stopPump = startBackgroundBootPump(scene.game, () => arrived);
    try {
        await scene.walkToPersonalDesk();
    } finally {
        arrived = true;
        stopPump();
    }
}

/** Invite someone to a meeting, like the app's user list (antispam rules in InviteManager). */
export function inviteUser(userId: string): void {
    const player = playerOf(userId);
    if (!player) return;
    const scene = gameManager.getCurrentGameScene();
    if (scene.inviteManager?.requestMeetingInvitation(player.userUuid, player.userId)) {
        scene.playSound("meeting-in", 0.15);
    }
}

export function respondToInvitation(accept: boolean): void {
    const request = get(meetingInvitationRequestStore);
    if (!request) return;
    const payload = {
        senderUserUuid: request.senderUserUuid ?? "",
        senderPlayUri: request.senderPlayUri ?? "",
        senderName: request.senderName ?? "",
        senderUserId: request.senderUserId ?? 0,
    };
    const inviteManager = gameManager.getCurrentGameScene().inviteManager;
    if (accept) inviteManager?.handleAccept(payload);
    else inviteManager?.handleDecline(payload);
    meetingInvitationRequestStore.set(null);
}

function sortConversations(list: MiniWindowConversation[]): MiniWindowConversation[] {
    return [...list].sort((a, b) => {
        const aUnread = a.unreadCount > 0 || a.highlightCount > 0 ? 1 : 0;
        const bUnread = b.unreadCount > 0 || b.highlightCount > 0 ? 1 : 0;
        return bUnread - aUnread || b.lastActivityAt - a.lastActivityAt;
    });
}

function lastMessage(messages: readonly ChatMessage[]): { preview: string; at: number } {
    const last = messages[messages.length - 1];
    return {
        preview: last ? (get(last.content).body ?? "") : "",
        at: last?.date instanceof Date ? last.date.getTime() : 0,
    };
}

/**
 * The chat of the mini window: the bubble's proximity chat and the Matrix conversations, and the one that
 * is open. Made when the mini window opens, destroyed when it closes (every subscription goes with it).
 */
export function createMiniWindowChat(isLooking: () => boolean = () => true) {
    const unsubscribers: Unsubscriber[] = [];
    let connection: ChatConnectionInterface | undefined;
    let disposed = false;
    let connectionGeneration = 0;

    const matrixConversations = writable<MiniWindowConversation[]>([]);
    const nearby = writable<MiniWindowConversation | null>(null);
    const status = writable<"connecting" | "online" | "unavailable">("connecting");
    const selectedId = writable<string | null>(null);
    const selected = writable<{ id: string; name: string; room: ChatRoom } | null>(null);
    // The conversation on screen in the mini window: its messages are read as they come.
    const visibleId = writable<string | null>(null);
    // The last message that arrived, and how many came after it while it showed.
    const preview = writable<(MiniWindowPreview & { more: number }) | null>(null);
    const openedAt = Date.now();
    // Every message acted on: a deleted last message brings back an older one, not news.
    const seenMessageIds = new Set<string>();

    /** Called with a conversation's last message each time its messages change: acts once per new message. */
    const onLastMessage = (
        conversation: Pick<MiniWindowPreview, "conversationId" | "kind" | "conversationName">,
        message: ChatMessage | undefined,
        muted: boolean,
    ): void => {
        const id = conversation.conversationId;
        if (!message || seenMessageIds.has(message.id)) return;
        seenMessageIds.add(message.id);
        // The bubble's "X joined" / "X left" lines are not messages.
        if (!message.sender || message.type === "incoming" || message.type === "outcoming") return;
        const content = get(message.content);
        const mentionsMe = content.mentionsMe === true;
        const visible = get(visibleId) === id;
        const sentAt = message.date instanceof Date ? message.date.getTime() : 0;
        // Read as it comes only while the user is in the mini window: it may stay open while they are away.
        if (visible && isLooking()) conversationRoom(id)?.setTimelineAsRead();
        const show = shouldPreviewMessage({
            mine: message.isMyMessage,
            sentAt,
            since: openedAt,
            visible,
            muted,
            mentionsMe,
            doNotDisturb: get(requestedStatusStore) === AvailabilityStatus.DO_NOT_DISTURB,
        });
        if (!show) return;
        const current = get(preview);
        preview.set({
            ...conversation,
            senderName: message.sender?.username ?? "",
            body: decodeHtmlEntities(mentionsToPlainText(content.body ?? "")),
            mentionsMe,
            more: current ? current.more + 1 : 0,
        });
    };
    const mutedStore = (room: ChatRoom) =>
        hasChatRoomNotificationControl(room) ? room.areNotificationsMuted : readable(false);

    const roomOf = (id: string): ChatRoom | undefined => {
        try {
            return connection?.getRoomByID(id);
        } catch {
            return undefined;
        }
    };
    const nearbyRoom = () => {
        try {
            return gameManager.getCurrentGameScene().proximityChatRoomManager.resolveTargetRoom();
        } catch {
            return undefined;
        }
    };

    const conversationRoom = (id: string): ChatRoom | undefined =>
        id === NEARBY_CONVERSATION_ID ? nearbyRoom() : roomOf(id);

    let selectedUnsubscribe: Unsubscriber | undefined;
    const streamSelected = () => {
        selectedUnsubscribe?.();
        selectedUnsubscribe = undefined;
        const id = get(selectedId);
        const room = id === null ? undefined : conversationRoom(id);
        if (!id || !room) {
            selected.set(null);
            return;
        }
        selectedUnsubscribe = room.name.subscribe((name) => {
            selected.set({ id, name: id === NEARBY_CONVERSATION_ID ? get(LL).chat.proximity() : name, room });
        });
    };
    unsubscribers.push(() => selectedUnsubscribe?.());

    // The Matrix chat connection is built during the scene load, once chat is enabled.
    let roomsUnsubscribe: Unsubscriber | undefined;
    unsubscribers.push(() => roomsUnsubscribe?.());
    unsubscribers.push(
        isMatrixChatEnabledStore.subscribe((enabled) => {
            const generation = ++connectionGeneration;
            roomsUnsubscribe?.();
            roomsUnsubscribe = undefined;
            connection = undefined;
            if (!enabled) {
                matrixConversations.set([]);
                status.set("unavailable");
                if (get(selectedId) !== NEARBY_CONVERSATION_ID) selected.set(null);
                return;
            }
            gameManager
                .getChatConnection()
                .then((chatConnection) => {
                    if (disposed || generation !== connectionGeneration) return;
                    connection = chatConnection;
                    roomsUnsubscribe?.();
                    const statusUnsubscribe = chatConnection.connectionStatus.subscribe((connectionStatus) =>
                        status.set(
                            connectionStatus === "ONLINE"
                                ? "online"
                                : connectionStatus === "CONNECTING"
                                  ? "connecting"
                                  : "unavailable",
                        ),
                    );
                    const listUnsubscribe = derived(
                        [chatConnection.directRooms, chatConnection.rooms],
                        ([$direct, $rooms], set) => {
                            const entries = [
                                ...$direct.map((room) => ({ room, kind: "direct" as const })),
                                ...$rooms.map((room) => ({ room, kind: "room" as const })),
                            ];
                            const emit = () =>
                                set(
                                    entries.map(({ room, kind }): MiniWindowConversation => {
                                        const messages = get(room.messages);
                                        onLastMessage(
                                            { conversationId: room.id, kind, conversationName: get(room.name) },
                                            messages[messages.length - 1],
                                            get(mutedStore(room)),
                                        );
                                        const last = lastMessage(messages);
                                        return {
                                            id: room.id,
                                            name: get(room.name),
                                            kind,
                                            preview: last.preview,
                                            lastActivityAt: Math.max(room.lastMessageTimestamp || 0, last.at),
                                            unreadCount: get(room.unreadNotificationCount) || 0,
                                            highlightCount: room.unreadHighlightCount
                                                ? get(room.unreadHighlightCount) || 0
                                                : 0,
                                        };
                                    }),
                                );
                            const roomUnsubscribers = entries.flatMap(({ room }) => [
                                room.unreadNotificationCount.subscribe(emit),
                                room.messages.subscribe(emit),
                                ...(room.unreadHighlightCount ? [room.unreadHighlightCount.subscribe(emit)] : []),
                            ]);
                            emit();
                            return () => roomUnsubscribers.forEach((unsubscribe) => unsubscribe());
                        },
                        [] as MiniWindowConversation[],
                    ).subscribe((list) => matrixConversations.set(list));
                    roomsUnsubscribe = () => {
                        statusUnsubscribe();
                        listUnsubscribe();
                    };
                    // A conversation may have been opened before the connection was there.
                    if (get(selectedId) !== null && get(selectedId) !== NEARBY_CONVERSATION_ID) streamSelected();
                })
                .catch(() => {
                    if (!disposed && generation === connectionGeneration) status.set("unavailable");
                });
        }),
    );

    // The bubble's proximity chat: per scene, so followed again on every scene load.
    let proximityUnsubscribe: Unsubscriber | undefined;
    unsubscribers.push(() => proximityUnsubscribe?.());
    unsubscribers.push(
        gameSceneIsLoadedStore.subscribe((loaded) => {
            proximityUnsubscribe?.();
            proximityUnsubscribe = undefined;
            nearby.set(null);
            if (!loaded) return;
            let messagesUnsubscribe: Unsubscriber | undefined;
            let roomUnsubscribe: Unsubscriber | undefined;
            let stopped = false;
            proximityUnsubscribe = () => {
                stopped = true;
                messagesUnsubscribe?.();
                roomUnsubscribe?.();
            };
            // The proximity chat is set up a little after the scene loads.
            gameManager
                .getCurrentGameScene()
                .proximityChatRoomManagerReady.then((manager) => {
                    if (stopped) return;
                    roomUnsubscribe = manager.activeRoomStore.subscribe((room) => {
                        messagesUnsubscribe?.();
                        messagesUnsubscribe = undefined;
                        if (!room) {
                            nearby.set(null);
                        } else {
                            // The room's own counters, the ones the main window's chat shows.
                            const emit = () => {
                                const messages = get(room.messages);
                                const unreadCount = get(room.unreadNotificationCount);
                                // The room counts a message after pushing it: read it here, once counted.
                                if (unreadCount > 0 && get(visibleId) === NEARBY_CONVERSATION_ID && isLooking()) {
                                    room.setTimelineAsRead();
                                    return;
                                }
                                const last = lastMessage(messages);
                                onLastMessage(
                                    {
                                        conversationId: NEARBY_CONVERSATION_ID,
                                        kind: "nearby",
                                        conversationName: get(LL).chat.proximity(),
                                    },
                                    messages[messages.length - 1],
                                    get(room.areNotificationsMuted),
                                );
                                nearby.set({
                                    id: NEARBY_CONVERSATION_ID,
                                    name: get(LL).chat.proximity(),
                                    kind: "nearby",
                                    preview: last.preview,
                                    lastActivityAt: last.at,
                                    unreadCount,
                                    // The room flags a mention without counting them: show its count as a mention, as the main window does.
                                    highlightCount: get(room.hasUnreadMentions) ? unreadCount : 0,
                                    woka: get(currentPlayerWokaStore),
                                });
                            };
                            const roomUnsubscribers = [
                                room.messages.subscribe(emit),
                                room.unreadNotificationCount.subscribe(emit),
                                room.hasUnreadMentions.subscribe(emit),
                            ];
                            messagesUnsubscribe = () => roomUnsubscribers.forEach((unsubscribe) => unsubscribe());
                        }
                        if (get(selectedId) === NEARBY_CONVERSATION_ID) streamSelected();
                    });
                })
                .catch(() => {
                    /* no bubble chat */
                });
        }),
    );

    const conversations = derived([nearby, matrixConversations], ([$nearby, $matrix]) =>
        sortConversations([...($nearby ? [$nearby] : []), ...$matrix]),
    );

    return {
        conversations,
        status: { subscribe: status.subscribe } as Readable<"connecting" | "online" | "unavailable">,
        preview: { subscribe: preview.subscribe } as Readable<(MiniWindowPreview & { more: number }) | null>,
        dismissPreview() {
            preview.set(null);
        },
        /** The conversation on screen in the mini window, or null: it is read as messages arrive. */
        setVisible(id: string | null) {
            visibleId.set(id);
            if (id === null) return;
            if (get(preview)?.conversationId === id) preview.set(null);
            conversationRoom(id)?.setTimelineAsRead();
        },
        selected: { subscribe: selected.subscribe } as Readable<{
            id: string;
            name: string;
            room: ChatRoom;
        } | null>,
        /** Open a conversation, marking it read: the user chose it. */
        open(id: string) {
            selectedId.set(id);
            conversationRoom(id)?.setTimelineAsRead();
            streamSelected();
        },
        /** Existing DM only: the compact surface never creates rooms. */
        async openDirect(userId: string): Promise<string | undefined> {
            const chatId = playerOf(userId)?.chatID;
            if (!chatId || !connection) return undefined;
            const currentConnection = connection;
            const room = await currentConnection.getDirectRoomFor(chatId);
            if (disposed || currentConnection !== connection) return undefined;
            if (room) this.open(room.id);
            return room?.id;
        },
        openMeeting(): string | undefined {
            if (!get(nearby)) return undefined;
            this.open(NEARBY_CONVERSATION_ID);
            return NEARBY_CONVERSATION_ID;
        },
        /** Show a conversation in the app's own chat. */
        openInApp(id: string) {
            const room = id === NEARBY_CONVERSATION_ID ? nearbyRoom() : roomOf(id);
            if (!room) return;
            selectedRoomStore.set(room);
            chatVisibilityStore.set(true);
        },
        destroy() {
            disposed = true;
            connectionGeneration++;
            unsubscribers.forEach((unsubscribe) => unsubscribe());
        },
    };
}
