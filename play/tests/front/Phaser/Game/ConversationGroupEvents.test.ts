import { get } from "svelte/store";
import { afterEach, describe, expect, it } from "vitest";
import { ConversationGroupEvents } from "../../../../src/front/Phaser/Game/ConversationGroupEvents";
import {
    currentPlayerGroupIdStore,
    currentPlayerGroupLockStateStore,
} from "../../../../src/front/Stores/CurrentPlayerGroupStore";

const events = new ConversationGroupEvents();
const locked = {
    type: "GroupCreatedUpdatedEvent" as const,
    event: { groupId: 7, userIds: [1, 2, 3], position: { x: 20, y: 40 }, locked: true },
};

function expectMembership(id?: number, locked?: boolean) {
    expect(events.currentGroupId).toBe(id);
    expect(get(currentPlayerGroupIdStore)).toBe(id);
    expect(get(currentPlayerGroupLockStateStore)).toBe(locked);
}

describe("conversation membership between frames", () => {
    afterEach(() => events.reset());

    it.each([1, 2, 3])("keeps only the remaining members locked for player %i", (player) => {
        events.receive(locked, player);
        expectMembership(7, true);
        events.receive({ type: "GroupUsersUpdatedEvent", event: { groupId: 7, userIds: [2, 3] } }, player);
        const check = () => (player === 1 ? expectMembership() : expectMembership(7, true));
        check();
        expect(events.next()).toBe(locked);
        check();
        expect(events.next()?.type).toBe("GroupUsersUpdatedEvent");
        expect(events.next()).toBeUndefined();
        check();
    });

    it("clears the old lock on a group change and ignores late deletes of the old group", () => {
        events.receive(locked, 1);
        events.receive({ type: "GroupUsersUpdatedEvent", event: { groupId: 8, userIds: [1, 4] } }, 1);
        events.receive({ type: "DeleteGroupEvent", groupId: 7 });
        expectMembership(8);
        events.receive({ type: "DeleteGroupEvent", groupId: 8 });
        expectMembership();
    });

    it("discards pending sprites and membership on scene shutdown without a frame", () => {
        events.receive(locked, 1);
        events.reset();
        expectMembership();
        expect(events.next()).toBeUndefined();
    });
});
