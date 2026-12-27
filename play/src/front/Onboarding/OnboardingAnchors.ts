import type { Attachment } from "svelte/attachments";
import { get, writable } from "svelte/store";
import { Subject } from "rxjs";
import type { OnboardingAnchor } from "@workadventure/messages";
import { LL } from "../../i18n/i18n-svelte";

/** The visible nodes of each anchor. A node that is mounted but clipped or hidden is not in here. */
const visibleNodes = new Map<OnboardingAnchor, Set<HTMLElement>>();
/** The mounted nodes of each anchor, visible or not, for `revealAnchor()`. */
const mountedNodes = new Map<OnboardingAnchor, Set<HTMLElement>>();

/** Every click on an anchor, before the element's own handlers. It completes the step that points at the anchor. */
export const anchorClicked = new Subject<OnboardingAnchor>();

/**
 * Every use of an anchor, for `skipIfUsed`: a click on it, or a keyboard shortcut for it, which calls `anchorUsed.next()`
 * itself. Unlike a click, a use does not complete a step. A feature that has no anchor marks its use by sending its
 * analytics event (see `AnalyticsClient.eventNamesSent`), not through here.
 */
export const anchorUsed = new Subject<OnboardingAnchor>();

/** A press or a click in a tip that points into a menu. It is not outside that menu, and must not close it. */
export function inOnboardingPopover(event: Event): boolean {
    // The path, not the target's ancestors: the click may already have removed the popover.
    return event.composedPath().some((node) => node instanceof Element && node.hasAttribute("data-onboarding-popover"));
}

/** Ticks each time an anchor appears or goes away. Read the nodes with `anchorNode()`. */
export const anchorsChanged = writable(0);

/** A visible node of this anchor, if any. One anchor can have several (the bar and the "more" menu). */
export function anchorNode(anchor: OnboardingAnchor): HTMLElement | undefined {
    for (const node of visibleNodes.get(anchor) ?? []) {
        if (node.isConnected) {
            return node;
        }
    }
    return undefined;
}

/**
 * Where an anchor shows up, for an item of the Help menu that cannot start because its anchor is not on screen. Read
 * from the anchor's area (the id up to its first dot), so a new anchor needs no case here, except one that only shows
 * in a conversation or a screen share.
 */
export function anchorPlace(anchor: OnboardingAnchor): string {
    const ll = get(LL).onboarding.help;
    switch (anchor) {
        case "actionBar.lockBubble":
        case "actionBar.screenShare":
        case "actionBar.pictureInPicture":
        case "actionBar.mediaSettings":
        case "actionBar.participants":
        case "actionBar.raiseHand":
        case "actionBar.follow":
        case "actionBar.recording":
            return ll.inConversation();
        case "conversation.annotate":
            return ll.inScreenShare();
    }
    switch (anchor.split(".")[0]) {
        case "mapEditor":
            return ll.inMapEditor();
        case "conversation":
            return ll.inConversation();
        case "userList":
            return ll.inUserList();
        case "chat":
            return ll.inChat();
        case "wokaMenu":
            return ll.inWokaMenu();
        case "meetingBar":
            return ll.inMeetingBar();
        default:
            return ll.notHere();
    }
}

function setVisible(anchor: OnboardingAnchor, node: HTMLElement, visible: boolean): void {
    let nodes = visibleNodes.get(anchor);
    if (visible === (nodes?.has(node) ?? false)) {
        return;
    }
    if (visible) {
        if (!nodes) {
            nodes = new Set();
            visibleNodes.set(anchor, nodes);
        }
        nodes.add(node);
    } else {
        nodes?.delete(node);
    }
    anchorsChanged.update((n) => n + 1);
}

/**
 * Scrolls a mounted node of the anchor into view, in the closest container the user can scroll, and tells whether it
 * did: a form opens at the bottom of a long panel, like the options of an area. Never a container that clips on
 * purpose, like the row of the action bar that keeps the buttons that do not fit.
 */
export function revealAnchor(anchor: OnboardingAnchor): boolean {
    let scrolled = false;
    for (const node of mountedNodes.get(anchor) ?? []) {
        // From the inside out: a container can hold the node and be clipped by the one around it.
        for (let parent = node.parentElement; parent; parent = parent.parentElement) {
            const { overflowY } = getComputedStyle(parent);
            if (overflowY !== "auto" && overflowY !== "scroll") {
                continue;
            }
            // Some room around it, for the popover's arrow and the highlight.
            const margin = 24;
            const nodeBox = node.getBoundingClientRect();
            const parentBox = parent.getBoundingClientRect();
            if (nodeBox.bottom > parentBox.bottom) {
                parent.scrollTop += nodeBox.bottom - parentBox.bottom + margin;
                scrolled = true;
            } else if (nodeBox.top < parentBox.top) {
                parent.scrollTop -= parentBox.top - nodeBox.top + margin;
                scrolled = true;
            }
        }
    }
    return scrolled;
}

/**
 * Names a UI element for onboarding: `{@attach onboarding("mapEditor.tool.entity")}`.
 *
 * Svelte runs an attachment inside an effect, so this one reads no reactive state: it would be torn down and
 * re-run on each change. It only reports when its node is visible and when it is clicked.
 */
export function onboarding(anchor: OnboardingAnchor): Attachment<HTMLElement> {
    return (node) => {
        const onClick = () => {
            // A greyed-out button does nothing: it neither completes the step nor counts as a use.
            if (node.getAttribute("aria-disabled") === "true") {
                return;
            }
            // A subscriber may end its step: `next()` only reaches the subscribers of the moment, so the next step,
            // subscribed meanwhile, does not get this same click.
            anchorClicked.next(anchor);
            anchorUsed.next(anchor);
        };
        // Capture: the element's handler may close the menu that holds it, and the next step waits for this click.
        node.addEventListener("click", onClick, { capture: true });
        let mounted = mountedNodes.get(anchor);
        if (!mounted) {
            mounted = new Set();
            mountedNodes.set(anchor, mounted);
        }
        mounted.add(node);
        // A step that waits for this anchor can scroll it into view.
        anchorsChanged.update((n) => n + 1);

        // Mounted is not visible: the action bar keeps the buttons that do not fit mounted in a clipped row.
        // With the viewport as root, the observer accounts for clipping by overflow-hidden ancestors and display: none.
        // From the node's own window, for a node in a desktop child window (the meeting bar): an observer of this page
        // does not see it. After a microtask: Svelte builds the node in this page's document, then inserts it.
        let observer: IntersectionObserver | undefined;
        let stopped = false;
        queueMicrotask(() => {
            if (stopped) {
                return;
            }
            const view = node.ownerDocument.defaultView ?? window;
            if (typeof view.IntersectionObserver === "undefined") {
                setVisible(anchor, node, true);
                return;
            }
            observer = new view.IntersectionObserver((entries) => {
                for (const entry of entries) {
                    setVisible(anchor, node, entry.isIntersecting);
                }
            });
            observer.observe(node);
        });

        return () => {
            stopped = true;
            node.removeEventListener("click", onClick, { capture: true });
            mountedNodes.get(anchor)?.delete(node);
            observer?.disconnect();
            setVisible(anchor, node, false);
        };
    };
}
