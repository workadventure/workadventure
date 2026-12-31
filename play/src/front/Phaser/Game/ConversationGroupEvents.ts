import { Queue } from "queue-typescript";
import type {
    GroupCreatedUpdatedMessageInterface,
    GroupUsersUpdateMessageInterface,
} from "../../Connection/ConnexionModels";
import { currentPlayerGroupIdStore, currentPlayerGroupLockStateStore } from "../../Stores/CurrentPlayerGroupStore";

type GroupEvent =
    | { type: "GroupCreatedUpdatedEvent"; event: GroupCreatedUpdatedMessageInterface }
    | { type: "GroupUsersUpdatedEvent"; event: GroupUsersUpdateMessageInterface }
    | { type: "DeleteGroupEvent"; groupId: number };

/** Hidden tabs may never render a frame. Apply membership on receipt and queue only sprite work. */
export class ConversationGroupEvents {
    private pending = new Queue<GroupEvent>();
    private groupId?: number;

    constructor(private readonly onMembersChanged?: (members: readonly number[]) => void) {}

    get currentGroupId(): number | undefined {
        return this.groupId;
    }

    receive(message: GroupEvent, userId?: number): void {
        this.pending.enqueue(message);
        if (message.type === "DeleteGroupEvent") {
            this.leave(message.groupId);
            return;
        }
        const { groupId, userIds } = message.event;
        if (userId === undefined || !userIds.includes(userId)) {
            this.leave(groupId);
            return;
        }
        if (this.groupId !== groupId) {
            this.groupId = groupId;
            currentPlayerGroupLockStateStore.set(undefined);
            currentPlayerGroupIdStore.set(groupId);
        }
        this.onMembersChanged?.(userIds);
        if (message.type === "GroupCreatedUpdatedEvent") {
            currentPlayerGroupLockStateStore.set(message.event.locked);
        }
    }

    private leave(groupId: number): void {
        if (this.groupId !== groupId) return;
        this.groupId = undefined;
        currentPlayerGroupLockStateStore.set(undefined);
        currentPlayerGroupIdStore.set(undefined);
        this.onMembersChanged?.([]);
    }

    next(): GroupEvent | undefined {
        return this.pending.length ? this.pending.dequeue() : undefined;
    }

    reset(): void {
        if (this.groupId !== undefined) this.leave(this.groupId);
        this.pending = new Queue<GroupEvent>();
    }
}
