import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    AvailabilityStatus,
    GroupLeftZoneMessage,
    GroupUpdateZoneMessage,
    PlayerDetailsUpdatedMessage,
    PositionMessage_Direction,
    PusherToFrontWebSocketMessage,
    type SubMessage,
    UserJoinedMessage,
    UserJoinedZoneMessage,
    UserLeftZoneMessage,
    UserMovedMessage,
} from "@workadventure/messages";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

import { SocketManager } from "../../src/pusher/services/SocketManager";
import { PusherWebSocket, type RawSocket } from "../../src/pusher/services/PusherWebSocket";
import { Zone } from "../../src/pusher/models/Zone";

const MOVER_ID = 7;

/** A socket that watches a zone, and the frames its uWS transport was handed. */
function watcher(userId: number) {
    const sent: Uint8Array[] = [];
    const userData = {
        userId,
        userUuid: `uuid-${userId}`,
        tabId: `tab-${userId}`,
        connectionId: `connection-${userId}`,
        listenedZones: new Set<string>(),
    };
    const raw = {
        send: vi.fn((payload: Uint8Array) => {
            sent.push(payload);
            return 1;
        }),
        ping: vi.fn().mockReturnValue(1),
        end: vi.fn(),
        getBufferedAmount: vi.fn().mockReturnValue(0),
        getUserData: vi.fn().mockReturnValue(userData),
    };
    return { socket: new PusherWebSocket(raw as unknown as RawSocket), sent };
}

type Watcher = ReturnType<typeof watcher>;

/** The sub-messages of a batch frame, in order. */
function subMessagesOf(frame: Uint8Array): SubMessage[] {
    const message = PusherToFrontWebSocketMessage.decode(frame).message?.message;
    if (message?.$case !== "batchMessage") {
        throw new Error(`expected a batch, got ${message?.$case}`);
    }
    return message.batchMessage.payload;
}

/** The sub-message cases of a frame, in order. */
function casesOf(frame: Uint8Array): string[] {
    return subMessagesOf(frame).map((subMessage) => subMessage.message?.$case ?? "");
}

function userJoins(userId: number, x: number, y: number): UserJoinedZoneMessage {
    return UserJoinedZoneMessage.fromPartial({
        userId,
        userUuid: `uuid-${userId}`,
        name: `user ${userId}`,
        characterTextures: [{ id: "male1", url: "resources/customisation/character_layer/male1.png" }],
        position: { x, y, direction: PositionMessage_Direction.DOWN, moving: false },
        availabilityStatus: AvailabilityStatus.ONLINE,
        visitCardUrl: "https://card.test/u",
        variables: { mood: "calm" },
        outlineColor: 0xff8800,
        hasOutline: true,
    });
}

function userMoves(userId: number, x: number, y: number, direction: PositionMessage_Direction, moving: boolean) {
    return UserMovedMessage.fromPartial({ userId, position: { x, y, direction, moving } });
}

function group(groupId: number, x: number, userIds: number[]): GroupUpdateZoneMessage {
    return GroupUpdateZoneMessage.fromPartial({
        groupId,
        position: { x, y: 100 },
        groupSize: userIds.length,
        locked: false,
        userIds,
    });
}

function detailsUpdate(userId: number): PlayerDetailsUpdatedMessage {
    return PlayerDetailsUpdatedMessage.fromPartial({
        userId,
        details: {
            availabilityStatus: AvailabilityStatus.BUSY,
            setVariable: { name: "mood", value: "busy", public: true },
        },
    });
}

/**
 * A zone with the real SocketManager as its listener, as the pusher has it, and two sockets that watch it.
 * The user 7 is the mover; it never watches the zone.
 */
function zoneWithTwoWatchers() {
    const zone = new Zone(new SocketManager(), 0, 0);
    const first = watcher(1);
    const second = watcher(2);
    zone.startListening(first.socket);
    zone.startListening(second.socket);
    return { zone, first, second };
}

/** What a socket that starts watching the zone now is told about the state the zone has: its sub-messages, in order. */
function toldToALateWatcher(zone: Zone) {
    const late = watcher(3);
    zone.startListening(late.socket);
    late.socket.flushBatch();
    return subMessagesOf(late.sent[0]).map(({ message }) => message);
}

/**
 * A fixed sequence of zone events: a user joins, moves and changes its details,
 * a group is created, moved, given new users and updated again, a socket starts watching late, and
 * everything leaves. Returns the watchers; each flush closes one frame.
 */
function replayZoneEvents() {
    const { zone, first, second } = zoneWithTwoWatchers();
    const flush = (...watchers: Watcher[]) => watchers.forEach(({ socket }) => socket.flushBatch());

    // Frame 1 of the two first watchers: the user joins and moves twice.
    zone.handleUserJoinedZone(userJoins(MOVER_ID, 10, 20));
    zone.handleUserMoved(userMoves(MOVER_ID, 30, 20, PositionMessage_Direction.RIGHT, true));
    zone.handleUserMoved(userMoves(MOVER_ID, 50, 20, PositionMessage_Direction.RIGHT, true));
    flush(first, second);

    // Frame 2: messages that are not shared (details, emote) between two that are.
    zone.handlePlayerDetailsUpdated(detailsUpdate(MOVER_ID));
    zone.handleUserMoved(userMoves(MOVER_ID, 60, 20, PositionMessage_Direction.DOWN, false));
    zone.handleEmoteEvent({ actorUserId: MOVER_ID, emote: "👍" });
    zone.handleUserMoved(userMoves(MOVER_ID, 65, 20, PositionMessage_Direction.DOWN, false));
    flush(first, second);

    // Frame 3: a group is moved twice in one batch, then given users, then updated again.
    zone.handleGroupUpdateZone(group(3, 100, [7, 8]));
    zone.handleGroupUpdateZone(group(3, 110, [7, 8]));
    zone.handleGroupUsersUpdate({ groupId: 3, userIds: [7, 8, 9] });
    zone.handleGroupUpdateZone(group(3, 120, [7, 8, 9]));
    zone.handleGroupUpdateZone(group(4, 400, [20, 21]));
    flush(first, second);

    // A socket that starts watching now is told the current state: the user as it is after its moves and its
    // details update, and both groups.
    const late = watcher(3);
    zone.startListening(late.socket);
    flush(late);

    // Frame 4 of the first watchers, frame 2 of the late one: the user and a group leave.
    zone.handleUserLeftZone(UserLeftZoneMessage.fromPartial({ userId: MOVER_ID }));
    zone.handleGroupLeftZone(GroupLeftZoneMessage.fromPartial({ groupId: 3 }));
    flush(first, second, late);

    // The late socket stops watching: it is told the remaining group is gone.
    zone.stopListening(late.socket);
    flush(late);

    return { first, second, late };
}

describe("zone fan-out", () => {
    beforeEach(() => {
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("encodes a join and a move once, not once per watching socket", () => {
        const zone = new Zone(new SocketManager(), 0, 0);
        zone.handleUserJoinedZone(userJoins(MOVER_ID, 10, 20));
        const watchers = Array.from({ length: 200 }, (_, index) => watcher(100 + index));
        const userJoined = vi.spyOn(UserJoinedMessage, "encode");
        const userMoved = vi.spyOn(UserMovedMessage, "encode");

        for (const { socket } of watchers) {
            zone.startListening(socket);
        }
        zone.handleUserMoved(userMoves(MOVER_ID, 30, 20, PositionMessage_Direction.RIGHT, true));
        for (const { socket } of watchers) {
            socket.flushBatch();
        }

        for (const { sent } of watchers) {
            expect(sent.map(casesOf)).toEqual([["userJoinedMessage", "userMovedMessage"]]);
        }
        expect(userJoined).toHaveBeenCalledTimes(1);
        expect(userMoved).toHaveBeenCalledTimes(1);
    });

    it("keeps the order of the batch and the state a late watcher is told", () => {
        const { first, late } = replayZoneEvents();

        expect(first.sent.map(casesOf)).toEqual([
            ["userJoinedMessage", "userMovedMessage", "userMovedMessage"],
            ["playerDetailsUpdatedMessage", "userMovedMessage", "emoteEventMessage", "userMovedMessage"],
            [
                "groupUpdateMessage",
                "groupUpdateMessage",
                "groupUsersUpdateMessage",
                "groupUpdateMessage",
                "groupUpdateMessage",
            ],
            ["userLeftMessage", "groupDeleteMessage"],
        ]);
        expect(late.sent.map(casesOf)).toEqual([
            ["userJoinedMessage", "groupUpdateMessage", "groupUpdateMessage"],
            ["userLeftMessage", "groupDeleteMessage"],
            ["groupDeleteMessage"],
        ]);

        const [lateJoin] = subMessagesOf(late.sent[0]);
        expect(lateJoin.message).toMatchObject({
            $case: "userJoinedMessage",
            userJoinedMessage: {
                userId: MOVER_ID,
                position: { x: 65, y: 20, moving: false },
                variables: { mood: "busy" },
                availabilityStatus: AvailabilityStatus.BUSY,
            },
        });
    });

    it("gives each user its own messages when several users move and leave in a row", () => {
        const { zone, first } = zoneWithTwoWatchers();
        zone.handleUserJoinedZone(userJoins(7, 10, 20));
        zone.handleUserJoinedZone(userJoins(8, 100, 200));
        first.socket.flushBatch();

        zone.handleUserMoved(userMoves(7, 11, 20, PositionMessage_Direction.DOWN, true));
        zone.handleUserMoved(userMoves(8, 101, 200, PositionMessage_Direction.DOWN, true));
        zone.handleUserMoved(userMoves(7, 12, 20, PositionMessage_Direction.DOWN, true));
        zone.handleUserLeftZone(UserLeftZoneMessage.fromPartial({ userId: 7 }));
        zone.handleUserLeftZone(UserLeftZoneMessage.fromPartial({ userId: 8 }));
        first.socket.flushBatch();

        expect(subMessagesOf(first.sent[1]).map(({ message }) => message)).toMatchObject([
            { $case: "userMovedMessage", userMovedMessage: { userId: 7, position: { x: 11 } } },
            { $case: "userMovedMessage", userMovedMessage: { userId: 8, position: { x: 101 } } },
            { $case: "userMovedMessage", userMovedMessage: { userId: 7, position: { x: 12 } } },
            { $case: "userLeftMessage", userLeftMessage: { userId: 7 } },
            { $case: "userLeftMessage", userLeftMessage: { userId: 8 } },
        ]);
    });

    it("sends the variables a user joined with, then the change that follows, when a variable changes before the batch is sent", () => {
        const { zone, first } = zoneWithTwoWatchers();

        zone.handleUserJoinedZone(userJoins(MOVER_ID, 10, 20));
        zone.handlePlayerDetailsUpdated(detailsUpdate(MOVER_ID));
        first.socket.flushBatch();

        const [joined, details] = subMessagesOf(first.sent[0]);
        expect(joined.message).toMatchObject({
            $case: "userJoinedMessage",
            userJoinedMessage: { variables: { mood: "calm" } },
        });
        expect(details.message).toMatchObject({
            $case: "playerDetailsUpdatedMessage",
            playerDetailsUpdatedMessage: { details: { setVariable: { name: "mood", value: "busy" } } },
        });
    });

    // The tests below pin, one by one, the drops of a cached sub-message. In each, a watcher already sees the zone, so
    // the sub-message was built and encoded when the event reached it; the late watcher then proves it was dropped.
    it("tells a late watcher the position a user moved to, when no details changed after the join", () => {
        const { zone, first } = zoneWithTwoWatchers();
        zone.handleUserJoinedZone(userJoins(MOVER_ID, 10, 20));
        first.socket.flushBatch();

        zone.handleUserMoved(userMoves(MOVER_ID, 30, 20, PositionMessage_Direction.RIGHT, true));

        expect(toldToALateWatcher(zone)).toMatchObject([
            {
                $case: "userJoinedMessage",
                userJoinedMessage: { userId: MOVER_ID, position: { x: 30, y: 20, moving: true } },
            },
        ]);
    });

    it("tells a late watcher the variables and the availability a user has now, when it did not move after the change", () => {
        const { zone, first } = zoneWithTwoWatchers();
        zone.handleUserJoinedZone(userJoins(MOVER_ID, 10, 20));
        first.socket.flushBatch();

        zone.handlePlayerDetailsUpdated(detailsUpdate(MOVER_ID));

        expect(toldToALateWatcher(zone)).toMatchObject([
            {
                $case: "userJoinedMessage",
                userJoinedMessage: {
                    userId: MOVER_ID,
                    position: { x: 10, y: 20 },
                    variables: { mood: "busy" },
                    availabilityStatus: AvailabilityStatus.BUSY,
                },
            },
        ]);
    });

    it("omits a cleared public variable from later join snapshots", () => {
        const { zone } = zoneWithTwoWatchers();
        zone.handleUserJoinedZone(userJoins(MOVER_ID, 10, 20));
        zone.handlePlayerDetailsUpdated(
            PlayerDetailsUpdatedMessage.fromPartial({
                userId: MOVER_ID,
                details: { setVariable: { name: "mood", value: "", public: true } },
            }),
        );
        const [joined] = toldToALateWatcher(zone);
        if (joined?.$case !== "userJoinedMessage") throw new Error("Missing join snapshot");
        expect(joined.userJoinedMessage.variables).toEqual({});
    });

    it("restores active speech after the cached join until an explicit stop", () => {
        const { zone } = zoneWithTwoWatchers();
        zone.handleUserJoinedZone(userJoins(MOVER_ID, 10, 20));
        const voice = (showVoiceIndicator: boolean) =>
            PlayerDetailsUpdatedMessage.fromPartial({ userId: MOVER_ID, details: { showVoiceIndicator } });
        zone.handlePlayerDetailsUpdated(voice(true));
        zone.handlePlayerDetailsUpdated(detailsUpdate(MOVER_ID));
        expect(toldToALateWatcher(zone)).toMatchObject([
            { $case: "userJoinedMessage" },
            { $case: "playerDetailsUpdatedMessage", playerDetailsUpdatedMessage: voice(true) },
        ]);

        zone.handlePlayerDetailsUpdated(voice(false));
        expect(toldToALateWatcher(zone)).toMatchObject([{ $case: "userJoinedMessage" }]);
    });

    it("tells a late watcher the position a group was moved to by the second update of it", () => {
        const { zone, first } = zoneWithTwoWatchers();
        zone.handleGroupUpdateZone(group(3, 100, [7, 8]));
        first.socket.flushBatch();

        zone.handleGroupUpdateZone(group(3, 110, [7, 8]));

        expect(toldToALateWatcher(zone)).toMatchObject([
            { $case: "groupUpdateMessage", groupUpdateMessage: { groupId: 3, position: { x: 110, y: 100 } } },
        ]);
    });

    it("tells a late watcher the users a group has now, and a watcher each change of them", () => {
        const { zone, first } = zoneWithTwoWatchers();
        zone.handleGroupUpdateZone(group(3, 100, [7, 8]));
        first.socket.flushBatch();

        zone.handleGroupUsersUpdate({ groupId: 3, userIds: [7, 8, 9] });
        first.socket.flushBatch();

        expect(toldToALateWatcher(zone)).toMatchObject([
            { $case: "groupUpdateMessage", groupUpdateMessage: { groupId: 3, userIds: [7, 8, 9] } },
        ]);

        zone.handleGroupUsersUpdate({ groupId: 3, userIds: [7, 9] });
        first.socket.flushBatch();

        expect(first.sent.map(casesOf)).toEqual([
            ["groupUpdateMessage"],
            ["groupUsersUpdateMessage"],
            ["groupUsersUpdateMessage"],
        ]);
        expect(subMessagesOf(first.sent[2])[0].message).toMatchObject({
            $case: "groupUsersUpdateMessage",
            groupUsersUpdateMessage: { groupId: 3, userIds: [7, 9] },
        });
    });

    it("clears the queued batch even if encoding throws during flushBatch", () => {
        const client = watcher(1);

        client.socket.emitInBatch({ message: { $case: "userLeftMessage", userLeftMessage: { userId: Number.NaN } } });
        expect(() => client.socket.flushBatch()).toThrow();

        client.socket.emitInBatch({ message: { $case: "userLeftMessage", userLeftMessage: { userId: 7 } } });
        client.socket.flushBatch();

        expect(client.sent).toHaveLength(1);
        expect(PusherToFrontWebSocketMessage.decode(client.sent[0]).nonce).toBe(1);
        expect(subMessagesOf(client.sent[0]).map(({ message }) => message)).toEqual([
            { $case: "userLeftMessage", userLeftMessage: { userId: 7 } },
        ]);
    });
});
