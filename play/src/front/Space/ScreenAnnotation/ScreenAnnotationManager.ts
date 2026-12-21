import { get } from "svelte/store";
import type { Observable } from "rxjs";
import type { ScreenAnnotationElement, ScreenAnnotationEvent } from "@workadventure/messages";
import type { SpaceState } from "@workadventure/shared-utils";
import { screenAnnotationElementSchema } from "@workadventure/shared-utils";
import { analyticsClient } from "../../Administration/AnalyticsClient";
import { meetingOf } from "../../Administration/CurrentMeeting";
import { activeScreenShareSourceStore, requestedScreenSharingState } from "../../Stores/ScreenSharingStore";
import type { Streamable } from "../Streamable";
import {
    localAnnotationTargetStore,
    resetAllAnnotations,
    screenAnnotationElementsStore,
    screenAnnotationEnabledStore,
    screenAnnotationFinishedCountStore,
} from "../../Stores/ScreenAnnotationStore";
import type { SpaceInterface } from "../SpaceInterface";

type DraftOperation = NonNullable<ScreenAnnotationEvent["operation"]>;

/** A reversible local-user action for the undo / redo history: a drawn stroke, or an erased one. */
type UndoOp = { kind: "add" | "remove"; element: ScreenAnnotationElement };

// A highlight (a drag in pointer mode) shows for 2 s after its last change, then fades out in 1.5 s.
const HIGHLIGHT_HOLD_MS = 2000;
const HIGHLIGHT_FADE_MS = 1500;
// Drafts that are never saved: how long each shows after its last change.
const TRANSIENT_LIFETIMES = new Map([
    ["pointer", 1500],
    ["highlight", HIGHLIGHT_HOLD_MS + HIGHLIGHT_FADE_MS],
]);

/**
 * Singleton in charge of the screen-sharing annotations of the bound video space.
 *
 * Finished elements and the presenter's "others may annotate" setting live in the space state: the back checks
 * every change, keeps them for whoever joins later, and drops them when the share stops or the presenter leaves.
 * Only the element being drawn travels as a public event (a draft), so the others see it grow.
 *
 * What the components read is published to {@link screenAnnotationElementsStore} and
 * {@link screenAnnotationEnabledStore}. The manager also takes the local user out of drawing mode as soon as the
 * screen they draw on can no longer be drawn on.
 */
class ScreenAnnotationManager {
    private space: SpaceInterface | undefined;
    // Normalized teardown callbacks (rxjs Subscriptions and Svelte store unsubscribers).
    private unsubscribers: (() => void)[] = [];
    private elementCounter = 0;
    private annotations: SpaceState["annotations"] = {};
    // Per target, the element each other member is drawing (keyed by author: one draft each at most), and the
    // highlights, ours included (keyed by author and element id: several show until they expire).
    private drafts = new Map<string, Map<string, ScreenAnnotationElement>>();
    // Per-target undo / redo history of the LOCAL user's reversible actions (draw a stroke / erase
    // one). undo reverses the last op, redo re-applies it; a fresh action clears the redo side.
    // `replaying` suppresses recording while an undo/redo is applied.
    private undoStacks = new Map<string, UndoOp[]>();
    private redoStacks = new Map<string, UndoOp[]>();
    private replaying = false;
    // Ids of the elements we asked the back to erase: any other that leaves the state was erased by someone else.
    private erasing = new Set<string>();
    private expirations = new Map<string, ReturnType<typeof setTimeout>>();
    // When each draft shown last changed: a highlight fades out from it.
    private shownAt = new WeakMap<ScreenAnnotationElement, number>();

    private clearExpiry(target: string, key: string): void {
        const timerKey = JSON.stringify([target, key]);
        clearTimeout(this.expirations.get(timerKey));
        this.expirations.delete(timerKey);
    }

    // `screenSharingPeerRemoved` is passed in (rather than read from `space.spacePeerManager`)
    // because this runs from the SpacePeerManager constructor, before the Space has stored its
    // `spacePeerManager` reference.
    public bindToSpace(space: SpaceInterface, screenSharingPeerRemoved: Observable<Streamable>): void {
        this.unbind();
        this.space = space;

        this.unsubscribers.push(
            space.state.observe("annotations").subscribe((annotations) => {
                // What someone else erased (the presenter, "clear all", the end of the share) leaves our history:
                // undo and redo replay our own actions, they never bring back what another user erased.
                for (const [target, { elements }] of Object.entries(this.annotations)) {
                    for (const id of Object.keys(elements)) {
                        if (!annotations[target]?.elements[id] && !this.erasing.delete(id)) {
                            this.forgetInHistory(target, id);
                        }
                    }
                }
                this.annotations = annotations;
                // A finished element replaces its draft.
                for (const [target, drafts] of this.drafts) {
                    for (const [author, draft] of drafts) {
                        if (annotations[target]?.elements[draft.id]) {
                            drafts.delete(author);
                        }
                    }
                }
                this.publish();
            }),
        );

        const publicEventSubscription = space.observePublicEvent("screenAnnotation").subscribe((event) => {
            if (event.sender !== space.mySpaceUserId) {
                this.applyRemoteDraft(event.sender, event.screenAnnotation);
            }
        });
        this.unsubscribers.push(() => publicEventSubscription.unsubscribe());

        // A draft whose author or presenter went away never gets finished.
        const screenSharingRemovedSubscription = screenSharingPeerRemoved.subscribe((streamable) => {
            if (streamable.spaceUserId && this.drafts.delete(streamable.spaceUserId)) {
                this.publish();
            }
        });
        this.unsubscribers.push(() => screenSharingRemovedSubscription.unsubscribe());
        const userLeftSubscription = space.observeUserLeft.subscribe((user) => {
            let changed = this.drafts.delete(user.spaceUserId);
            for (const drafts of this.drafts.values()) {
                changed = drafts.delete(user.spaceUserId) || changed;
            }
            if (changed) {
                this.publish();
            }
        });
        this.unsubscribers.push(() => userLeftSubscription.unsubscribe());

        // The back drops what was drawn on our share when it stops; our history of it goes too.
        this.unsubscribers.push(
            requestedScreenSharingState.subscribe((isSharing) => {
                if (!isSharing) {
                    this.clearHistory(space.mySpaceUserId);
                }
                this.exitDrawingModeIfNotDrawable();
            }),
        );

        // Another screen picked during the share: strokes were placed on the previous screen's
        // content, so they are cleared for everyone (the share and its tools stay up).
        let sharedSourceId = get(activeScreenShareSourceStore)?.id;
        this.unsubscribers.push(
            activeScreenShareSourceStore.subscribe((source) => {
                if (source && sharedSourceId && source.id !== sharedSourceId) {
                    this.clearAll();
                }
                sharedSourceId = source?.id;
            }),
        );

        this.unsubscribers.push(
            localAnnotationTargetStore.subscribe((target) => {
                // From the toolbar, the video's hover button, the desktop meeting bar or the picture-in-picture.
                if (target !== undefined && this.canDraw(target)) {
                    analyticsClient.trackAdminEvent("meeting.annotation.started", meetingOf(space));
                }
                this.exitDrawingModeIfNotDrawable();
            }),
        );

        const leaveSpaceSubscription = space.onLeaveSpace.subscribe(() => {
            this.unbind();
        });
        this.unsubscribers.push(() => leaveSpaceSubscription.unsubscribe());
    }

    public unbind(): void {
        this.unsubscribers.forEach((unsubscribe) => unsubscribe());
        this.unsubscribers = [];
        this.space = undefined;
        this.annotations = {};
        this.drafts.clear();
        for (const timer of this.expirations.values()) clearTimeout(timer);
        this.expirations.clear();
        this.erasing.clear();
        this.undoStacks.clear();
        this.redoStacks.clear();
        resetAllAnnotations();
    }

    public get localUserId(): string | undefined {
        return this.space?.mySpaceUserId;
    }

    /** Generate a unique element id scoped to the local user. */
    public nextElementId(): string {
        this.elementCounter += 1;
        return `${this.space?.mySpaceUserId ?? "local"}-${Date.now()}-${this.elementCounter}`;
    }

    /** The presenter's own drawing mode (meeting bar, picture-in-picture): on their share, or off. */
    public toggleDrawingOnMyShare(): void {
        const me = this.localUserId;
        const drawing = get(localAnnotationTargetStore) !== undefined;
        localAnnotationTargetStore.set(!drawing && me && this.canDraw(me) ? me : undefined);
    }

    /** Whether the local user may draw on the screen shared by `targetUserId`. */
    public canDraw(targetUserId: string): boolean {
        if (targetUserId === this.localUserId) {
            return get(requestedScreenSharingState);
        }
        return this.annotations[targetUserId]?.othersAllowed === true;
    }

    /** Space events are relayed as sent: a draft only shows if its sender may draw on that screen. */
    private applyRemoteDraft(sender: string, event: ScreenAnnotationEvent): void {
        const target = event.targetUserId;
        const operation = event.operation;
        const drafts = this.drafts.get(target);
        switch (operation?.$case) {
            case "draft": {
                const draft = operation.draft;
                const allowed = sender === target || this.annotations[target]?.othersAllowed === true;
                const valid = screenAnnotationElementSchema.safeParse({
                    ...draft,
                    // Transient tools are deliberately absent from the persisted schema.
                    tool: TRANSIENT_LIFETIMES.has(draft.tool) ? "pen" : draft.tool,
                    authorUserId: sender,
                    at: 0,
                }).success;
                if (!allowed || !valid || this.annotations[target]?.elements[draft.id]) {
                    return;
                }
                // Keyed by sender too: the id comes from the sender, it must not replace another user's draft.
                this.showDraft(target, draft.tool === "highlight" ? JSON.stringify([sender, draft.id]) : sender, {
                    ...draft,
                    authorUserId: sender,
                });
                break;
            }
            case "dropDraftId":
                if (drafts?.get(sender)?.id !== operation.dropDraftId) {
                    return;
                }
                this.clearExpiry(target, sender);
                drafts.delete(sender);
                break;
            default:
                return;
        }
        this.publish();
    }

    /** Shows a draft. A transient one (pointer, highlight) goes away on its own once it stops changing. */
    private showDraft(target: string, key: string, draft: ScreenAnnotationElement): void {
        const drafts = this.drafts.get(target) ?? new Map<string, ScreenAnnotationElement>();
        this.drafts.set(target, drafts);
        this.clearExpiry(target, key);
        drafts.set(key, draft);
        this.shownAt.set(draft, Date.now());
        const lifetime = TRANSIENT_LIFETIMES.get(draft.tool);
        if (lifetime !== undefined) {
            const timerKey = JSON.stringify([target, key]);
            this.expirations.set(
                timerKey,
                setTimeout(() => {
                    drafts.delete(key);
                    this.expirations.delete(timerKey);
                    this.publish();
                }, lifetime),
            );
        }
    }

    /** The name of a member of the bound space: shown next to their pointer. */
    public userName(spaceUserId: string): string | undefined {
        return this.space?.getSpaceUserBySpaceUserId(spaceUserId)?.name;
    }

    /** How opaque to draw an element: a highlight fades out before it disappears. */
    public opacity(element: ScreenAnnotationElement): number {
        const shownAt = this.shownAt.get(element);
        if (element.tool !== "highlight" || shownAt === undefined) {
            return 1;
        }
        const fadeEnd = shownAt + HIGHLIGHT_HOLD_MS + HIGHLIGHT_FADE_MS;
        return Math.min(1, Math.max(0, (fadeEnd - Date.now()) / HIGHLIGHT_FADE_MS));
    }

    private publish(): void {
        const elements = new Map<string, ScreenAnnotationElement[]>();
        const finishedCounts = new Map<string, number>();
        const enabled = new Map<string, boolean>();
        for (const [target, annotations] of Object.entries(this.annotations)) {
            elements.set(target, Object.values(annotations.elements));
            finishedCounts.set(target, Object.keys(annotations.elements).length);
            enabled.set(target, annotations.othersAllowed);
        }
        for (const [target, drafts] of this.drafts) {
            for (const [key, draft] of drafts) {
                if (draft.authorUserId !== target && this.annotations[target]?.othersAllowed !== true) {
                    this.clearExpiry(target, key);
                    drafts.delete(key);
                }
            }
            if (drafts.size > 0) {
                // Pointers last, so they are drawn on top of everything (the highlight dragged under one included).
                const ordered = [...drafts.values()].sort(
                    (a, b) => Number(a.tool === "pointer") - Number(b.tool === "pointer"),
                );
                elements.set(target, [...(elements.get(target) ?? []), ...ordered]);
            }
        }
        screenAnnotationElementsStore.set(elements);
        screenAnnotationFinishedCountStore.set(finishedCounts);
        screenAnnotationEnabledStore.set(enabled);
        this.exitDrawingModeIfNotDrawable();
    }

    /**
     * Drawing mode ends when the screen drawn on can no longer be drawn on: the share stopped, the presenter left,
     * or stopped letting the others draw. Nobody is put back in drawing mode when it can be drawn on again.
     */
    private exitDrawingModeIfNotDrawable(): void {
        const target = get(localAnnotationTargetStore);
        if (target !== undefined && !this.canDraw(target)) {
            localAnnotationTargetStore.set(undefined);
        }
    }

    private emitDraftOperation(targetUserId: string, operation: DraftOperation): void {
        this.space?.emitPublicMessage({
            $case: "screenAnnotation",
            screenAnnotation: { targetUserId, operation },
        });
    }

    /** Commits a finished element (or a new version of one of ours). */
    public upsertElement(targetUserId: string, element: ScreenAnnotationElement): void {
        if (element.tool === "pointer") return;
        if (element.tool === "highlight") {
            // Never saved nor undoable: its last version shows everywhere, ours included, until it expires.
            this.emitDraft(targetUserId, element);
            this.showDraft(targetUserId, JSON.stringify([element.authorUserId, element.id]), element);
            this.publish();
            return;
        }
        this.recordLocalOp(targetUserId, { kind: "add", element });
        this.space?.state.upsertScreenAnnotation(targetUserId, element).catch((error) => {
            // Its draft would otherwise stay on the others' screens.
            console.warn("Annotation refused", error);
            this.dropDraft(targetUserId, element.id);
        });
    }

    /**
     * Shows the element being drawn to the others. Throttled by the caller: the local rendering of
     * the stroke is the caller's own, and only the finished element is committed.
     */
    public emitDraft(targetUserId: string, element: ScreenAnnotationElement): void {
        this.emitDraftOperation(targetUserId, { $case: "draft", draft: element });
    }

    /** The element being drawn is given up: the others drop it. */
    public dropDraft(targetUserId: string, elementId: string): void {
        this.emitDraftOperation(targetUserId, { $case: "dropDraftId", dropDraftId: elementId });
    }

    public removeElement(targetUserId: string, elementId: string): void {
        // Captured before it leaves the state, so that erasing can be undone (re-added).
        const element = this.annotations[targetUserId]?.elements[elementId];
        if (!element) {
            return;
        }
        this.recordLocalOp(targetUserId, { kind: "remove", element });
        this.erasing.add(elementId);
        this.space?.state.removeScreenAnnotation(targetUserId, elementId).catch((error) => {
            this.erasing.delete(elementId);
            console.warn("Annotation removal refused", error);
        });
    }

    /** The presenter erases everything drawn on their share. */
    public clearAll(): void {
        const me = this.localUserId;
        if (!me) {
            return;
        }
        this.clearHistory(me);
        this.space?.state.clearScreenAnnotations().catch(() => {}); // reported by the state manager
    }

    /** The presenter lets the others draw on their share, or stops letting them. */
    public setOthersAllowed(allowed: boolean): void {
        this.space?.state.setScreenAnnotationOthersAllowed(allowed).catch(() => {}); // reported by the state manager
    }

    /** Drop the local undo/redo history for a share whose annotations are being cleared or dropped. */
    private clearHistory(targetUserId: string): void {
        this.undoStacks.delete(targetUserId);
        this.redoStacks.delete(targetUserId);
    }

    /** Drop every action on an element from the history: someone else erased it. */
    private forgetInHistory(targetUserId: string, elementId: string): void {
        for (const stacks of [this.undoStacks, this.redoStacks]) {
            const stack = stacks.get(targetUserId)?.filter((op) => op.element.id !== elementId);
            if (stack) stacks.set(targetUserId, stack);
        }
    }

    /**
     * Record a local user action on the undo history and drop the redo history. No-op while
     * replaying an undo/redo, for remote elements, or before the local user id is known.
     */
    private recordLocalOp(targetUserId: string, op: UndoOp): void {
        if (this.replaying || !this.localUserId) {
            return;
        }
        // Any fresh local action invalidates the redo history — including erasing a remote peer's
        // element, which isn't itself individually undoable (so it's not pushed onto the undo stack).
        this.redoStacks.delete(targetUserId);
        if (op.element.authorUserId !== this.localUserId) {
            return;
        }
        const stack = this.undoStacks.get(targetUserId) ?? [];
        stack.push(op);
        this.undoStacks.set(targetUserId, stack);
    }

    /** Apply an op in the undo (reverse=true) or redo (reverse=false) direction, without recording it. */
    private replayOp(targetUserId: string, op: UndoOp, reverse: boolean): void {
        const add = reverse ? op.kind === "remove" : op.kind === "add";
        this.replaying = true;
        try {
            if (add) {
                this.upsertElement(targetUserId, op.element);
            } else {
                this.removeElement(targetUserId, op.element.id);
            }
        } finally {
            this.replaying = false;
        }
    }

    private pushOp(stacks: Map<string, UndoOp[]>, targetUserId: string, op: UndoOp): void {
        const stack = stacks.get(targetUserId) ?? [];
        stack.push(op);
        stacks.set(targetUserId, stack);
    }

    /** Reverse the local user's last action (undo): un-draw a stroke, or restore an erased one. */
    public undoLastLocalElement(targetUserId: string): void {
        const op = this.undoStacks.get(targetUserId)?.pop();
        if (!op) {
            return;
        }
        // Move to the redo stack BEFORE changing the state: the change synchronously re-pushes
        // the HUD state, so canRedo must already be true by then.
        this.pushOp(this.redoStacks, targetUserId, op);
        this.replayOp(targetUserId, op, true);
    }

    /** Re-apply the local user's last undone action (redo). */
    public redoLastLocalElement(targetUserId: string): void {
        const op = this.redoStacks.get(targetUserId)?.pop();
        if (!op) {
            return;
        }
        this.pushOp(this.undoStacks, targetUserId, op);
        this.replayOp(targetUserId, op, false);
    }

    /** Whether the local user has an action to undo / redo on the given screen share. */
    public canUndoLocal(targetUserId: string): boolean {
        return (this.undoStacks.get(targetUserId)?.length ?? 0) > 0;
    }
    public canRedoLocal(targetUserId: string): boolean {
        return (this.redoStacks.get(targetUserId)?.length ?? 0) > 0;
    }
}

export const screenAnnotationManager = new ScreenAnnotationManager();
