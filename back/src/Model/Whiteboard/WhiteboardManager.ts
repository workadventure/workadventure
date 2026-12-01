import type { Observable } from "rxjs";
import * as Sentry from "@sentry/node";
import type { WhiteboardClientMessage, WhiteboardServerMessage, WhiteboardStorageKey } from "@workadventure/messages";
import type { AreaData, WAMFileFormat, WhiteboardPropertyData } from "@workadventure/map-editor";
import { getWhiteboardRights } from "@workadventure/map-editor";
import { registerDrainableService } from "@workadventure/shared-utils";
import type { User } from "../User";
import { parseWhiteboardElements, WhiteboardScene } from "./WhiteboardScene";
import type { WhiteboardElement } from "./WhiteboardScene";
import { mapStorageWhiteboardPersistence } from "./WhiteboardPersistence";
import type { WhiteboardPersistence } from "./WhiteboardPersistence";

// A busy board is written at most this often, and right away when the last person leaves it.
export const WHITEBOARD_SAVE_DELAY_MS = 10_000;
// An empty board stays in memory this long, so that somebody walking out and back in finds it at once.
// An ephemeral board is forgotten at the end of it.
export const WHITEBOARD_EVICT_DELAY_MS = 2 * 60_000;
// Deleted elements are kept (and synced) this long, so that an undo still works for the others.
const DELETED_ELEMENT_RETENTION_MS = 24 * 60 * 60_000;

/** The part of the room the whiteboards need. */
export interface WhiteboardRoom {
    readonly wamUrl: string | undefined;
    getWam(): WAMFileFormat | undefined;
    readonly userLeaveStream: Observable<User>;
    readonly destroyRoomStream: Observable<void>;
}

// Aliases of the map keys, to tell at a glance what a Map or a Set is indexed by.
// "<areaId>::<propertyId>": a whiteboard property of an area identifies one board.
type BoardKey = string;
// "<areaId>::<propertyId>::<userId>": one user joining one board.
type JoinKey = string;
// User.id
type UserId = number;

type ServerPayload = NonNullable<WhiteboardServerMessage["message"]>;

interface Whiteboard {
    readonly areaId: string;
    readonly propertyId: string;
    readonly scene: WhiteboardScene;
    readonly participants: Map<UserId, Participant>;
    dirty: boolean;
    // The saves of a board run one after the other: an older one finishing last would overwrite a newer one.
    saving: Promise<void>;
    saveTimer?: ReturnType<typeof setTimeout>;
    evictTimer?: ReturnType<typeof setTimeout>;
}

interface Participant {
    readonly user: User;
    readonly canWrite: boolean;
}

const managers = new Set<WhiteboardManager>();

// A deploy restarts the back: whatever was drawn since the last save goes to the map-storage first.
registerDrainableService({
    name: "whiteboards",
    drain: async (timeoutMs) => {
        await Promise.race([
            Promise.all([...managers].map((manager) => manager.flush())),
            new Promise<void>((resolve) => {
                setTimeout(resolve, timeoutMs);
            }),
        ]);
    },
    stop: () => {
        for (const manager of managers) {
            manager.stopTimers();
        }
    },
});

/**
 * Holds the scene of every whiteboard of a room and relays the changes between the people who opened it.
 * A room always lives on a single back, so this in-memory state is the reference; the map-storage keeps a
 * copy of the boards that are not ephemeral between two sessions.
 */
export class WhiteboardManager {
    private readonly boards = new Map<BoardKey, Whiteboard>();
    private readonly loadingBoards = new Map<BoardKey, Promise<Whiteboard | undefined>>();
    // The joins waiting for their board to load, by board and user: a leave sent meanwhile cancels its join.
    private readonly joining = new Set<JoinKey>();

    constructor(
        private readonly room: WhiteboardRoom,
        private readonly persistence: WhiteboardPersistence = mapStorageWhiteboardPersistence,
    ) {
        managers.add(this);
        // No need to unsubscribe since GameRoom.destroy completes these streams.
        // eslint-disable-next-line rxjs/no-ignored-subscription,svelte/no-ignored-unsubscribe
        room.userLeaveStream.subscribe((user) => {
            for (const board of this.boards.values()) {
                this.removeParticipant(board, user);
            }
        });
        // eslint-disable-next-line rxjs/no-ignored-subscription,svelte/no-ignored-unsubscribe
        room.destroyRoomStream.subscribe(() => {
            managers.delete(this);
            this.flush()
                .catch((e) => console.error("Could not save the whiteboards of a closing room", e))
                .finally(() => {
                    this.stopTimers();
                    for (const board of [...this.boards.values()]) {
                        this.forget(board);
                    }
                });
        });
    }

    public async handleMessage(user: User, message: WhiteboardClientMessage): Promise<void> {
        const payload = message.message;
        if (payload === undefined) {
            return;
        }
        if (payload.$case === "join") {
            await this.join(user, message.areaId, message.propertyId);
            return;
        }
        if (payload.$case === "leave") {
            this.joining.delete(WhiteboardManager.joinKey(message.areaId, message.propertyId, user));
        }
        if (payload.$case === "clear") {
            await this.clear(user, message.areaId, message.propertyId);
            return;
        }

        const board = this.boards.get(WhiteboardManager.key(message.areaId, message.propertyId));
        const participant = board?.participants.get(user.id);
        if (board === undefined || participant === undefined) {
            return;
        }

        switch (payload.$case) {
            case "leave": {
                this.removeParticipant(board, user);
                break;
            }
            case "elements": {
                if (!participant.canWrite) {
                    console.warn(`User ${user.uuid} tried to draw on a read-only whiteboard`);
                    return;
                }
                let elements: WhiteboardElement[];
                try {
                    elements = parseWhiteboardElements(payload.elements.elementsJson);
                } catch (e) {
                    // A bad payload must not cost the sender its connection: drop it and carry on.
                    console.warn(`Invalid whiteboard elements sent by user ${user.uuid}`, e);
                    return;
                }
                const { accepted, outdated, full } = board.scene.merge(elements);
                if (accepted.length > 0) {
                    this.markDirty(board);
                    this.broadcast(board, user, {
                        $case: "elements",
                        elements: { elementsJson: JSON.stringify(accepted) },
                    });
                }
                if (outdated.length > 0) {
                    this.send(board, user, { $case: "elements", elements: { elementsJson: JSON.stringify(outdated) } });
                }
                if (full) {
                    this.send(board, user, { $case: "full", full: {} });
                }
                break;
            }
            case "pointer": {
                this.broadcast(board, user, {
                    $case: "pointer",
                    pointer: { userId: user.id, pointer: payload.pointer },
                });
                break;
            }
            default: {
                const _exhaustiveCheck: never = payload;
            }
        }
    }

    /** Writes every board changed since its last save. */
    public async flush(): Promise<void> {
        await Promise.all([...this.boards.values()].map((board) => this.save(board)));
    }

    public stopTimers(): void {
        for (const board of this.boards.values()) {
            clearTimeout(board.saveTimer);
            clearTimeout(board.evictTimer);
        }
    }

    private async join(user: User, areaId: string, propertyId: string): Promise<void> {
        const found = this.findWhiteboard(areaId, propertyId);
        if (found === undefined) {
            console.warn(`User ${user.uuid} tried to join a whiteboard that does not exist: ${areaId}/${propertyId}`);
            return;
        }
        const { canRead, canWrite } = getWhiteboardRights(found.area, user.tags);
        if (!canRead) {
            console.warn(`User ${user.uuid} is not allowed to see the whiteboard ${areaId}/${propertyId}`);
            return;
        }

        const joinKey = WhiteboardManager.joinKey(areaId, propertyId, user);
        this.joining.add(joinKey);
        const board = await this.getBoard(areaId, propertyId, found.property.ephemeral === true);
        const stillJoining = this.joining.delete(joinKey);
        if (board === undefined) {
            return;
        }
        if (!stillJoining || user.disconnected) {
            // Left while the board was loading, so loaded for nobody: forget it like any empty board.
            if (board.participants.size === 0) {
                this.scheduleEviction(board);
            }
            return;
        }
        clearTimeout(board.evictTimer);
        board.evictTimer = undefined;
        board.participants.set(user.id, { user, canWrite });
        this.send(board, user, {
            $case: "scene",
            scene: { elementsJson: JSON.stringify(board.scene.getElements()), canWrite },
        });
        this.sendParticipants(board);
    }

    private async clear(user: User, areaId: string, propertyId: string): Promise<void> {
        const found = this.findWhiteboard(areaId, propertyId);
        if (!user.canEdit || found === undefined) {
            console.warn(`User ${user.uuid} is not allowed to clear the whiteboard ${areaId}/${propertyId}`);
            return;
        }
        const board = await this.getBoard(areaId, propertyId, found.property.ephemeral === true);
        if (board === undefined) {
            return;
        }
        const deleted = board.scene.clear();
        if (deleted.length > 0) {
            this.markDirty(board);
            for (const participant of board.participants.values()) {
                this.send(board, participant.user, {
                    $case: "elements",
                    elements: { elementsJson: JSON.stringify(deleted) },
                });
            }
        }
        if (board.participants.size === 0) {
            await this.save(board);
            this.scheduleEviction(board);
        }
    }

    private findWhiteboard(
        areaId: string,
        propertyId: string,
    ): { area: AreaData; property: WhiteboardPropertyData } | undefined {
        const area = this.room.getWam()?.areas.find((candidate) => candidate.id === areaId);
        const property = area?.properties.find((candidate) => candidate.id === propertyId);
        return area !== undefined && property?.type === "whiteboard" ? { area, property } : undefined;
    }

    /**
     * The board in memory, loaded from the map-storage the first time. Undefined when it could not be loaded:
     * starting from an empty board would overwrite the stored one at the next save.
     */
    private getBoard(areaId: string, propertyId: string, ephemeral: boolean): Promise<Whiteboard | undefined> {
        const key = WhiteboardManager.key(areaId, propertyId);
        const board = this.boards.get(key);
        if (board !== undefined) {
            return Promise.resolve(board);
        }
        let loading = this.loadingBoards.get(key);
        if (loading === undefined) {
            // Cleared in a .finally so that it runs after the set below, even when loading needs no I/O.
            loading = this.loadBoard(areaId, propertyId, ephemeral).finally(() => this.loadingBoards.delete(key));
            this.loadingBoards.set(key, loading);
        }
        return loading;
    }

    private async loadBoard(areaId: string, propertyId: string, ephemeral: boolean): Promise<Whiteboard | undefined> {
        try {
            const storageKey = this.storageKey(areaId, propertyId);
            const elements = ephemeral || storageKey === undefined ? [] : await this.persistence.load(storageKey);
            const board: Whiteboard = {
                areaId,
                propertyId,
                scene: new WhiteboardScene(elements),
                participants: new Map(),
                dirty: false,
                saving: Promise.resolve(),
            };
            this.boards.set(WhiteboardManager.key(areaId, propertyId), board);
            return board;
        } catch (e) {
            console.error(`Could not load the whiteboard ${areaId}/${propertyId}`, e);
            Sentry.captureException(e);
            return undefined;
        }
    }

    private markDirty(board: Whiteboard): void {
        board.dirty = true;
        if (board.saveTimer === undefined) {
            board.saveTimer = setTimeout(() => {
                this.save(board).catch((e) => console.error("Could not save a whiteboard", e));
            }, WHITEBOARD_SAVE_DELAY_MS);
        }
    }

    private save(board: Whiteboard): Promise<void> {
        board.saving = board.saving.then(() => this.write(board));
        return board.saving;
    }

    /** Never throws: a failed write marks the board dirty again, to be retried. */
    private async write(board: Whiteboard): Promise<void> {
        clearTimeout(board.saveTimer);
        board.saveTimer = undefined;
        const storageKey = this.storedAt(board);
        if (!board.dirty || storageKey === undefined) {
            // Not stored: still dirty, so that it is written if the map editor makes it persistent.
            return;
        }
        board.dirty = false;
        board.scene.pruneDeletedBefore(Date.now() - DELETED_ELEMENT_RETENTION_MS);
        try {
            // Unused images go only when nobody is on the board: one being uploaded is not in the elements yet.
            await this.persistence.save(storageKey, board.scene.getElements(), board.participants.size === 0);
        } catch (e) {
            console.error(`Could not save the whiteboard ${board.areaId}/${board.propertyId}`, e);
            Sentry.captureException(e);
            this.markDirty(board);
        }
    }

    private removeParticipant(board: Whiteboard, user: User): void {
        if (!board.participants.delete(user.id)) {
            return;
        }
        this.sendParticipants(board);
        if (board.participants.size === 0) {
            this.save(board).catch((e) => console.error("Could not save a whiteboard", e));
            this.scheduleEviction(board);
        }
    }

    private scheduleEviction(board: Whiteboard): void {
        clearTimeout(board.evictTimer);
        board.evictTimer = setTimeout(() => {
            if (board.participants.size > 0) {
                return;
            }
            this.save(board)
                .catch((e) => console.error("Could not save a whiteboard", e))
                .finally(() => {
                    if (board.participants.size > 0) {
                        return;
                    }
                    if (board.dirty && this.storedAt(board) !== undefined) {
                        // The save failed: keep the board until a retry succeeds.
                        this.scheduleEviction(board);
                        return;
                    }
                    this.forget(board);
                });
        }, WHITEBOARD_EVICT_DELAY_MS);
    }

    private forget(board: Whiteboard): void {
        this.boards.delete(WhiteboardManager.key(board.areaId, board.propertyId));
        const storageKey = this.storageKey(board.areaId, board.propertyId);
        const ephemeral = this.findWhiteboard(board.areaId, board.propertyId)?.property.ephemeral === true;
        if (ephemeral && storageKey !== undefined) {
            // Its images were stored to be shared, the board itself never was.
            this.persistence
                .deleteFiles(storageKey)
                .catch((e) => console.error("Could not delete the images of a whiteboard", e));
        }
    }

    /**
     * Where the board is written, or undefined when it is not: ephemeral, or its property is gone (the map-storage
     * deleted its file when the map was edited). Read from the map each time, since the map editor can change it
     * while the board is open.
     */
    private storedAt(board: Whiteboard): WhiteboardStorageKey | undefined {
        const property = this.findWhiteboard(board.areaId, board.propertyId)?.property;
        return property === undefined || property.ephemeral === true
            ? undefined
            : this.storageKey(board.areaId, board.propertyId);
    }

    private storageKey(areaId: string, propertyId: string): WhiteboardStorageKey | undefined {
        return this.room.wamUrl === undefined ? undefined : { wamUrl: this.room.wamUrl, areaId, propertyId };
    }

    private sendParticipants(board: Whiteboard): void {
        const participants = [...board.participants.values()].map(({ user }) => ({
            userId: user.id,
            name: user.name,
            uuid: user.uuid,
        }));
        for (const participant of board.participants.values()) {
            this.send(board, participant.user, { $case: "participants", participants: { participants } });
        }
    }

    private broadcast(board: Whiteboard, sender: User, payload: ServerPayload): void {
        for (const participant of board.participants.values()) {
            if (participant.user !== sender) {
                this.send(board, participant.user, payload);
            }
        }
    }

    private send(board: Whiteboard, user: User, payload: ServerPayload): void {
        user.emitInBatch({
            message: {
                $case: "whiteboardServerMessage",
                whiteboardServerMessage: { areaId: board.areaId, propertyId: board.propertyId, message: payload },
            },
        });
    }

    private static key(areaId: string, propertyId: string): BoardKey {
        return `${areaId}::${propertyId}`;
    }

    private static joinKey(areaId: string, propertyId: string, user: User): JoinKey {
        return `${WhiteboardManager.key(areaId, propertyId)}::${user.id}`;
    }
}
