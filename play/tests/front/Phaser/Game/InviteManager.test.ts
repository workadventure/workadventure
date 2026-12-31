import { Subject } from "rxjs";
import { get } from "svelte/store";
import { describe, expect, it, vi } from "vitest";
import type {
    MeetingInvitationRequestClosedMessage,
    MeetingInvitationRequestReceivedMessage,
} from "@workadventure/messages";
import type { RoomConnection } from "../../../../src/front/Connection/RoomConnection";
import { InviteManager } from "../../../../src/front/Phaser/Game/InviteManager";
import { meetingInvitationRequestStore } from "../../../../src/front/Stores/MeetingInvitationStore";

vi.mock("../../../../src/front/Phaser/Game/GameManager", () => ({
    gameManager: { getCurrentGameScene: () => undefined },
}));
vi.mock("../../../../src/front/Stores/ToastStoreSingleton", () => ({ toastStore: { addToast: vi.fn() } }));
vi.mock("../../../../src/front/Administration/AnalyticsClient", () => ({
    analyticsClient: { trackAdminEvent: vi.fn() },
}));
vi.mock("../../../../src/front/Onboarding/OnboardingAnchors", () => ({ anchorUsed: { next: vi.fn() } }));
vi.mock("../../../../src/front/Components/MeetingInvitation/MeetingInvitationDeclinedToast.svelte", () => ({
    default: {},
}));
vi.mock("../../../../src/front/Components/MeetingInvitation/MeetingInvitationAcceptToast.svelte", () => ({
    default: {},
}));
vi.mock("../../../../src/front/Components/MeetingInvitation/MeetingInvitationLimitToast.svelte", () => ({
    default: {},
}));

function setup() {
    const received = new Subject<MeetingInvitationRequestReceivedMessage>();
    const closed = new Subject<MeetingInvitationRequestClosedMessage>();
    const connection = {
        meetingInvitationRequestReceivedStream: received,
        meetingInvitationRequestClosedStream: closed,
        meetingInvitationResponseReceivedStream: new Subject(),
        meetingInvitationRequestTooHighStream: new Subject(),
        userLeftMessageStream: new Subject(),
        isAdmin: () => false,
        emitMeetingInvitationRequest: vi.fn(),
        emitMeetingInvitationResponse: vi.fn(),
        emitAskPosition: vi.fn(),
    };
    const manager = new InviteManager(connection as unknown as RoomConnection);
    return { received, closed, connection, manager };
}

describe("meeting invitation identity", () => {
    const request = { senderUserUuid: "alice", senderName: "Alice", senderPlayUri: "office", senderUserId: 7 };

    it("shares the recipient limit across invitations with and without a player ID", () => {
        const { connection, manager } = setup();
        expect(manager.requestMeetingInvitation("alice", 7)).toBe(true);
        expect(manager.requestMeetingInvitation("alice")).toBe(true);
        expect(manager.requestMeetingInvitation("alice", 8)).toBe(true);
        expect(manager.requestMeetingInvitation("alice")).toBe(false);
        expect(connection.emitMeetingInvitationRequest).toHaveBeenCalledTimes(3);
        manager.close();
    });

    it("ignores stale clicks and close messages and accepts the current invitation only once", () => {
        const { received, closed, connection, manager } = setup();
        const old = { ...request, invitationId: "old" };
        const current = { ...request, invitationId: "current" };
        received.next(old);
        received.next(current);
        manager.respond(old, true);
        closed.next({ invitationId: "old" });
        expect(get(meetingInvitationRequestStore)).toBe(current);
        manager.respond(current, true);
        manager.respond(current, false);
        expect(connection.emitMeetingInvitationResponse.mock.calls).toEqual([[true, "alice", "current"]]);
        expect(connection.emitAskPosition).not.toHaveBeenCalled();
        expect(get(meetingInvitationRequestStore)).toBeNull();
        manager.close();
    });

    it("keeps a tagged invitation when its sender leaves the viewport until the server closes it", () => {
        const { received, closed, connection, manager } = setup();
        const current = { ...request, invitationId: "current" };
        received.next(current);
        connection.userLeftMessageStream.next({ userId: request.senderUserId });
        expect(get(meetingInvitationRequestStore)).toBe(current);
        closed.next({ invitationId: "current" });
        expect(get(meetingInvitationRequestStore)).toBeNull();
        received.next(request);
        connection.userLeftMessageStream.next({ userId: request.senderUserId });
        expect(get(meetingInvitationRequestStore)).toBeNull();
        manager.close();
    });

    it("requests movement separately only when a legacy server sends no ID", () => {
        const { received, connection, manager } = setup();
        received.next(request);
        manager.respond(request, true);
        expect(connection.emitAskPosition).toHaveBeenCalledWith("alice", "office", 0, 7);
        manager.close();
    });

    it("declines without moving and handles legacy invitations without an ID", () => {
        const { received, closed, connection, manager } = setup();
        received.next(request);
        closed.next({});
        expect(get(meetingInvitationRequestStore)).toBeNull();
        const current = { ...request, invitationId: "second" };
        received.next(current);
        manager.respond(current, false);
        expect(connection.emitMeetingInvitationResponse).toHaveBeenCalledWith(false, "alice", "second");
        expect(connection.emitAskPosition).not.toHaveBeenCalled();
        manager.close();
    });
});
