<script lang="ts">
    import { onDestroy, onMount, tick, untrack } from "svelte";
    import { derived, get, readable } from "svelte/store";
    import { defaultColor } from "@workadventure/shared-utils";
    import { getChatInteraction } from "../../ChatInteractionContext";
    import { gameManager } from "../../../Phaser/Game/GameManager";
    import { onboarding } from "../../../Onboarding/OnboardingAnchors";
    import {
        hasChatRoomModeration,
        stillNoisy,
        hasProximityChatSidePanel,
        type ChatConversation,
        type ChatMessage,
        type ChatRoom,
        type ChatThreadSummary,
        type ChatTimelineItem,
    } from "../../Connection/ChatConnection";
    import getCloseImg from "../../images/get-close.png";
    import { shouldRestoreChatStateStore } from "../../Stores/ChatStore";
    import { selectedRoomStore } from "../../Stores/SelectRoomStore";
    import { hideActionBarStoreBecauseOfChatBar } from "../../ChatSidebarWidthStore";
    import {
        roomSidePanelStore,
        type RoomSidePanelSection,
        type RoomTimelineFocusRequest,
    } from "../../Stores/RoomSidePanelStore";
    import { getMatrixSecurity } from "../../Connection/Matrix/getMatrixSecurity";
    import { localUserStore } from "../../../Connection/LocalUserStore";
    import { ProximityChatRoom } from "../../Connection/Proximity/ProximityChatRoom";
    import LL from "../../../../i18n/i18n-svelte";
    import { createUnreadElsewhereStore, getUnreadConversationsElsewhere } from "../../Stores/UnreadMessagesCountStore";
    import { showFloatingUi } from "../../../Utils/svelte-floatingui-show";
    import UnreadConversationsPopover from "../UnreadConversationsPopover.svelte";
    import UnreadCount from "../UnreadCount.svelte";
    import { hasPendingMentionElsewhere } from "../../Stores/ChatMessageBannerStore";
    import Button from "../../../Components/UI/Button.svelte";
    import Avatar from "../Avatar.svelte";
    import RefreshChat from "../RefreshChat.svelte";
    import ChatMessageBanner from "./ChatMessageBanner.svelte";
    import ConversationSubtitle from "./ConversationSubtitle.svelte";
    import Message from "./Message.svelte";
    import MessageInputBar from "./MessageInputBar.svelte";
    import MessageSystem from "./MessageSystem.svelte";
    import PollCard from "./PollCard.svelte";
    import QuestionCard from "./QuestionCard.svelte";
    import TypingUsers from "./TypingUsers.svelte";
    import EnteredZoneBanner from "./EnteredZoneBanner.svelte";
    import RoomTimelineLoading from "./RoomTimelineLoading.svelte";
    import { shouldReserveFloatingCloseButtonSpace, shouldShowBackToRoomList } from "./RoomTimelineHeaderLayout";
    import { countIncomingMessagesAfter, findFirstUnreadKey, isReadMarkerLoaded } from "./RoomTimelineNewMessages";
    import {
        IconArrowDown,
        IconChevronLeft,
        IconChevronRight,
        IconLoader,
        IconMailBox,
        IconInfoCircle,
    } from "@wa-icons";

    const { reply: selectedChatMessageToReply, timelineFocus: roomTimelineFocusStore, compact } = getChatInteraction();

    interface Props {
        room: ChatConversation;
        backAction?: () => void;
        backButtonTestId?: string;
        timelineTestId?: string;
        showRoomSidePanelToggle?: boolean;
        compactHeader?: boolean;
        /** True when the room list is displayed next to this timeline (two-column layout). */
        roomListVisible?: boolean;
    }

    let {
        room,
        backAction = undefined,
        backButtonTestId = "chatBackward",
        timelineTestId = "roomTimeline",
        showRoomSidePanelToggle = false,
        compactHeader = false,
        roomListVisible = false,
    }: Props = $props();

    const chatConnection = gameManager.chatConnection;
    const shouldRetrySendingEvents = chatConnection.shouldRetrySendingEvents;
    let myChatID = localUserStore.getChatId();

    // Time gap threshold for message grouping (5 minutes)
    const TIME_GAP_THRESHOLD = 5 * 60 * 1000;

    const AUTO_SCROLL_THRESHOLD_PX = 20;
    /** The jump button is 32 px tall and sits 12 px above the input: below this, it covers the header. */
    const JUMP_BUTTON_MIN_LIST_HEIGHT_PX = 48;
    /** Room left above the "New messages" line when a room opens on it. */
    const UNREAD_DIVIDER_TOP_MARGIN_PX = 8;
    /** No scroll event for this long means our own smooth animation has landed. */
    const PROGRAMMATIC_SCROLL_SETTLE_MS = 150;
    /** Release the anchor once the content has stopped resizing for this long. */
    const ANCHOR_IDLE_RELEASE_MS = 400;
    /** Absolute cap, so a pathological stream of resizes cannot hold the anchor forever. */
    const ANCHOR_MAX_HOLD_MS = 3000;
    /** Paginate while the topmost visible message is within this many items of the start. */
    const PAGINATION_TRIGGER_ITEM_INDEX = 10;

    type ProgrammaticScrollKind = "pin-bottom" | "resync";
    type ScrollAnchor = { element: HTMLLIElement; offset: number };

    let messageListRef: HTMLDivElement | undefined = $state();
    /** Sticky-bottom intent. Only real user scrolls and explicit pin/unpin calls write this. */
    let autoScroll = $state(true);
    let loadingMessagePromise: Promise<void> | undefined = $state();
    let shouldDisplayLoader = $state(false);
    let messageInputBarRef: MessageInputBar | undefined = $state();
    let lastTimelineFocusSequence = $state(0);
    let initialMessagesLoaded = $state(false);
    /** The room opened but its history did not come: the list is empty for that reason, not because the room is. */
    let historyLoadFailed = $state(false);
    /** Messages from others that arrived while the user was reading history (autoScroll off). */
    let newMessagesCount = $state(0);
    /** More than a screen above the bottom: worth offering a way back even with nothing new. */
    let farFromBottom = $state(false);
    /** Height of the visible list: the applications panel can squeeze it down to nothing. */
    let messageListHeight = $state(0);

    // Imperative, deliberately not $state: read and written from DOM handlers, never from the template.
    let scrollTimer: ReturnType<typeof setTimeout> | undefined;
    let programmaticScrollKind: ProgrammaticScrollKind | undefined;
    let programmaticScrollSettleTimer: ReturnType<typeof setTimeout> | undefined;
    let scrollAnchor: ScrollAnchor | undefined;
    let anchorIdleReleaseTimer: ReturnType<typeof setTimeout> | undefined;
    let anchorHardReleaseTimer: ReturnType<typeof setTimeout> | undefined;
    let lastSeenLastItemKey: string | undefined;
    let contentResizeObserver: ResizeObserver | undefined;
    const observedItems = new WeakSet<Element>();

    const gameScene = gameManager.getCurrentGameScene();
    const chatRoomsEnableInAdmin = gameScene.room.isChatEnabled;
    const direction = document.documentElement.getAttribute("dir") || "ltr";

    function isChatRoom(conversation: ChatConversation): conversation is ChatRoom {
        return conversation.conversationKind === "room";
    }

    const emptyThreadSummaries = readable<readonly ChatThreadSummary[]>([]);
    const emptyUnreadQuestionCount = readable(0);

    let unreadElsewhereButton: HTMLButtonElement | undefined = $state();
    let closeUnreadConversations: (() => void) | undefined = $state();

    function hideUnreadConversations(): void {
        const close = closeUnreadConversations;
        closeUnreadConversations = undefined;
        close?.();
    }

    function toggleUnreadConversations(): void {
        if (closeUnreadConversations !== undefined) {
            hideUnreadConversations();
            return;
        }
        if (!unreadElsewhereButton) {
            return;
        }
        closeUnreadConversations = showFloatingUi(
            unreadElsewhereButton,
            UnreadConversationsPopover,
            {
                conversations: getUnreadConversationsElsewhere(
                    chatConnection,
                    get(gameScene.proximityChatRoomManager.roomsStore),
                    room,
                ),
                onSelect: hideUnreadConversations,
            },
            { placement: direction === "rtl" ? "bottom-end" : "bottom-start" },
            6,
            false,
            true,
            () => {
                closeUnreadConversations = undefined;
            },
        );
    }

    // The popup lives at the app root: it must not outlive this timeline (room switch, chat closed)…
    onDestroy(hideUnreadConversations);

    let unreadElsewhereStore = $derived(
        createUnreadElsewhereStore(gameScene.proximityChatRoomManager.roomsStore, room),
    );
    // …nor the count it was opened from.
    $effect(() => {
        if ($unreadElsewhereStore === 0) {
            untrack(hideUnreadConversations);
        }
    });
    let roomSidePanelToggleIsOpen = $derived($roomSidePanelStore.isOpen ?? false);
    // A group discussion that nobody else has joined yet, and that the user can invite to: a tip suggests inviting.
    let inviteWorthyStore = $derived(
        hasChatRoomModeration(room) && room.joinedMemberCount && !room.id.startsWith("proximity:")
            ? derived(
                  [room.type, room.joinedMemberCount, room.hasPermissionTo("invite")],
                  ([type, members, canInvite]) => type === "multiple" && members <= 2 && canInvite,
              )
            : readable(false),
    );
    let noisyStore = $derived(stillNoisy(room));
    let roomName = $derived(room?.name);
    let roomTypeStore = $derived(room.type);
    let avatarColorStore = $derived(room.avatarFallbackColor);
    let typingMembers = $derived(room.typingMembers);
    let timelineItems = $derived(room.timelineItems);
    let initializationState = $derived(room.initializationState);
    let initializationError = $derived(room.initializationError);
    // threads exist only on ChatRoom, not when this timeline shows a thread (ThreadPanel).
    let threadsStore = $derived(isChatRoom(room) ? room.threads : undefined);
    let threadSummariesStore = $derived(threadsStore ?? emptyThreadSummaries);
    let unreadThreadCount = $derived($threadSummariesStore.filter((thread) => thread.hasUnreadMessages).length);
    let proximitySidePanelRoom = $derived(hasProximityChatSidePanel(room) ? room : undefined);
    let unreadQuestionCountStore = $derived(proximitySidePanelRoom?.unreadQuestionCount ?? emptyUnreadQuestionCount);
    let unreadSidePanelCount = $derived(unreadThreadCount + $unreadQuestionCountStore);
    /** Side panel sections promoted to text buttons when the header is wide enough. */
    let headerSections = $derived<{ section: RoomSidePanelSection; label: string }[]>(
        proximitySidePanelRoom
            ? [
                  { section: "participants", label: $LL.chat.roomPanel.sections.participants() },
                  { section: "polls", label: $LL.chat.roomPanel.sections.polls() },
                  { section: "questions", label: $LL.chat.question.title() },
              ]
            : [
                  { section: "participants", label: $LL.chat.roomPanel.sections.participants() },
                  { section: "threads", label: $LL.chat.roomPanel.sections.threads() },
                  { section: "polls", label: $LL.chat.roomPanel.sections.polls() },
              ],
    );
    let showBackButton = $derived(
        shouldShowBackToRoomList(roomListVisible, room.conversationKind === "thread", backAction !== undefined),
    );
    let shouldReserveHeaderEndSpace = $derived(
        shouldReserveFloatingCloseButtonSpace(
            $hideActionBarStoreBecauseOfChatBar,
            showRoomSidePanelToggle,
            roomSidePanelToggleIsOpen,
        ),
    );
    $effect(() => {
        if (initialMessagesLoaded && $roomTimelineFocusStore) {
            focusTimelineEvent($roomTimelineFocusStore).catch((error) => console.error(error));
        }
    });

    type RenderItem =
        | { kind: "separator"; key: string; label: string }
        | { kind: "item"; key: string; timelineItem: ChatTimelineItem; showHeader: boolean; showTime: boolean };

    function isValidDate(d: Date) {
        return d instanceof Date && !Number.isNaN(d.getTime());
    }

    function getTimelineItemDate(timelineItem: ChatTimelineItem): Date | undefined {
        if (timelineItem?.date && isValidDate(timelineItem.date)) {
            return timelineItem.date;
        }
        return undefined;
    }

    function isSameLocalDay(a: Date, b: Date): boolean {
        return a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
    }

    function dayLabel(d: Date): string {
        const today = new Date();
        // eslint-disable-next-line svelte/prefer-svelte-reactivity
        const yesterday = new Date();
        yesterday.setDate(today.getDate() - 1);

        const labels = get(LL);
        if (isSameLocalDay(d, today)) return labels.chat.timeLine.today();
        if (isSameLocalDay(d, yesterday)) return labels.chat.timeLine.yesterday();

        return new Intl.DateTimeFormat(undefined, {
            weekday: "short",
            day: "numeric",
            month: "short",
        }).format(d);
    }

    function dayKey(d: Date): string {
        const y = d.getFullYear();
        const m = String(d.getMonth() + 1).padStart(2, "0");
        const dd = String(d.getDate()).padStart(2, "0");
        return `${y}-${m}-${dd}`;
    }

    let renderItems = $derived.by(() => {
        const out: RenderItem[] = [];
        let lastDayKey: string | null = null;
        let previousMessage: ChatMessage | undefined = undefined;
        const currentTimelineItems = $timelineItems ?? [];

        for (const timelineItem of currentTimelineItems) {
            const d = getTimelineItemDate(timelineItem);
            let insertedSeparator = false;

            if (d && isValidDate(d)) {
                const k = dayKey(d);
                if (k !== lastDayKey) {
                    out.push({
                        kind: "separator",
                        key: `sep-${k}`,
                        label: dayLabel(d),
                    });
                    lastDayKey = k;
                    insertedSeparator = true;
                }
            }

            if (insertedSeparator) {
                previousMessage = undefined;
            }

            const currentMessage = timelineItem.kind === "message" ? timelineItem.message : undefined;
            const previousMessageUserId = previousMessage?.sender?.spaceUserId ?? previousMessage?.sender?.chatId;
            const currentMessageUserId = currentMessage?.sender?.spaceUserId ?? currentMessage?.sender?.chatId;
            const timeDiff =
                currentMessage?.date && previousMessage?.date
                    ? currentMessage.date.getTime() - previousMessage.date.getTime()
                    : Infinity;
            const isRepeatedSender =
                !!currentMessage &&
                !!previousMessageUserId &&
                previousMessageUserId === currentMessageUserId &&
                timeDiff < TIME_GAP_THRESHOLD;

            out.push({
                kind: "item",
                key: `${timelineItem.kind}-${timelineItem.id}`,
                timelineItem,
                showHeader: !isRepeatedSender,
                showTime: true,
            });
            previousMessage = currentMessage;
        }

        // A run of messages from one sender shows its time once, on its last message.
        out.forEach((item, index) => {
            const next = out[index + 1];
            if (item.kind === "item" && next?.kind === "item" && !next.showHeader) {
                item.showTime = false;
            }
        });

        return out;
    });

    const MAX_INITIAL_FILL_ROUNDS = 5;
    /**
     * Extra pages fetched on open to reach the read marker. Bounded because each one is a sequential
     * round trip: past it the room opens at the bottom, as before.
     */
    const MAX_READ_MARKER_ROUNDS = 3;

    // Snapshot on open: setTimelineAsRead() moves the marker to the end as soon as the room is ready,
    // and the line must stay where the user stopped reading for as long as the room stays open.
    const readMarker = untrack(() => room.getReadMarker?.());
    let firstUnreadKey = $derived(readMarker ? findFirstUnreadKey(renderItems, readMarker, myChatID) : undefined);

    onMount(() => {
        // Catches every height change: async markdown, lazy-loaded highlight.js, images, edits.
        // Runs after layout and before paint, so repositioning here is invisible.
        contentResizeObserver = new ResizeObserver(() => {
            if (!initialMessagesLoaded) return;
            if (scrollAnchor !== undefined) {
                restoreScrollAnchor();
                return;
            }
            if (autoScroll) scrollToMessageListBottom();
        });
        syncContentResizeObservations();

        initMessages()
            .catch((error) => console.error(error))
            .finally(() => focusPendingTimelineRequestOrScrollToBottom().catch((error) => console.error(error)));

        return () => contentResizeObserver?.disconnect();
    });

    /**
     * Observes each <li>, not the <ul>: the list is capped by `max-h-full`, so its own box never
     * grows with the content and a ResizeObserver on it would never fire. Items are observed once
     * each — the initial callback on a newly observed item is what repositions after a prepend.
     */
    function syncContentResizeObservations() {
        if (!contentResizeObserver || !messageListRef) return;
        // The list's own box too: when something above the input opens (applications, attachments),
        // the list shrinks without any message changing, and a pinned list must stay pinned.
        if (!observedItems.has(messageListRef)) {
            observedItems.add(messageListRef);
            contentResizeObserver.observe(messageListRef);
        }
        for (const item of messageListRef.querySelectorAll<HTMLLIElement>("li[data-event-id]")) {
            if (observedItems.has(item)) continue;
            observedItems.add(item);
            contentResizeObserver.observe(item);
        }
    }

    onDestroy(() => {
        clearTimeout(scrollTimer);
        clearTimeout(programmaticScrollSettleTimer);
        clearTimeout(anchorIdleReleaseTimer);
        clearTimeout(anchorHardReleaseTimer);
    });

    /** Fills the viewport on open, one page at a time. Rounds are inherently sequential. */
    async function fillViewport(remainingRounds: number) {
        await room.loadMorePreviousMessages();
        // isViewportNotFilled() reads the DOM: without this it measures the pre-insert list.
        await tick();

        if (remainingRounds > 1 && get(room.hasPreviousMessage) && isViewportNotFilled()) {
            await fillViewport(remainingRounds - 1);
        }
    }

    async function loadUntilReadMarker(remainingRounds: number) {
        if (!readMarker || remainingRounds === 0 || !get(room.hasPreviousMessage)) return;
        if (isReadMarkerLoaded(renderItems, readMarker)) return;
        await room.loadMorePreviousMessages();
        await tick();
        await loadUntilReadMarker(remainingRounds - 1);
    }

    async function initMessages() {
        if (!messageListRef) return;
        initialMessagesLoaded = false;
        historyLoadFailed = false;

        try {
            await room.ensureTimelineInitialized();
            if (get(room.isEncrypted) && get((await getMatrixSecurity()).isEncryptionRequiredAndNotSet)) {
                return;
            }

            await fillViewport(MAX_INITIAL_FILL_ROUNDS);
            await loadUntilReadMarker(MAX_READ_MARKER_ROUNDS);
        } catch (error) {
            console.error(`Failed to load messages: ${error}`);
            // A failed initialization has its own error state; this one covers the pages fetched after it.
            historyLoadFailed = get(room.initializationState) === "ready";
        } finally {
            // Must be set even on failure, otherwise the $roomTimelineFocusStore effect stays frozen.
            initialMessagesLoaded = true;
        }
    }

    // Reruns the whole open: initMessages() retries the initialization too, then fetches the first pages.
    function retryLoading() {
        initMessages()
            .catch((error) => console.error(error))
            .finally(() => focusPendingTimelineRequestOrScrollToBottom().catch((error) => console.error(error)));
    }

    function hasPendingTimelineFocusRequest(
        request: RoomTimelineFocusRequest | undefined,
    ): request is RoomTimelineFocusRequest {
        return request !== undefined && request.roomId === room.id && request.sequence > lastTimelineFocusSequence;
    }

    async function focusPendingTimelineRequestOrScrollToBottom() {
        const pendingFocusRequest = get(roomTimelineFocusStore);

        if (hasPendingTimelineFocusRequest(pendingFocusRequest)) {
            await focusTimelineEvent(pendingFocusRequest);
            return;
        }

        if (scrollToFirstUnread()) return;

        // Instant: a smooth scroll from top to bottom on a fresh room looks wrong, and it opens a
        // ~300ms window where handleScroll's debounce can paginate from scrollTop = 0.
        scrollToMessageListBottom("auto");
    }

    /** Opens on the "New messages" line when the unread messages do not fit on one screen. */
    function scrollToFirstUnread(): boolean {
        const divider = messageListRef?.querySelector<HTMLElement>("[data-testid='unreadMessagesDivider']");
        if (!messageListRef || !divider) return false;
        const dividerTop =
            divider.getBoundingClientRect().top - messageListRef.getBoundingClientRect().top + messageListRef.scrollTop;
        if (messageListRef.scrollHeight - dividerTop <= messageListRef.clientHeight) return false;

        // Explicit un-pin, as in focusTimelineEvent: the resize observer must not drag us to the bottom.
        autoScroll = false;
        releaseScrollAnchor();
        beginProgrammaticScroll("resync");
        messageListRef.scrollTop = dividerTop - UNREAD_DIVIDER_TOP_MARGIN_PX;
        return true;
    }

    // The read receipt clears the unread count and the "new messages" line: send one for what is on screen.
    // On opening, on every new message while the room stays open, and on coming back to a hidden tab.
    let pageVisible = $state(document.visibilityState === "visible");
    let lastRenderedKey = $derived(renderItems[renderItems.length - 1]?.key);

    let readReceipts = $derived(room.readReceipts);
    let roomType = $derived(room.type);
    // In a group, the readers' faces go under my last message only; the others keep their tick.
    let lastOwnMessageId = $derived.by(() => {
        for (let i = renderItems.length - 1; i >= 0; i--) {
            const item = renderItems[i];
            if (item.kind === "item" && item.timelineItem.kind === "message" && item.timelineItem.message.isMyMessage) {
                return item.timelineItem.message.id;
            }
        }
        return undefined;
    });
    $effect(() => {
        if ($initializationState === "ready" && pageVisible && lastRenderedKey !== undefined) {
            untrack(() => room.setTimelineAsRead());
        }
    });

    $effect(() => {
        const items = renderItems;
        const lastKey = items[items.length - 1]?.key;

        // Newly rendered messages must be observed before they finish resizing.
        syncContentResizeObservations();

        if (!initialMessagesLoaded) {
            // Seed the baseline; onMount owns the initial scroll (bottom, or a pending focus request).
            lastSeenLastItemKey = lastKey;
            return;
        }

        // False by construction during back-pagination: prepending does not change the last item.
        const previousLastKey = lastSeenLastItemKey;
        const isNewLastItem = lastKey !== undefined && lastKey !== previousLastKey;
        lastSeenLastItemKey = lastKey;

        if (isNewLastItem) {
            untrack(() => {
                if (!autoScroll) newMessagesCount += countIncomingMessagesAfter(items, previousLastKey, myChatID);
            });
        }

        const lastItem = items[items.length - 1];
        const lastMessage =
            lastItem?.kind === "item" && lastItem.timelineItem.kind === "message"
                ? lastItem.timelineItem.message
                : undefined;

        if (isNewLastItem && lastMessage?.sender?.chatId === myChatID) {
            // I just sent this: jump to it even if I was reading history.
            scrollToMessageListBottom();
            return;
        }
        // Older messages were prepended: hold position, never fall through to a bottom scroll.
        if (scrollAnchor !== undefined) {
            restoreScrollAnchor();
            return;
        }
        // untrack: scrollToMessageListBottom writes autoScroll, reading it reactively would re-enter.
        if (isNewLastItem && untrack(() => autoScroll)) {
            scrollToMessageListBottom();
        }
    });

    $effect(() => {
        if (autoScroll) newMessagesCount = 0;
    });

    function isAtBottom(): boolean {
        if (!messageListRef) return true;
        const distanceToBottom = messageListRef.scrollHeight - messageListRef.scrollTop - messageListRef.clientHeight;
        return distanceToBottom <= AUTO_SCROLL_THRESHOLD_PX;
    }

    /**
     * Programmatic scrolls emit `scroll` events just like user ones. Without this guard they would
     * clobber `autoScroll` mid-animation and trigger spurious backward pagination.
     */
    function beginProgrammaticScroll(kind: ProgrammaticScrollKind) {
        programmaticScrollKind = kind;
        armProgrammaticScrollSettle();
    }

    function armProgrammaticScrollSettle() {
        clearTimeout(programmaticScrollSettleTimer);
        programmaticScrollSettleTimer = setTimeout(() => {
            const kind = programmaticScrollKind;
            programmaticScrollKind = undefined;
            // "pin-bottom" deliberately does not resync: a smooth scroll freezes its target at call
            // time, so async markdown growing the list makes it land on the old bottom. Resyncing
            // would then read "not at bottom" and kill every later pin.
            if (kind === "resync") {
                autoScroll = isAtBottom();
            }
        }, PROGRAMMATIC_SCROLL_SETTLE_MS);
    }

    /** An explicit user gesture always wins over an in-flight programmatic animation. */
    function cancelProgrammaticScroll() {
        if (programmaticScrollKind === undefined) return;
        clearTimeout(programmaticScrollSettleTimer);
        programmaticScrollKind = undefined;
        autoScroll = isAtBottom();
    }

    function captureScrollAnchor() {
        if (!messageListRef) return;
        const containerTop = messageListRef.getBoundingClientRect().top;
        // Only real messages: day separators and loader/empty-state <li>s have no stable id and can
        // be inserted or removed by the prepend itself.
        const items = messageListRef.querySelectorAll<HTMLLIElement>("li[data-event-id]");
        for (const item of items) {
            const rect = item.getBoundingClientRect();
            if (rect.bottom > containerTop) {
                scrollAnchor = { element: item, offset: rect.top - containerTop };
                return;
            }
        }
        scrollAnchor = undefined;
    }

    function restoreScrollAnchor() {
        const anchor = scrollAnchor;
        if (!messageListRef || !anchor) return;
        if (!anchor.element.isConnected || !messageListRef.contains(anchor.element)) {
            // Anchor was unmounted (redaction, timeline rebuild). Releasing is the only safe move:
            // any fallback would be a guess, and a wrong guess is exactly the jump we are fixing.
            releaseScrollAnchor();
            return;
        }
        const containerTop = messageListRef.getBoundingClientRect().top;
        const delta = anchor.element.getBoundingClientRect().top - containerTop - anchor.offset;
        // Sub-pixel deltas are noise; writing scrollTop would emit a pointless scroll event.
        if (Math.abs(delta) < 1) return;
        beginProgrammaticScroll("resync");
        messageListRef.scrollTop += delta;
        armAnchorIdleRelease();
    }

    function releaseScrollAnchor() {
        scrollAnchor = undefined;
        clearTimeout(anchorIdleReleaseTimer);
        clearTimeout(anchorHardReleaseTimer);
    }

    function armAnchorIdleRelease() {
        clearTimeout(anchorIdleReleaseTimer);
        anchorIdleReleaseTimer = setTimeout(releaseScrollAnchor, ANCHOR_IDLE_RELEASE_MS);
    }

    function armAnchorHardRelease() {
        clearTimeout(anchorHardReleaseTimer);
        anchorHardReleaseTimer = setTimeout(releaseScrollAnchor, ANCHOR_MAX_HOLD_MS);
    }

    function scrollToMessageListBottom(behavior: ScrollBehavior = "smooth") {
        if (messageListRef == undefined) return;
        releaseScrollAnchor();
        autoScroll = true;
        beginProgrammaticScroll("pin-bottom");
        messageListRef.scroll({ top: messageListRef.scrollHeight, behavior });
    }

    function goBackAndClearSelectedChatMessage() {
        selectedChatMessageToReply.set(null);
        if (backAction) {
            backAction();
            if (!compact) shouldRestoreChatStateStore.set(false);
            return;
        }
        if (room.conversationKind === "thread" && room.parentRoom) {
            selectedRoomStore.set(room.parentRoom);
        } else {
            selectedRoomStore.set(undefined);
        }
        shouldRestoreChatStateStore.set(false);

        if (room instanceof ProximityChatRoom) {
            room.intentionallyClosed.set(true);
        }
    }

    function handleScroll() {
        if (messageListRef) {
            const { scrollHeight, scrollTop, clientHeight } = messageListRef;
            farFromBottom = scrollHeight - scrollTop - clientHeight > clientHeight;
        }
        if (programmaticScrollKind !== undefined) {
            // Keep extending the settle window while our own animation is still emitting events.
            armProgrammaticScrollSettle();
            return;
        }
        autoScroll = isAtBottom();
        // The user is driving: keep the anchor on where they are now, not where they were.
        if (scrollAnchor !== undefined) captureScrollAnchor();

        clearTimeout(scrollTimer);
        scrollTimer = setTimeout(loadMorePreviousMessages, 100);
    }

    function loadMorePreviousMessages() {
        if (loadingMessagePromise || !shouldLoadMoreMessages()) return;

        // Synchronous, before any await: the DOM here is exactly what the user is looking at.
        captureScrollAnchor();
        armAnchorHardRelease();

        if (messageListRef?.scrollTop === 0) {
            shouldDisplayLoader = true;
        }

        const pending = room
            .loadMorePreviousMessages()
            .then(() => tick())
            .then(() => restoreScrollAnchor());

        loadingMessagePromise = pending;
        pending
            .catch((error) => console.error(`Failed to load messages: ${error}`))
            .finally(() => {
                // The identity check keeps a stale round from clearing a newer one.
                if (loadingMessagePromise === pending) loadingMessagePromise = undefined;
                shouldDisplayLoader = false;
                armAnchorIdleRelease();
            });
    }

    function shouldLoadMoreMessages(): boolean {
        if (!messageListRef || !get(room.hasPreviousMessage)) return false;
        // Compare against the container, not the viewport: the chat header pushes messageListRef
        // below y=0, so `top >= 0` matches items already scrolled out the top.
        const containerTop = messageListRef.getBoundingClientRect().top;
        const items = Array.from(messageListRef.querySelectorAll<HTMLLIElement>("li[data-event-id]"));
        const firstVisibleIndex = items.findIndex((item) => item.getBoundingClientRect().top >= containerTop);

        return firstVisibleIndex !== -1 && firstVisibleIndex < PAGINATION_TRIGGER_ITEM_INDEX;
    }

    function isViewportNotFilled() {
        return messageListRef ? messageListRef.scrollHeight <= messageListRef.clientHeight : false;
    }

    function onDropFiles(event: DragEvent) {
        if (event.dataTransfer?.files && event.dataTransfer.files.length > 0) {
            messageInputBarRef?.handleFiles(event.dataTransfer.files);
        }
    }

    async function focusTimelineEvent(request: RoomTimelineFocusRequest) {
        if (!hasPendingTimelineFocusRequest(request)) {
            return;
        }

        await tick();

        let target = Array.from(messageListRef?.querySelectorAll<HTMLLIElement>("li[data-event-id]") ?? []).find(
            (element) => element.dataset.eventId === request.eventId,
        );

        if (!target) {
            const wasMadeVisible = (await room.ensureTimelineEventVisible?.(request.eventId)) ?? false;
            if (wasMadeVisible) {
                await tick();
                target = Array.from(messageListRef?.querySelectorAll<HTMLLIElement>("li[data-event-id]") ?? []).find(
                    (element) => element.dataset.eventId === request.eventId,
                );
            }
        }

        if (!target) {
            return;
        }

        lastTimelineFocusSequence = request.sequence;
        // Focusing an arbitrary event is an explicit un-pin: otherwise a ResizeObserver firing while
        // autoScroll is still true would drag us back to the bottom.
        autoScroll = false;
        releaseScrollAnchor();
        beginProgrammaticScroll("resync");
        target.scrollIntoView({ block: "center", behavior: "smooth" });
        target.classList.remove("highlight-message");
        // // Force the highlight animation to restart when the same poll is clicked again.
        // target.offsetWidth;
        target.classList.add("highlight-message");
    }
</script>

<svelte:document onvisibilitychange={() => (pageVisible = document.visibilityState === "visible")} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
    class="flex flex-col flex-auto min-h-0 h-full w-full max-w-full"
    data-testid={timelineTestId}
    ondragover={(event) => event.preventDefault()}
    ondrop={(event) => {
        event.preventDefault();
        event.stopPropagation();
        onDropFiles(event);
    }}
>
    {#if room !== undefined}
        {#if !compactHeader}
            <!-- A container, so the header can show more once the conversation itself is wide enough. -->
            <div class="@container flex flex-col gap-2">
                <div
                    class="p-2 flex items-center border border-solid border-x-0 border-b border-t-0 border-white/10 {shouldReserveHeaderEndSpace
                        ? 'pe-14'
                        : ''}"
                >
                    <!-- No arrow while the room list is beside the timeline: the title then sits on the left, by its avatar. -->
                    {#if (chatRoomsEnableInAdmin || (compact && backAction)) && showBackButton}
                        <!-- Lit up while other conversations have unread messages, so they are not missed from here. -->
                        <div class="relative shrink-0">
                            <button
                                class="back-roomlist p-3 hover:bg-white/10 rounded aspect-square w-12 h-12 !text-white {$unreadElsewhereStore >
                                0
                                    ? 'bg-white/10'
                                    : ''}"
                                data-testid={backButtonTestId}
                                aria-label={$unreadElsewhereStore > 0
                                    ? $hasPendingMentionElsewhere
                                        ? $LL.chat.a11y.backWithMentionElsewhere()
                                        : $LL.chat.a11y.backWithUnreadElsewhere({ count: $unreadElsewhereStore })
                                    : $LL.chat.roomPanel.back()}
                                onclick={goBackAndClearSelectedChatMessage}
                            >
                                {#if direction === "rtl"}
                                    <IconChevronRight font-size="20" />
                                {:else}
                                    <IconChevronLeft font-size="20" />
                                {/if}
                            </button>
                            {#if $unreadElsewhereStore > 0}
                                <!-- A target of its own: the arrow always goes back to the list, the count jumps to a conversation. -->
                                <button
                                    type="button"
                                    class="absolute top-0 end-0 rounded-full p-0.5"
                                    data-testid="unreadElsewhereButton"
                                    aria-label={$LL.chat.a11y.showUnreadConversations()}
                                    aria-haspopup="true"
                                    aria-expanded={closeUnreadConversations !== undefined}
                                    bind:this={unreadElsewhereButton}
                                    onclick={toggleUnreadConversations}
                                >
                                    <!-- "@" until the conversation that mentioned the user is opened. -->
                                    <UnreadCount
                                        count={$unreadElsewhereStore}
                                        size="sm"
                                        ariaLabel=""
                                        variant={$hasPendingMentionElsewhere ? "mention" : "default"}
                                        text={$hasPendingMentionElsewhere ? "@" : undefined}
                                    />
                                </button>
                            {/if}
                        </div>
                    {:else if !roomListVisible}
                        <div class="p-3 rounded aspect-square w-12 h-12 shrink-0"></div>
                    {/if}
                    {#if roomListVisible}
                        <span class="shrink-0 ps-2">
                            <Avatar
                                compact
                                pictureStore={room.pictureStore}
                                fallbackName={$roomName}
                                color={$roomTypeStore === "direct" ? ($avatarColorStore ?? defaultColor) : null}
                            />
                        </span>
                    {/if}
                    <div class="min-w-0 grow px-2 {roomListVisible ? 'text-start' : 'text-center'}">
                        <div class="text-sm font-bold truncate" data-testid="roomName">
                            {$roomName}
                        </div>
                        <ConversationSubtitle {room} centered={!roomListVisible} />
                    </div>

                    {#if roomListVisible && showRoomSidePanelToggle && !compact}
                        <div
                            class="hidden @min-[600px]:flex items-center gap-1 shrink-0"
                            data-testid="roomHeaderSections"
                        >
                            {#each headerSections as { section, label } (section)}
                                {@const isActive =
                                    roomSidePanelToggleIsOpen && $roomSidePanelStore.activeSection === section}
                                <button
                                    type="button"
                                    class="px-3 h-9 rounded text-sm font-bold whitespace-nowrap !text-white hover:bg-white/10 {isActive
                                        ? 'bg-white/10'
                                        : ''}"
                                    aria-pressed={isActive}
                                    onclick={() => roomSidePanelStore.setActiveSection(section)}
                                >
                                    {label}
                                </button>
                            {/each}
                        </div>
                    {/if}

                    {#if showRoomSidePanelToggle && !compact}
                        <button
                            type="button"
                            class="relative p-3 rounded aspect-square w-12 h-12 shrink-0 !text-white hover:bg-white/10 {roomSidePanelToggleIsOpen
                                ? 'bg-white/10'
                                : ''}"
                            data-testid="toggleRoomSidePanelButton"
                            {@attach $inviteWorthyStore && onboarding("chat.roomPanel")}
                            {@attach $noisyStore && onboarding("chat.noisyRoom")}
                            title={roomSidePanelToggleIsOpen
                                ? $LL.chat.roomPanel.toggleClose()
                                : $LL.chat.roomPanel.toggleOpen()}
                            aria-pressed={roomSidePanelToggleIsOpen}
                            onclick={() => roomSidePanelStore.toggle()}
                        >
                            <IconInfoCircle font-size="20" />
                            {#if unreadSidePanelCount > 0}
                                <span
                                    class="absolute right-2 top-2 h-2.5 w-2.5 rounded-full border border-solid border-contrast bg-success"
                                    data-testid="toggleRoomSidePanelUnreadBadge"
                                ></span>
                            {/if}
                        </button>
                    {:else if !roomListVisible}
                        <div class="p-3 rounded aspect-square w-12 h-12 shrink-0" aria-hidden="true"></div>
                    {/if}
                </div>
                <EnteredZoneBanner {room} />
                <ChatMessageBanner />
                {#if shouldDisplayLoader}
                    <div class="flex justify-center items-center w-full pb-1 bg-transparent">
                        <IconLoader class="animate-[spin_2s_linear_infinite]" font-size={25} />
                    </div>
                {/if}
            </div>
        {/if}
        <div
            bind:this={messageListRef}
            bind:clientHeight={messageListHeight}
            class="flex overflow-auto h-full justify-center items-end relative"
            onscroll={handleScroll}
            onwheel={cancelProgrammaticScroll}
            ontouchstart={cancelProgrammaticScroll}
        >
            <ul
                class="list-none p-0 flex-1 min-w-0 flex flex-col max-h-full pt-10 gap-1 {$timelineItems.length === 0
                    ? 'max-w-full items-center justify-center pb-4'
                    : 'max-w-3xl'}"
            >
                {#if $initializationState === "loading" || $initializationState === "idle" || (!initialMessagesLoaded && $timelineItems.length === 0)}
                    <!-- Until the first pages are in, an empty list means "not loaded yet", never "no message". -->
                    <RoomTimelineLoading />
                {:else if $initializationState === "error" || (historyLoadFailed && $timelineItems.length === 0)}
                    <li class="flex flex-col items-center justify-center gap-3 text-center px-3 max-w-md">
                        <div class="text-lg font-bold text-center">
                            {$initializationState === "error"
                                ? $LL.chat.connectionError()
                                : $LL.chat.timeLine.loadError()}
                        </div>
                        <div class="text-sm opacity-50 text-center">
                            {$initializationError?.message ?? ""}
                        </div>
                        <button
                            class="px-3 py-2 rounded bg-white/10 hover:bg-white/20 text-sm"
                            data-testid="retryLoadingMessagesButton"
                            onclick={retryLoading}
                        >
                            {$LL.chat.timeLine.retry()}
                        </button>
                    </li>
                {:else if $timelineItems.length === 0}
                    {#if room instanceof ProximityChatRoom}
                        <li class="text-center px-3 max-w-md">
                            <img class="mx-auto" draggable="false" src={getCloseImg} alt={$LL.chat.getCloserTitle()} />
                            <div class="text-lg font-bold text-center">{$LL.chat.getCloserTitle()}</div>
                            <div class="text-sm opacity-50 text-center">
                                {$LL.chat.getCloserDesc()}
                            </div>
                        </li>
                    {:else}
                        <li class="text-center px-3 max-w-md relative">
                            <IconMailBox font-size="40" />
                            <div class="text-lg font-bold text-center">{$LL.chat.noMessage()}</div>
                            <div class="text-sm opacity-50 text-center">{$LL.chat.beFirst()}</div>
                            <div class="absolute w-10 h-10 -bottom-1.5 -left-10">
                                <svg
                                    width="51"
                                    height="45"
                                    viewBox="0 0 51 45"
                                    fill="none"
                                    xmlns="http://www.w3.org/2000/svg"
                                >
                                    <path
                                        d="M7.46934 42.1088C7.31199 42.9222 7.84378 43.7091 8.65713 43.8664C9.47048 44.0238 10.2574 43.492 10.4147 42.6786L7.46934 42.1088ZM48.8329 3.45148C49.6538 3.34051 50.2294 2.58502 50.1184 1.76406C50.0074 0.943102 49.2519 0.367545 48.431 0.47852L48.8329 3.45148ZM3.03603 31.9911C2.60916 31.2811 1.68756 31.0516 0.977578 31.4785C0.267597 31.9053 0.038091 32.8269 0.464962 33.5369L3.03603 31.9911ZM7.22548 41.8701L5.93995 42.643L5.94067 42.6442L7.22548 41.8701ZM10.842 42.9209L10.2291 41.5518L10.2278 41.5524L10.842 42.9209ZM21.7611 39.6758C22.5172 39.3373 22.8557 38.4499 22.5172 37.6938C22.1787 36.9377 21.2913 36.5992 20.5352 36.9377L21.7611 39.6758ZM8.94203 42.3937C10.4147 42.6786 10.4147 42.679 10.4146 42.6792C10.4146 42.6792 10.4146 42.6794 10.4146 42.6794C10.4146 42.6794 10.4146 42.6792 10.4147 42.6786C10.4149 42.6776 10.4153 42.6755 10.416 42.6723C10.4172 42.666 10.4193 42.6556 10.4222 42.641C10.4281 42.612 10.4375 42.5667 10.4504 42.5059C10.4762 42.3842 10.5163 42.2006 10.5721 41.9611C10.6837 41.4819 10.8576 40.7796 11.1039 39.9023C11.5969 38.1466 12.3779 35.6973 13.5261 32.9384C15.8321 27.3978 19.5724 20.7218 25.3326 15.8605L23.3977 13.5678C17.1251 18.8616 13.1538 26.0254 10.7564 31.7857C9.55296 34.6773 8.73434 37.2439 8.21562 39.0914C7.95608 40.0157 7.77112 40.7618 7.6503 41.2807C7.58987 41.5402 7.54545 41.743 7.51573 41.883C7.50087 41.953 7.48968 42.0074 7.48201 42.0452C7.47817 42.0642 7.47521 42.079 7.4731 42.0896C7.47205 42.095 7.47121 42.0992 7.47059 42.1024C7.47027 42.104 7.47001 42.1054 7.46981 42.1064C7.4697 42.107 7.46959 42.1076 7.46953 42.1078C7.46943 42.1084 7.46934 42.1088 8.94203 42.3937ZM25.3326 15.8605C37.1451 5.89135 46.5336 3.76229 48.8329 3.45148L48.431 0.47852C45.5724 0.86493 35.6508 3.2269 23.3977 13.5678L25.3326 15.8605ZM0.464962 33.5369L5.93995 42.643L8.51102 41.0972L3.03603 31.9911L0.464962 33.5369ZM5.94067 42.6442C7.08293 44.54 9.46921 45.1811 11.4562 44.2894L10.2278 41.5524C9.52671 41.8671 8.81489 41.6015 8.51029 41.096L5.94067 42.6442ZM11.4549 44.29L21.7611 39.6758L20.5352 36.9377L10.2291 41.5518L11.4549 44.29Z"
                                        fill="#FAF7F0"
                                    />
                                </svg>
                            </div>
                        </li>
                    {/if}
                {/if}
                {#each renderItems as item (item.key)}
                    <li class="last:pb-3" data-event-id={item.kind === "item" ? item.timelineItem.id : undefined}>
                        {#if item.key === firstUnreadKey}
                            <div
                                class="flex items-center gap-2 px-4 pt-2 pb-1 text-xs font-bold uppercase tracking-wider text-danger"
                                data-testid="unreadMessagesDivider"
                                data-options-obstacle
                            >
                                <span class="h-px flex-1 bg-danger/70"></span>
                                {$LL.chat.timeLine.unreadDivider()}
                                <span class="h-px flex-1 bg-danger/70"></span>
                            </div>
                        {/if}
                        {#if item.kind === "separator"}
                            <div class="flex justify-center items-center pt-3 pb-1 px-6">
                                <span
                                    class="text-xs font-condensed min-w-32 text-center block opacity-75 py-1.5 px-3"
                                    data-options-obstacle>{item.label}</span
                                >
                            </div>
                        {:else if item.timelineItem.kind === "system"}
                            <MessageSystem message={item.timelineItem.message} />
                        {:else if item.timelineItem.kind === "poll"}
                            <PollCard poll={item.timelineItem.poll} />
                        {:else if item.timelineItem.kind === "question"}
                            <QuestionCard question={item.timelineItem.question} />
                        {:else}
                            <Message
                                message={item.timelineItem.message}
                                showHeader={item.showHeader}
                                membersForMessageAvatars={room.membersForMessageAvatars}
                                showThreadSummary={room.conversationKind === "room"}
                                readReceipts={$readReceipts}
                                showReaders={$roomType === "multiple" &&
                                    item.timelineItem.message.id === lastOwnMessageId}
                                isDirect={$roomType === "direct"}
                                showTime={item.showTime}
                            />
                        {/if}
                    </li>
                {/each}
            </ul>
        </div>

        <!-- Not over a list squeezed out of sight: the button would float over the applications panel. -->
        {#if !autoScroll && (newMessagesCount > 0 || farFromBottom) && messageListHeight > JUMP_BUTTON_MIN_LIST_HEIGHT_PX}
            <!-- Zero-height anchor: the button floats over the bottom of the list without being part of its scroll. -->
            <div class="relative h-0">
                {#snippet newMessagesLabel()}
                    {$LL.chat.timeLine.newMessages({ count: newMessagesCount })}
                {/snippet}
                <!-- Without a label, no empty label span: it would push the arrow off-center. -->
                <Button
                    variant="secondary"
                    size="sm"
                    square={newMessagesCount === 0}
                    children={newMessagesCount > 0 ? newMessagesLabel : undefined}
                    class="absolute bottom-3 left-1/2 -translate-x-1/2 rounded-full shadow-lg whitespace-nowrap"
                    dataTestId="jumpToLatestMessages"
                    title={$LL.chat.timeLine.jumpToLatest()}
                    aria-label={newMessagesCount > 0 ? undefined : $LL.chat.timeLine.jumpToLatest()}
                    onclick={() => scrollToMessageListBottom()}
                >
                    {#snippet icon()}
                        <IconArrowDown font-size="16" />
                    {/snippet}
                </Button>
            </div>
        {/if}

        <!-- Full width and never squeezed: a long message list must not shrink the input -->
        <div class="w-full shrink-0">
            {#if $shouldRetrySendingEvents}
                <!-- The input is disabled until the unsent messages are retried: say so here, where the user is. -->
                <RefreshChat />
            {/if}
            <!-- A copy: the proximity room pushes into the same array, which a prop would not see change. -->
            <TypingUsers
                typingMembers={$initializationState === "ready" ? [...$typingMembers] : []}
                isDirect={$roomTypeStore === "direct"}
            />
            {#key room}
                <MessageInputBar
                    disabled={$shouldRetrySendingEvents || $initializationState !== "ready"}
                    {room}
                    bind:this={messageInputBarRef}
                />
            {/key}
        </div>
    {/if}
</div>

<style>
    :global(li.highlight-message) {
        background-color: rgba(255, 255, 255, 0.1);
        border-radius: 8px;
        animation: highlight-pulse 2s ease-out;
    }

    @keyframes highlight-pulse {
        0% {
            background-color: rgba(255, 255, 255, 0.3);
        }
        100% {
            background-color: rgba(255, 255, 255, 0.1);
        }
    }
</style>
