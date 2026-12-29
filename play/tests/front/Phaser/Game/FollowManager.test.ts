import { Subject } from "rxjs";
import { get } from "svelte/store";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RoomConnection } from "../../../../src/front/Connection/RoomConnection";
import { ConversationGroupEvents } from "../../../../src/front/Phaser/Game/ConversationGroupEvents";
import { FollowManager } from "../../../../src/front/Phaser/Game/FollowManager";
import type { RemotePlayersRepository } from "../../../../src/front/Phaser/Game/RemotePlayersRepository";
import { followStateStore, followUsersStore } from "../../../../src/front/Stores/FollowStore";
import { popupStore } from "../../../../src/front/Stores/PopupStore";

vi.mock("../../../../src/front/Phaser/Game/GameManager", () => ({ gameManager: {} }));
vi.mock("../../../../src/front/Components/PopUp/PopUpFollow.svelte", () => ({ default: vi.fn() }));
vi.mock("../../../../src/front/Connection/LocalUserStore", () => ({
    localUserStore: { getIgnoreFollowRequests: () => false },
}));
vi.mock("../../../../src/front/Api/IframeListener", () => ({
    iframeListener: { registerAnswerer: vi.fn(), unregisterAnswerer: vi.fn(), sendUnfollowedEvent: vi.fn() },
}));

const connection = {
    followRequestMessageStream: new Subject<{ leader: number; forceFollow?: boolean }>(),
    followConfirmationMessageStream: new Subject(),
    followAbortMessageStream: new Subject<{ leader: number; follower: number }>(),
    emitFollowConfirmation: vi.fn(),
    emitFollowAbort: vi.fn(),
    getUserId: () => 1,
};
let manager: FollowManager;
const groups = new ConversationGroupEvents((members) => manager.onGroupMembersChanged(members));

function invite() {
    manager = new FollowManager(
        connection as unknown as RoomConnection,
        {
            getPlayers: () => new Map([[2, { availabilityStatus: 0 }]]),
        } as unknown as RemotePlayersRepository,
    );
    groups.receive({ type: "GroupUsersUpdatedEvent", event: { groupId: 7, userIds: [1, 2, 3] } }, 1);
    connection.followRequestMessageStream.next({ leader: 2 });
    expect(popupStore.hasPopup("popupFollow")).toBe(true);
}

describe("follow invitations", () => {
    afterEach(() => {
        groups.reset();
        manager.close();
    });

    it.each([
        [1, 3],
        [2, 3],
    ])("dismisses the request when only %i and %i remain", (a, b) => {
        invite();
        groups.receive({ type: "GroupUsersUpdatedEvent", event: { groupId: 7, userIds: [a, b] } }, 1);
        expect(get(followStateStore)).toBe("off");
        expect(popupStore.hasPopup("popupFollow")).toBe(false);
    });

    it("only dismisses a pending request for the current bubble", () => {
        invite();
        groups.receive({ type: "DeleteGroupEvent", groupId: 9 });
        expect(get(followStateStore)).toBe("requesting");
        groups.receive({ type: "DeleteGroupEvent", groupId: 7 });
        expect(get(followStateStore)).toBe("off");
    });

    it("dismisses only the current leader's cancellation", () => {
        invite();
        connection.followAbortMessageStream.next({ leader: 3, follower: 0 });
        expect(get(followStateStore)).toBe("requesting");
        connection.followAbortMessageStream.next({ leader: 2, follower: 0 });
        expect(get(followStateStore)).toBe("off");
    });

    it("keeps the leader controls visible while a second follower remains", () => {
        invite();
        followUsersStore.stopFollowing();
        followUsersStore.addFollower(2);
        followUsersStore.addFollower(3);
        connection.followAbortMessageStream.next({ leader: 1, follower: 2 });
        expect(get(followUsersStore)).toEqual([3]);
        expect(popupStore.hasPopup("popupFollow")).toBe(true);
    });

    it("keeps a scripted follow across bubble loss and late cancellation by another leader", () => {
        invite();
        connection.followRequestMessageStream.next({ leader: 3, forceFollow: true });
        groups.receive({ type: "DeleteGroupEvent", groupId: 7 });
        connection.followAbortMessageStream.next({ leader: 2, follower: 0 });
        expect(get(followUsersStore)).toEqual([3]);
        expect(get(followStateStore)).toBe("active");
        expect(popupStore.hasPopup("popupFollow")).toBe(true);
        connection.followAbortMessageStream.next({ leader: 3, follower: 1 });
        expect(get(followStateStore)).toBe("off");
    });
});
