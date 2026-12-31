/* eslint-disable @typescript-eslint/no-unused-vars */
import { EventEmitter } from "events";
import { setImmediate } from "node:timers/promises";
import { RoomManagerService } from "@workadventure/messages/src/ts-proto-generated/services";
import { describe, expect, it, vi } from "vitest";
import {
    AvailabilityStatus,
    JoinRoomMessage,
    LockGroupPromptMessage,
    PositionMessage_Direction,
    RoomJoinedMessage,
    SetPlayerDetailsMessage,
} from "@workadventure/messages";
import { LocalUrlError } from "@workadventure/map-editor/src/LocalUrlError";
import { mapFetcher } from "@workadventure/map-editor/src/MapFetcher";
import * as environment from "../src/Enum/EnvironmentVariable";
import type { ConnectCallback, DisconnectCallback } from "../src/Model/GameRoom";
import { GameRoom } from "../src/Model/GameRoom";
import { Point } from "../src/Model/Websocket/MessageUserPosition";
import { Group } from "../src/Model/Group";
import type { User, UserSocket } from "../src/Model/User";
import { roomManager, type EventSocket, type RoomSocket, type VariableSocket } from "../src/RoomManager";
import * as repositories from "../src/Services/PlayersRepository/PlayersVariablesRepository";
import { SocketManager, socketManager } from "../src/Services/SocketManager";
import type { EmoteCallback, ZonePosition } from "../src/Model/Zone";

function createMockUser(userId: number): User {
    return {
        userId,
    } as unknown as User;
}

function createMockUserSocket() {
    const write = vi.fn().mockReturnValue(true);
    const end = vi.fn();

    return {
        socket: {
            write,
            end,
        } as unknown as UserSocket,
        write,
        end,
    };
}

function createJoinRoomMessage(uuid: string, x: number, y: number, tabId?: string): JoinRoomMessage {
    return JoinRoomMessage.fromPartial({
        userUuid: uuid,
        IPAddress: "10.0.0.2",
        name: "foo",
        positionMessage: {
            x,
            y,
            direction: PositionMessage_Direction.DOWN,
            moving: false,
        },
        tabId,
    } as const);
}

function flushPendingMessages(user: User): void {
    user.write({
        $case: "roomJoinedMessage",
        roomJoinedMessage: RoomJoinedMessage.fromPartial({
            currentUserId: user.id,
        }),
    });
}

function isServerMessageChunk(chunk: unknown): chunk is { message: { $case: string } } {
    return typeof chunk === "object" && chunk !== null && "message" in chunk;
}

function getWrittenMessageCases(socket: ReturnType<typeof createMockUserSocket>): string[] {
    return socket.write.mock.calls
        .map((call): unknown => call[0])
        .filter(isServerMessageChunk)
        .map((chunk) => chunk.message.$case);
}

const emote: EmoteCallback = (emoteEventMessage, listener): void => {};

const ROOM_URL = "https://play.workadventu.re/_/global/localhost/test.json";

function createMockVariableSocket(name: string) {
    const write = vi.fn<(value: unknown) => boolean>().mockReturnValue(true);
    const end = vi.fn();

    return {
        socket: {
            request: { name, room: ROOM_URL },
            write: (bytes: Buffer) => write(RoomManagerService.listenVariable.responseDeserialize(bytes)),
            end,
        } as unknown as VariableSocket,
        write,
        end,
    };
}

function createWorld(roomUrl = ROOM_URL, minDistance = 160, radius = 160): Promise<GameRoom> {
    return GameRoom.create(
        roomUrl,
        () => {},
        () => {},
        minDistance,
        radius,
        () => {},
        () => {},
        () => {},
        emote,
        () => {},
        () => {},
        () => {},
    );
}

describe("GameRoom", () => {
    it("charges invitation quota only when another tab is present in the room", async () => {
        const room = await createWorld();
        const socket = createMockUserSocket();
        const sender = await room.join(socket.socket, createJoinRoomMessage("alice", 100, 100));
        flushPendingMessages(sender);
        const invite = (receiverUserUuid: string) =>
            socketManager.handleMeetingInvitationRequestMessage(room, sender, { receiverUserUuid });
        for (let i = 0; i < 4; i++) {
            invite("alice");
            invite("bob");
        }
        const target = createMockUserSocket();
        const bob = await room.join(target.socket, createJoinRoomMessage("bob", 500, 100));
        flushPendingMessages(bob);
        for (let i = 0; i < 3; i++) invite("bob");
        expect(getWrittenMessageCases(socket)).not.toContain("meetingInvitationRequestTooHighMessage");
        expect(
            getWrittenMessageCases(target).filter((kind) => kind === "meetingInvitationRequestReceivedMessage"),
        ).toHaveLength(3);
        invite("bob");
        expect(getWrittenMessageCases(socket)).toContain("meetingInvitationRequestTooHighMessage");
    });

    it("closes an invitation on both remote tabs only when its sending tab leaves", async () => {
        const room = await createWorld();
        const sender = await room.join(
            createMockUserSocket().socket,
            createJoinRoomMessage("alice", 5000, 100, "sender"),
        );
        const sibling = await room.join(
            createMockUserSocket().socket,
            createJoinRoomMessage("alice", 9000, 100, "other"),
        );
        const first = createMockUserSocket();
        const second = createMockUserSocket();
        const bob = await room.join(first.socket, createJoinRoomMessage("bob", 100, 100, "first"));
        const other = await room.join(second.socket, createJoinRoomMessage("bob", 2000, 100, "second"));
        for (const user of [sender, sibling, bob, other]) flushPendingMessages(user);
        const invitationId = room.meetingInvitations.create(sender, "bob", room.getUsersByUuid("bob"));
        expect(invitationId).toBeDefined();
        room.leave(sibling);
        for (const socket of [first, second])
            expect(getWrittenMessageCases(socket)).not.toContain("meetingInvitationRequestClosedMessage");
        room.leave(sender);
        for (const socket of [first, second]) {
            expect(socket.write.mock.calls.map((call): unknown => call[0])).toContainEqual({
                message: {
                    $case: "meetingInvitationRequestClosedMessage",
                    meetingInvitationRequestClosedMessage: { invitationId },
                },
            });
        }
    });

    it.each(["leader", "follower", "leave", "handoff"])("ends distant audio on %s without a move", async (action) => {
        const world = await createWorld(ROOM_URL, 48, 64);
        const socket = createMockUserSocket();
        const leader = await world.join(socket.socket, createJoinRoomMessage("1", 100, 100));
        const follower = await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 130, 100));
        const other =
            action === "leave" || action === "handoff"
                ? await world.join(createMockUserSocket().socket, createJoinRoomMessage("3", 120, 100))
                : undefined;
        flushPendingMessages(leader);
        leader.addFollower(follower);
        world.updatePosition(follower, new Point(500, 100));
        expect(follower.group).toBeDefined();
        if (action === "leave") {
            world.leave(leader);
        } else if (other) {
            const confirmation = { leader: other.id, follower: leader.id };
            socketManager.handleFollowConfirmationMessage(world, leader, confirmation);
            expect(leader.group).toBe(other.group);
            expect(leader.following).toBe(other);
            expect(getWrittenMessageCases(socket)).toContain("followAbortMessage");
        } else {
            const sender = action === "leader" ? leader : follower;
            socketManager.handleFollowAbortMessage(world, sender, { leader: leader.id, follower: follower.id });
        }
        expect(follower.group?.getId()).toBeUndefined();
        expect(follower.following).toBeUndefined();
    });

    it("does not create a solo bubble for a leader whose follower is silent", async () => {
        const world = await createWorld(ROOM_URL, 48, 64);
        const leader = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", 100, 100));
        const follower = await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 130, 100));
        const other = await world.join(createMockUserSocket().socket, createJoinRoomMessage("3", 120, 100));
        world.confirmFollow(follower, leader);
        world.updatePlayerDetails(
            follower,
            SetPlayerDetailsMessage.fromPartial({ availabilityStatus: AvailabilityStatus.DO_NOT_DISTURB }),
        );
        expect(leader.group).toBeDefined();
        world.updatePosition(leader, new Point(500, 100));
        expect(leader.group?.getId()).toBeUndefined();
        expect(other.group?.getId()).toBeUndefined();
        expect(follower.following).toBe(leader);
    });

    it("reveals a hidden bubble when both former participants fit around the new center", async () => {
        const world = await createWorld(ROOM_URL, 48, 64);
        const leader = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", 100, 100));
        const follower = await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 130, 100));
        world.confirmFollow(follower, leader);
        world.updatePosition(follower, new Point(200, 100));
        expect(follower.group?.getOutOfBounds).toBe(true);
        world.abortFollow(follower, leader);
        expect(follower.group?.getOutOfBounds).toBe(false);
        expect(follower.group?.getPosition()).toEqual({ x: 150, y: 100 });
    });

    it("reports the manual follow recipients to the leader only", async () => {
        const world = await createWorld();
        const sender = createMockUserSocket();
        const recipient = createMockUserSocket();
        const leader = await world.join(sender.socket, createJoinRoomMessage("1", 100, 100));
        flushPendingMessages(leader);
        const request = { leader: leader.id, forceFollow: false };
        socketManager.handleFollowRequestMessage(leader, request);
        expect(sender.write.mock.calls.map((call): unknown => call[0])).toContainEqual({
            message: { $case: "followRequestSentMessage", followRequestSentMessage: { userIds: [] } },
        });
        const follower = await world.join(recipient.socket, createJoinRoomMessage("2", 130, 100));
        flushPendingMessages(follower);
        socketManager.handleFollowRequestMessage(leader, request);
        expect(sender.write.mock.calls.map((call): unknown => call[0])).toContainEqual({
            message: { $case: "followRequestSentMessage", followRequestSentMessage: { userIds: [follower.id] } },
        });
        expect(getWrittenMessageCases(recipient)).toContain("followRequestMessage");
        expect(getWrittenMessageCases(recipient)).not.toContain("followRequestSentMessage");
        socketManager.handleFollowRequestMessage(leader, { ...request, forceFollow: true });
        expect(getWrittenMessageCases(sender).filter((kind) => kind === "followRequestSentMessage")).toHaveLength(2);
    });

    it("confirms the same follower once", async () => {
        const world = await createWorld();
        const socket = createMockUserSocket();
        const leader = await world.join(socket.socket, createJoinRoomMessage("1", 100, 100));
        const follower = await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 130, 100));
        flushPendingMessages(leader);
        const message = { leader: leader.id, follower: follower.id };
        socketManager.handleFollowConfirmationMessage(world, follower, message);
        socketManager.handleFollowConfirmationMessage(world, follower, message);
        expect(getWrittenMessageCases(socket).filter((kind) => kind === "followConfirmationMessage")).toHaveLength(1);
    });

    it.each([120, 800])("ignores a late cancellation from the previous leader at x=%i", async (x) => {
        const world = await createWorld();
        const first = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", x, 100));
        const second = await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 100, 100));
        const client = createMockUserSocket();
        const follower = await world.join(client.socket, createJoinRoomMessage("3", 110, 100));
        flushPendingMessages(follower);
        first.addFollower(follower);
        socketManager.handleFollowConfirmationMessage(world, follower, { leader: second.id, follower: follower.id });
        expect(first.hasFollowers()).toBe(false);
        socketManager.handleFollowAbortMessage(world, follower, { leader: first.id, follower: follower.id });
        first.stopLeading();
        expect(follower.following).toBe(second);
        expect(second.hasFollowers()).toBe(true);
        expect(getWrittenMessageCases(client)).not.toContain("followAbortMessage");
    });

    it("cancels a follow request once per confirmed and pending player", async () => {
        const world = await createWorld();
        const leader = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", 100, 100));
        const confirmed = createMockUserSocket();
        const pending = createMockUserSocket();
        const follower = await world.join(confirmed.socket, createJoinRoomMessage("2", 110, 100));
        const other = await world.join(pending.socket, createJoinRoomMessage("3", 120, 100));
        for (const user of [leader, follower, other]) flushPendingMessages(user);
        leader.addFollower(follower);

        socketManager.handleFollowAbortMessage(world, leader, { leader: leader.id, follower: 0 });

        for (const socket of [confirmed, pending]) {
            expect(getWrittenMessageCases(socket).filter((kind) => kind === "followAbortMessage")).toHaveLength(1);
        }
        expect(follower.following).toBeUndefined();
    });

    it("limits world users to one origin or complete path prefix", async () => {
        const manager = new SocketManager();
        const members = await Promise.all(
            [
                ["play.test", "team", "alice"],
                ["play.test", "team-2", "bob"],
                ["play.test.extra", "team", "carol"],
                ["play.test:8443", "team", "dan"],
            ].map(async ([host, path, uuid]) => {
                const room = await manager.getOrCreateRoom(`https://${host}/_/${path}/localhost/test.json`);
                const user = await room.join(createMockUserSocket().socket, createJoinRoomMessage(uuid, 50, 50));
                return { room, user };
            }),
        );
        try {
            const users = (world: string) =>
                manager
                    .getWorldUsers(world)
                    .users.map((user) => user.uuid)
                    .sort();
            expect(users("https://play.test")).toEqual(["alice", "bob"]);
            expect(users("https://play.test/_/team")).toEqual(["alice"]);
            expect(users("https://play.test/_/team/")).toEqual(["alice"]);
            expect(users("https://play.test:8443")).toEqual(["dan"]);
            expect(users("")).toEqual([]);
            expect(users("https://")).toEqual([]);
        } finally {
            for (const { room, user } of members) room.leave(user);
        }
    });

    it("restores active speech when a zone is subscribed or entered", async () => {
        const manager = new SocketManager();
        const room = await manager.getOrCreateRoom(ROOM_URL);
        const user = await room.join(createMockUserSocket().socket, createJoinRoomMessage("speaker", 50, 50));
        room.updatePlayerDetails(user, SetPlayerDetailsMessage.fromPartial({ showVoiceIndicator: true }));
        room.updatePlayerDetails(user, SetPlayerDetailsMessage.fromPartial({ outlineColor: 42 }));

        const write = vi.fn();
        const listener = { write } as unknown as RoomSocket;
        const join = { message: { zoneMessage: { message: { $case: "userJoinedZoneMessage" } } } };
        const speech = {
            message: {
                zoneMessage: {
                    message: {
                        $case: "playerDetailsUpdatedMessage",
                        playerDetailsUpdatedMessage: { userId: user.id, details: { showVoiceIndicator: true } },
                    },
                },
            },
        };
        await manager.addZoneListener(listener, ROOM_URL, 0, 0);
        expect(write.mock.lastCall?.[0]).toMatchObject({ payload: [join, speech] });
        room.updatePosition(user, new Point(5000, 50, "right"));
        room.updatePosition(user, new Point(50, 50, "left"));
        expect(write.mock.lastCall?.[0]).toMatchObject({ payload: [join, speech] });

        await manager.removeZoneListener(listener, ROOM_URL, 0, 0);
        room.updatePlayerDetails(user, SetPlayerDetailsMessage.fromPartial({ showVoiceIndicator: false }));
        await manager.addZoneListener(listener, ROOM_URL, 0, 0);
        expect(write.mock.lastCall?.[0]).toMatchObject({ payload: [join] });
        await manager.removeZoneListener(listener, ROOM_URL, 0, 0);
        room.leave(user);
    });

    const worldKey = "pw_alice_|@|_https://play.test";
    const external = "https://play.test/_/global/maps.test/~/a.wam";
    it.each([
        ["https://play.test:443/~/a.wam", worldKey],
        ["https://play.test/base/~/maps/_/b.wam", worldKey],
        ["https://play.test:8443/~/a.wam", "pw_alice_|@|_https://play.test:8443"],
        [external, `pr_alice_|@|_${external}`],
    ])("uses the Rust player variable key for %s", async (url, key) => {
        const storage = vi
            .spyOn(environment, "PUBLIC_MAP_STORAGE_URL", "get")
            .mockReturnValue("https://storage.test/base/");
        const fetchWam = vi.spyOn(mapFetcher, "fetchWamFile").mockResolvedValue({
            version: "1",
            mapUrl: "map.tmj",
            entities: {},
            areas: [],
            entityCollections: [],
            settings: {},
        });
        const saveVariable = vi.fn();
        const repository = vi.spyOn(repositories, "getPlayersVariablesRepository").mockResolvedValue({
            loadVariables: (hash) =>
                Promise.resolve(new Map(hash === worldKey ? [["score", { value: "7", isPublic: false }]] : [])),
            saveVariable,
        });
        try {
            const room = await createWorld(url);
            const message = createJoinRoomMessage("alice", 50, 50);
            message.isLogged = true;
            const user = await room.join(createMockUserSocket().socket, message);
            const variables = user.getVariables();
            expect(variables.getVariables().get("score")?.value).toBe(key === worldKey ? "7" : undefined);
            await variables.saveWorldVariable("score", "8", true, undefined, true);
            expect(saveVariable.mock.lastCall?.[0]).toBe(key);
            expect(fetchWam).toHaveBeenCalledTimes(url === external ? 0 : 1);
            if (url !== external) {
                expect(fetchWam.mock.calls[0][2]).toBe("https://storage.test/base/");
                expect(fetchWam.mock.calls[0][0]).toBe("https://storage.test/base/" + url.split("/~/")[1]);
            }
        } finally {
            repository.mockRestore();
            fetchWam.mockRestore();
            storage.mockRestore();
        }
    });

    it.each([0, 1, 2])("respects MAX_PER_GROUP=%i when forming the first pair", async (capacity) => {
        const limit = vi.spyOn(environment, "MAX_PER_GROUP", "get").mockReturnValue(capacity);
        try {
            const world = await createWorld();
            const a = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", 100, 100));
            const b = await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 101, 100));
            expect(a.group !== undefined).toBe(capacity === 2);
            expect(b.group).toBe(a.group);
        } finally {
            limit.mockRestore();
        }
    });

    it("waits for both players to stop before opening a proximity conversation", async () => {
        const world = await createWorld();
        const a = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", 400, 100));
        const b = await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 700, 100));

        world.updatePosition(a, new Point(120, 100, "left", true));
        world.updatePosition(b, new Point(100, 100));
        expect(a.group).toBeUndefined();
        expect(b.group).toBeUndefined();

        world.updatePosition(a, new Point(120, 100));
        expect(a.group).toBeDefined();
        expect(b.group).toBe(a.group);
    });

    it("should connect user1 and user2", async () => {
        let connectCalledNumber = 0;
        const connect: ConnectCallback = (user: User, group: Group): void => {
            connectCalledNumber++;
        };
        const disconnect: DisconnectCallback = (user: User, group: Group): void => {};

        const world = await GameRoom.create(
            "https://play.workadventu.re/_/global/localhost/test.json",
            connect,
            disconnect,
            160,
            160,
            () => {},
            () => {},
            () => {},
            emote,
            () => {},
            () => {},
            () => {},
        );

        const user1Socket = createMockUserSocket();
        const user1 = await world.join(user1Socket.socket, createJoinRoomMessage("1", 100, 100));

        const user2Socket = createMockUserSocket();
        const user2 = await world.join(user2Socket.socket, createJoinRoomMessage("2", 500, 100));

        world.updatePosition(user2, new Point(261, 100));

        expect(connectCalledNumber).toBe(0);

        world.updatePosition(user2, new Point(101, 100));

        expect(connectCalledNumber).toBe(2);

        world.updatePosition(user2, new Point(102, 100));
        expect(connectCalledNumber).toBe(2);
    });

    it.each([0, 3200, -3200])("finds stationary neighbors after a bubble shifts at offset %i", async (offset) => {
        const world = await createWorld(ROOM_URL, 32, 48);
        const join = (id: string, x: number, y: number) =>
            world.join(createMockUserSocket().socket, createJoinRoomMessage(id, offset + x, offset + y));
        const alice = await join("1", 99, 100);
        const bob = await join("2", 101, 100);
        world.updatePlayerDetails(
            bob,
            SetPlayerDetailsMessage.fromPartial({ availabilityStatus: AvailabilityStatus.DO_NOT_DISTURB }),
        );
        // Dave is initially outside the bubble. Carol moves its center within reach of Dave.
        const dave = await join("4", 139, 133);
        const carol = await join("3", 144, 100);
        expect(alice.group).toBeUndefined();
        expect(dave.group).toBeUndefined();

        world.updatePlayerDetails(
            bob,
            SetPlayerDetailsMessage.fromPartial({ availabilityStatus: AvailabilityStatus.ONLINE }),
        );
        expect(alice.group).toBeDefined();
        expect(bob.group).toBe(alice.group);
        expect(carol.group).toBe(alice.group);
        expect(dave.group).toBe(alice.group);
    });

    it("should connect users when one of them leaves a silent status without moving", async () => {
        let connectCalledNumber = 0;
        const connect: ConnectCallback = (): void => {
            connectCalledNumber++;
        };
        const world = await GameRoom.create(
            ROOM_URL,
            connect,
            () => {},
            160,
            160,
            () => {},
            () => {},
            () => {},
            emote,
            () => {},
            () => {},
            () => {},
        );

        const user1 = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", 100, 100));
        world.updatePlayerDetails(
            user1,
            SetPlayerDetailsMessage.fromPartial({ availabilityStatus: AvailabilityStatus.SOUND_BLOCKED }),
        );

        await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 101, 100));
        expect(connectCalledNumber).toBe(0);

        world.updatePlayerDetails(
            user1,
            SetPlayerDetailsMessage.fromPartial({ availabilityStatus: AvailabilityStatus.ONLINE }),
        );
        expect(connectCalledNumber).toBe(2);
    });

    it("should connect 3 users", async () => {
        let connectCalled = false;
        const connect: ConnectCallback = (user: User, group: Group): void => {
            connectCalled = true;
        };
        const disconnect: DisconnectCallback = (user: User, group: Group): void => {};

        const world = await GameRoom.create(
            "https://play.workadventu.re/_/global/localhost/test.json",
            connect,
            disconnect,
            160,
            160,
            () => {},
            () => {},
            () => {},
            emote,
            () => {},
            () => {},
            () => {},
        );

        const user1Socket = createMockUserSocket();
        const user1 = await world.join(user1Socket.socket, createJoinRoomMessage("1", 100, 100));

        const user2Socket = createMockUserSocket();
        const user2 = await world.join(user2Socket.socket, createJoinRoomMessage("2", 200, 100));

        expect(connectCalled).toBe(true);
        connectCalled = false;

        // baz joins at the outer limit of the group
        const user3Socket = createMockUserSocket();
        const user3 = await world.join(user3Socket.socket, createJoinRoomMessage("2", 311, 100));

        expect(connectCalled).toBe(false);

        world.updatePosition(user3, new Point(309, 100));

        expect(connectCalled).toBe(true);
    });

    describe("when a member of a group walks up to a user", () => {
        // user1 and user2 form a group centered on (150, 100). user3 stands 250px away, too far to join.
        // user2 then walks to (390, 100): the group center moves to (245, 100), 155px from user3.
        async function createGroupNextToUser3() {
            const world = await createWorld();
            const user1 = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", 100, 100));
            const user2 = await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 200, 100));
            const user3 = await world.join(createMockUserSocket().socket, createJoinRoomMessage("3", 400, 100));
            expect(user1.group).toBeDefined();
            expect(user3.group).toBeUndefined();
            return { world, user1, user2, user3 };
        }

        it("should pull the user in, even though the other members are met first", async () => {
            const { world, user1, user2, user3 } = await createGroupNextToUser3();

            world.updatePosition(user2, new Point(390, 100));

            expect(user3.group).toBe(user1.group);
        });

        it("should not pull the user in if the group is locked", async () => {
            const { world, user1, user2, user3 } = await createGroupNextToUser3();
            user1.group?.lock();

            world.updatePosition(user2, new Point(390, 100));

            expect(user3.group).toBeUndefined();
        });

        it("should not pull the user in while they walk, only once they stop", async () => {
            const { world, user1, user2, user3 } = await createGroupNextToUser3();
            world.updatePosition(user3, new Point(400, 100, "left", true));

            world.updatePosition(user2, new Point(390, 100));
            expect(user3.group).toBeUndefined();

            world.updatePosition(user3, new Point(400, 100));
            expect(user3.group).toBe(user1.group);
        });
    });

    it("should not leave a deleted locked group in the zone of the user who locked it", async () => {
        // What a pusher listening to every zone knows: the groups each zone announced and has not deleted since.
        const groupsByZone = new Map<string, Set<number>>();
        const groupsIn = (zone: ZonePosition): Set<number> => {
            const key = `${zone.x},${zone.y}`;
            const groups = groupsByZone.get(key) ?? new Set<number>();
            groupsByZone.set(key, groups);
            return groups;
        };
        const announce = (thing: unknown, zone: ZonePosition): void => {
            if (thing instanceof Group) groupsIn(zone).add(thing.getId());
        };
        const world = await GameRoom.create(
            ROOM_URL,
            () => {},
            () => {},
            160,
            160,
            announce,
            announce,
            (thing, zone) => {
                if (thing instanceof Group) groupsIn(zone).delete(thing.getId());
            },
            emote,
            (zone, groupId) => groupsIn(zone).add(groupId),
            () => {},
            () => {},
        );
        world.addZoneListener({} as RoomSocket, 0, 0);
        world.addZoneListener({} as RoomSocket, 1, 0);

        // Zones are 320px wide: user1 stands in zone (0,0) while the centre of the group, (350, 100), is in zone (1,0).
        const user1 = await world.join(createMockUserSocket().socket, createJoinRoomMessage("1", 300, 100));
        await world.join(createMockUserSocket().socket, createJoinRoomMessage("2", 400, 100));
        const group = user1.group;
        if (!group) throw new Error("user1 and user2 should share a group");

        socketManager.handleLockGroupPromptMessage(world, user1, LockGroupPromptMessage.fromPartial({ lock: true }));
        // The group moves onto user2, in zone (1,0), and is deleted there.
        world.leave(user1);

        for (const groups of groupsByZone.values()) {
            expect(groups.has(group.getId())).toBe(false);
        }
    });

    it("should disconnect user1 and user2", async () => {
        let connectCalled = false;
        let disconnectCallNumber = 0;
        const connect: ConnectCallback = (user: User, group: Group): void => {
            connectCalled = true;
        };
        const disconnect: DisconnectCallback = (user: User, group: Group): void => {
            disconnectCallNumber++;
        };

        const world = await GameRoom.create(
            "https://play.workadventu.re/_/global/localhost/test.json",
            connect,
            disconnect,
            160,
            160,
            () => {},
            () => {},
            () => {},
            emote,
            () => {},
            () => {},
            () => {},
        );

        const user1Socket = createMockUserSocket();
        const user1 = await world.join(user1Socket.socket, createJoinRoomMessage("1", 100, 100));

        const user2Socket = createMockUserSocket();
        const user2 = await world.join(user2Socket.socket, createJoinRoomMessage("2", 259, 100));

        expect(connectCalled).toBe(true);
        expect(disconnectCallNumber).toBe(0);

        world.updatePosition(user2, new Point(100 + 160 + 160 + 1, 100));

        expect(disconnectCallNumber).toBe(2);

        world.updatePosition(user2, new Point(262, 100));
        expect(disconnectCallNumber).toBe(2);
    });

    it("should not notify duplicate user when reconnecting from the same tab", async () => {
        const world = await GameRoom.create(
            "https://play.workadventu.re/_/global/localhost/test.json",
            () => {},
            () => {},
            160,
            160,
            () => {},
            () => {},
            () => {},
            emote,
            () => {},
            () => {},
            () => {},
        );

        const firstSocket = createMockUserSocket();
        await world.join(firstSocket.socket, createJoinRoomMessage("duplicate-user", 100, 100, "tab-1"));

        const secondSocket = createMockUserSocket();
        const reconnectedUser = await world.join(
            secondSocket.socket,
            createJoinRoomMessage("duplicate-user", 100, 100, "tab-1"),
        );

        expect(firstSocket.end).toHaveBeenCalledTimes(1);

        flushPendingMessages(reconnectedUser);

        expect(getWrittenMessageCases(secondSocket)).not.toContain("duplicateUserConnectedMessage");
    });

    it("should notify duplicate user when connecting from another tab", async () => {
        const world = await GameRoom.create(
            "https://play.workadventu.re/_/global/localhost/test.json",
            () => {},
            () => {},
            160,
            160,
            () => {},
            () => {},
            () => {},
            emote,
            () => {},
            () => {},
            () => {},
        );

        const firstSocket = createMockUserSocket();
        await world.join(firstSocket.socket, createJoinRoomMessage("duplicate-user", 100, 100, "tab-1"));

        const secondSocket = createMockUserSocket();
        const secondUser = await world.join(
            secondSocket.socket,
            createJoinRoomMessage("duplicate-user", 100, 100, "tab-2"),
        );

        expect(firstSocket.end).not.toHaveBeenCalled();

        flushPendingMessages(secondUser);

        expect(getWrittenMessageCases(secondSocket)).toContain("duplicateUserConnectedMessage");
    });

    it("should keep duplicate detection when tabId is missing", async () => {
        const world = await GameRoom.create(
            "https://play.workadventu.re/_/global/localhost/test.json",
            () => {},
            () => {},
            160,
            160,
            () => {},
            () => {},
            () => {},
            emote,
            () => {},
            () => {},
            () => {},
        );

        const firstSocket = createMockUserSocket();
        await world.join(firstSocket.socket, createJoinRoomMessage("duplicate-user", 100, 100));

        const secondSocket = createMockUserSocket();
        const secondUser = await world.join(secondSocket.socket, createJoinRoomMessage("duplicate-user", 100, 100));

        flushPendingMessages(secondUser);

        expect(getWrittenMessageCases(secondSocket)).toContain("duplicateUserConnectedMessage");
    });

    describe.each(["listenVariable", "listenEvent"] as const)("%s subscriptions", (method) => {
        function subscribe(room: string) {
            const stream = Object.assign(new EventEmitter(), {
                request: { room, name: "score" },
                cancelled: false,
                end: vi.fn(),
            });
            roomManager[method](stream as unknown as VariableSocket & EventSocket);
            return stream;
        }

        it("ends the deleted room's stream without releasing its replacement", async () => {
            const room = ROOM_URL + "?deleted=" + method;
            try {
                const stream = subscribe(room);
                await socketManager.getWorlds().get(room);
                await setImmediate();
                socketManager.forceRemoveRoom(room);
                expect(stream.end).toHaveBeenCalledOnce();
                const replacement = await socketManager.getOrCreateRoom(room);
                stream.emit("close");
                await setImmediate();
                expect(await socketManager.getWorlds().get(room)).toBe(replacement);
            } finally {
                socketManager.forceRemoveRoom(room);
            }
        });

        it("rejects subscriptions if the room disappears during creation", async () => {
            const room = ROOM_URL + "?invalidated=" + method;
            const stream = subscribe(room);
            const onError = vi.fn();
            stream.once("error", onError);
            const pending = socketManager.getWorlds().get(room);
            socketManager.forceRemoveRoom(room);
            const original = await pending;
            await setImmediate();
            expect(original?.isEmpty()).toBe(true);
            expect(onError).toHaveBeenCalledOnce();
        });

        it.each(["loading", "active"])(
            "cleans up exactly once after cancellation during the %s phase",
            async (phase) => {
                const room = ROOM_URL + "?subscription=" + method + phase;
                const cleanup = vi.spyOn(socketManager, "cleanupRoomIfEmpty");
                try {
                    const stream = subscribe(room);
                    const pending = socketManager.getWorlds().get(room);
                    expect(pending).toBeDefined();
                    if (phase === "active") {
                        await pending;
                        await setImmediate();
                        expect((await pending)?.isEmpty()).toBe(false);
                    }
                    stream.cancelled = true;
                    stream.emit("cancelled");
                    stream.emit("close");
                    const original = await pending;
                    await setImmediate();
                    expect(original?.isEmpty()).toBe(true);
                    expect(socketManager.getWorlds().has(room)).toBe(false);
                    expect(cleanup).toHaveBeenCalledOnce();
                } finally {
                    cleanup.mockRestore();
                    socketManager.forceRemoveRoom(room);
                }
            },
        );
    });

    describe("variable listeners", () => {
        it.each([new LocalUrlError("Local map"), new Error("Map unavailable")])(
            "keeps WAM room variables read-only when the map cannot load (%s)",
            async (error) => {
                const storage = vi
                    .spyOn(environment, "PUBLIC_MAP_STORAGE_URL", "get")
                    .mockReturnValue("https://storage.test/base/");
                const fetchWam = vi.spyOn(mapFetcher, "fetchWamFile").mockResolvedValue({
                    version: "1",
                    mapUrl: "https://maps.test/map.tmj",
                    entities: {},
                    areas: [],
                    entityCollections: [],
                    settings: {},
                });
                const fetchMap = vi.spyOn(mapFetcher, "fetchMap").mockRejectedValue(error);
                try {
                    const room = await createWorld("https://play.test/~/a.wam");
                    const listener = createMockVariableSocket("state");
                    room.addVariableListener(listener.socket);
                    await expect(room.setVariable("state", "1", "RoomApi")).rejects.toThrow("read-only");
                    await expect(room.setVariable("state", "2", createMockUser(1))).rejects.toThrow("read-only");
                    expect(await room.getVariablesForTags(undefined)).toEqual(new Map());
                    expect(listener.write).not.toHaveBeenCalled();
                } finally {
                    fetchMap.mockRestore();
                    fetchWam.mockRestore();
                    storage.mockRestore();
                }
            },
        );

        it("reports a deletion once and keeps listening for the next value", async () => {
            vi.spyOn(mapFetcher, "fetchMap").mockRejectedValue(new LocalUrlError("Local map"));
            const world = await createWorld();
            const listener = createMockVariableSocket("state");
            world.addVariableListener(listener.socket);
            await world.setVariable("state", "1", "RoomApi");
            await world.setVariable("state", "null", "RoomApi");
            await world.setVariable("state", "", "RoomApi");
            await world.setVariable("state", "", "RoomApi");
            await world.setVariable("state", '""', "RoomApi");
            expect(listener.write.mock.calls).toEqual([[1], [null], [undefined], [""]]);
        });

        it("keeps the stored JSON and skips Room API echoes when only object key order changes", async () => {
            vi.spyOn(mapFetcher, "fetchMap").mockRejectedValue(new LocalUrlError("Local map"));
            const world = await createWorld();
            const listener = createMockVariableSocket("state");
            world.addVariableListener(listener.socket);
            const initial = '{"level":1.0,"steps":[2,2.5]}';
            await world.setVariable("state", initial, "RoomApi");
            await world.setVariable("state", '{"steps":[2,2.5],"level":1}', "RoomApi");

            expect((await world.getVariablesForTags(undefined)).get("state")).toBe(initial);
            expect(listener.write).toHaveBeenCalledOnce();
            await world.setVariable("state", '{"steps":[2.5,2],"level":1}', "RoomApi");
            expect(listener.write).toHaveBeenCalledTimes(2);
            expect(listener.write).toHaveBeenLastCalledWith({ steps: [2.5, 2], level: 1 });
        });

        it("keeps distinct integer values beyond the safe JavaScript range", async () => {
            vi.spyOn(mapFetcher, "fetchMap").mockRejectedValue(new LocalUrlError("Local map"));
            const world = await createWorld();
            await world.setVariable("state", '{"score":9007199254740993}', "RoomApi");
            const next = '{"score":9007199254740992}';
            await world.setVariable("state", next, "RoomApi");
            expect((await world.getVariablesForTags(undefined)).get("state")).toBe(next);
        });

        it("should not write to a listener that was removed", async () => {
            // Loading the map is irrelevant here: failing the fetch makes GameRoom fall back to a
            // permission-less variable manager, which is enough to dispatch a variable change.
            vi.spyOn(mapFetcher, "fetchMap").mockRejectedValue(new LocalUrlError("Local map"));

            const world = await createWorld();

            const removedListener = createMockVariableSocket("myVariable");
            const remainingListener = createMockVariableSocket("myVariable");
            world.addVariableListener(removedListener.socket);
            world.addVariableListener(remainingListener.socket);

            world.removeVariableListener(removedListener.socket);

            await world.setVariable("myVariable", JSON.stringify("new value"), "RoomApi");

            expect(removedListener.write).not.toHaveBeenCalled();
            expect(remainingListener.write).toHaveBeenCalledWith("new value");
        });

        it("should forget the variable name once its last listener is removed", async () => {
            const world = await createWorld();

            const listener = createMockVariableSocket("myVariable");
            world.addVariableListener(listener.socket);
            world.removeVariableListener(listener.socket);

            // isEmpty() drives cleanupRoomIfEmpty(): a leftover entry keeps the room alive forever.
            expect(world.isEmpty()).toBe(true);
        });

        it("should not register a variable name when removing an unknown listener", async () => {
            const world = await createWorld();

            world.removeVariableListener(createMockVariableSocket("neverListenedTo").socket);

            expect(world.isEmpty()).toBe(true);
        });
    });
});
