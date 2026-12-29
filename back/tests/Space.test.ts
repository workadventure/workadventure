import { describe, expect, it, vi } from "vitest";
import { BackToPusherSpaceMessage, FilterType, PrivateEvent, PublicEvent, SpaceUser } from "@workadventure/messages";
import { mock } from "vitest-mock-extended";
import { emptySpaceState } from "@workadventure/shared-utils";
import { Space } from "../src/Model/Space";
import type { SpacesWatcher } from "../src/Model/SpacesWatcher";
import type { EventProcessor } from "../src/Model/EventProcessor";

describe("Space with filter", () => {
    describe("addWatcher", () => {
        it("should send all users to the new watcher", () => {
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: () => true,
            });

            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");

            const spaceUser1: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
            });
            const spaceUser2: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_2",
                uuid: "uuid-test2",
            });

            const spaceUser3: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_3",
                uuid: "uuid-test3",
            });

            //TODO : instead of using the private property, we could use dependency injection to set the users
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([
                    ["foo_1", spaceUser1],
                    ["foo_2", spaceUser2],
                    ["foo_3", spaceUser3],
                ]),
            );

            const writeFunctionMock = vi.fn();

            const watcherToAdd = mock<SpacesWatcher>({
                id: "uuid-watcher-to-add",
                write: writeFunctionMock,
            });
            space.addWatcher(watcherToAdd);

            expect(writeFunctionMock).toHaveBeenCalledTimes(1);

            expect(writeFunctionMock).toHaveBeenNthCalledWith(
                1,
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "initSpaceUsersMessage",
                        initSpaceUsersMessage: {
                            spaceName: "test",
                            users: [spaceUser1, spaceUser2, spaceUser3],
                            metadata: JSON.stringify({}),
                            state: JSON.stringify(emptySpaceState()),
                        },
                    },
                }),
            );
        });

        it("preserves members and subscriptions when a watcher registers twice", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const write = vi.fn();
            const watcher = mock<SpacesWatcher>({ write });
            const user = SpaceUser.fromPartial({ spaceUserId: "member" });
            space.addWatcher(watcher);
            space.addUser(watcher, user);
            space.addUserToNotify(watcher, user);
            write.mockClear();

            space.addWatcher(watcher);

            expect(write).not.toHaveBeenCalled();
            expect(space.getAllUsers()).toEqual([user]);
            expect(space.getUsersToNotify()).toEqual([user]);
        });

        it("leaves no registration behind when the initial snapshot fails", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const watcher = mock<SpacesWatcher>({
                write: () => {
                    throw new Error("closed");
                },
            });
            expect(() => space.addWatcher(watcher)).toThrow("closed");
            expect(space.canBeDeleted()).toBe(true);
        });

        it("counts only the surviving watcher after snapshot replacement and disconnect", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const first = mock<SpacesWatcher>();
            const second = mock<SpacesWatcher>();
            const publisher = SpaceUser.fromPartial({ spaceUserId: "publisher", cameraState: true });
            const viewer = SpaceUser.fromPartial({ spaceUserId: "viewer" });
            space.addWatcher(first);
            space.addWatcher(second);
            space.addUser(first, viewer);
            space.syncUsersFromPusher(second, [publisher]);
            space.syncUsersFromPusher(second, [publisher]);
            expect([space.nbUsers, space.nbPublishers, space.nbWatchers]).toEqual([2, 1, 2]);

            space.removeWatcher(second);
            expect([space.nbUsers, space.nbPublishers, space.nbWatchers]).toEqual([1, 0, 0]);
            space.removeWatcher(first);
            expect(space.nbUsers).toBe(0);
        });
    });
    describe("addUser", () => {
        it("should send user to the watcher if result of filter is true", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>(),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.addUser(watcher, spaceUser);

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "addSpaceUserMessage",
                        addSpaceUserMessage: {
                            spaceName: "test",
                            user: spaceUser,
                        },
                    },
                }),
            );

            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "addSpaceUserMessage",
                        addSpaceUserMessage: {
                            spaceName: "test",
                            user: spaceUser,
                        },
                    },
                }),
            );
        });
        it("should not send user to the watcher if result of filter is false", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>(),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.addUser(watcher, spaceUser);

            expect(mockWriteFunction).toHaveBeenCalledTimes(0);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(0);
        });
        it("keeps healthy watchers in sync when another watcher cannot write", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const source = mock<SpacesWatcher>();
            const brokenWrite = vi.fn();
            const broken = mock<SpacesWatcher>({ write: brokenWrite });
            const write = vi.fn<(message: BackToPusherSpaceMessage) => void>();
            const observer = mock<SpacesWatcher>({ write });
            space.addWatcher(source);
            space.addWatcher(broken);
            space.addWatcher(observer);
            write.mockClear();
            brokenWrite.mockImplementation(() => {
                throw new Error("closed");
            });
            const user = SpaceUser.fromPartial({ spaceUserId: "member" });

            space.addUser(source, user);
            expect(space.getUser("member")).toBe(user);
            space.removeUser(source, "member");
            expect(space.nbUsers).toBe(0);
            expect(write.mock.calls.map(([event]) => event.message?.$case)).toEqual([
                "addSpaceUserMessage",
                "removeSpaceUserMessage",
            ]);
        });

        it("rejects duplicate membership without removing the original publisher", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const source = mock<SpacesWatcher>();
            const user = SpaceUser.fromPartial({ spaceUserId: "member", cameraState: true });
            space.addWatcher(source);
            space.addUser(source, user);
            expect(() => space.addUser(source, user)).toThrow("already");
            expect(space.getUser("member")).toBe(user);
            expect([space.nbUsers, space.nbPublishers, space.nbWatchers]).toEqual([1, 1, 1]);
        });
    });

    describe("updateUser", () => {
        it("should send add user message when user is updated and the filter result becomes true and the user did not previously match the filter", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
                megaphoneState: false,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.updateUser(
                watcher,
                {
                    ...spaceUser,
                    megaphoneState: true,
                },
                ["megaphoneState"],
            );

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);

            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "addSpaceUserMessage",
                        addSpaceUserMessage: {
                            spaceName: "test",
                            user: {
                                ...spaceUser,
                                megaphoneState: true,
                            },
                        },
                    },
                }),
            );

            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "addSpaceUserMessage",
                        addSpaceUserMessage: {
                            spaceName: "test",
                            user: {
                                ...spaceUser,
                                megaphoneState: true,
                            },
                        },
                    },
                }),
            );
        });
        it("should send update user message when user is updated and the filter result remains true and the user already matched the filter", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
                megaphoneState: true,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.updateUser(
                watcher,
                {
                    ...spaceUser,
                    megaphoneState: true,
                    name: "test2",
                    cameraState: true,
                },
                ["megaphoneState", "name", "cameraState"],
            );

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);

            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "updateSpaceUserMessage",
                        updateSpaceUserMessage: {
                            spaceName: "test",
                            user: {
                                ...spaceUser,
                                megaphoneState: true,
                                name: "test2",
                                cameraState: true,
                            },
                            updateMask: ["megaphoneState", "name", "cameraState"],
                        },
                    },
                }),
            );

            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "updateSpaceUserMessage",
                        updateSpaceUserMessage: {
                            spaceName: "test",
                            user: {
                                ...spaceUser,
                                megaphoneState: true,
                                name: "test2",
                                cameraState: true,
                            },
                            updateMask: ["megaphoneState", "name", "cameraState"],
                        },
                    },
                }),
            );
        });
        it("should send delete user message when user is updated and the filter result becomes false and the user previously matched the filter", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
                megaphoneState: true,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.updateUser(
                watcher,
                {
                    ...spaceUser,
                    megaphoneState: false,
                },
                ["megaphoneState"],
            );

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);

            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "removeSpaceUserMessage",
                        removeSpaceUserMessage: {
                            spaceName: "test",
                            spaceUserId: "foo_1",
                        },
                    },
                }),
            );

            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "removeSpaceUserMessage",
                        removeSpaceUserMessage: {
                            spaceName: "test",
                            spaceUserId: "foo_1",
                        },
                    },
                }),
            );
        });
        it("should not send anything when user is updated and the filter result remains false and the user did not previously match the filter", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
                megaphoneState: false,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.updateUser(
                watcher,
                {
                    ...spaceUser,
                    megaphoneState: false,
                },
                ["megaphoneState"],
            );

            expect(mockWriteFunction).toHaveBeenCalledTimes(0);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(0);
        });

        it("should not send anything when user is not found on watcher list", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
                megaphoneState: false,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>(),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.updateUser(
                watcher,
                {
                    ...spaceUser,
                    megaphoneState: false,
                },
                ["megaphoneState"],
            );

            expect(mockWriteFunction).toHaveBeenCalledTimes(0);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(0);
        });
    });

    describe("removeUser", () => {
        it("should send remove user message to all watchers when user is removed and the filter result remains true", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
                megaphoneState: true,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser],
                ]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );
            // Initialize usersToNotify maps needed by removeUser
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser],
                ]),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher2,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );

            space.removeUser(watcher, "foo_1");

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);

            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "removeSpaceUserMessage",
                        removeSpaceUserMessage: {
                            spaceName: "test",
                            spaceUserId: "foo_1",
                        },
                    },
                }),
            );
        });

        it("should send remove user message to all watchers when user is removed and the filter result remains true", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
                megaphoneState: true,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser],
                ]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );
            // Initialize usersToNotify maps needed by removeUser
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser],
                ]),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher2,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );

            space.removeUser(watcher, "foo_1");

            // watcher1 should not have received the event because it no longer has any users in its list
            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);

            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "removeSpaceUserMessage",
                        removeSpaceUserMessage: {
                            spaceName: "test",
                            spaceUserId: "foo_1",
                        },
                    },
                }),
            );

            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "removeSpaceUserMessage",
                        removeSpaceUserMessage: {
                            spaceName: "test",
                            spaceUserId: "foo_1",
                        },
                    },
                }),
            );
        });
        it("shouldn't send remove user message to all watchers when user is removed and the filter result becomes false", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser],
                ]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );
            // Initialize usersToNotify maps needed by removeUser
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser],
                ]),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher2,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );

            space.removeUser(watcher, "foo_1");

            // watcher1 should not have received the event because it no longer has any users in its list
            expect(mockWriteFunction).not.toHaveBeenCalled();
            expect(mockWriteFunction2).not.toHaveBeenCalled();
        });
    });

    describe("publishMetadata", () => {
        it("should send update metadata message to all watchers", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.publishMetadata({
                foo: "bar",
            });

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);

            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "updateSpaceMetadataMessage",
                        updateSpaceMetadataMessage: {
                            spaceName: "test",
                            metadata: JSON.stringify({
                                foo: "bar",
                            }),
                        },
                    },
                }),
            );

            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "updateSpaceMetadataMessage",
                        updateSpaceMetadataMessage: {
                            spaceName: "test",
                            metadata: JSON.stringify({
                                foo: "bar",
                            }),
                        },
                    },
                }),
            );
        });
        it("should send update metadata message to all watchers", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.publishMetadata({
                "metadata-1": "value-1",
            });

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);

            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "updateSpaceMetadataMessage",
                        updateSpaceMetadataMessage: {
                            spaceName: "test",
                            metadata: JSON.stringify({
                                "metadata-1": "value-1",
                            }),
                        },
                    },
                }),
            );

            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "updateSpaceMetadataMessage",
                        updateSpaceMetadataMessage: {
                            spaceName: "test",
                            metadata: JSON.stringify({
                                "metadata-1": "value-1",
                            }),
                        },
                    },
                }),
            );
        });
    });

    describe("dispatchPublicEvent", () => {
        it("should send public event to all watchers", async () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            await space.dispatchPublicEvent(
                PublicEvent.fromPartial({
                    spaceName: "test",
                }),
            );

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(1);

            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "publicEvent",
                        publicEvent: {
                            spaceName: "test",
                        },
                    },
                }),
            );

            expect(mockWriteFunction2).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "publicEvent",
                        publicEvent: {
                            spaceName: "test",
                        },
                    },
                }),
            );
        });
    });

    describe("recording auto-stop", () => {
        const createCommunicationManagerMock = () => ({
            getRecordingState: vi.fn().mockReturnValue({ isRecording: false, recorder: null, status: "idle" }),
            handleUserAdded: vi.fn().mockResolvedValue(undefined),
            handleUserDeleted: vi.fn().mockResolvedValue(undefined),
            handleUserUpdated: vi.fn().mockResolvedValue(undefined),
            handleStartRecording: vi.fn().mockResolvedValue(undefined),
            handleStopRecording: vi.fn().mockResolvedValue(undefined),
            handleRecorderLeftSpace: vi.fn().mockResolvedValue(false),
            handleServerStopRecording: vi.fn().mockResolvedValue(false),
            handleUserToNotifyAdded: vi.fn().mockResolvedValue(undefined),
            handleUserToNotifyDeleted: vi.fn().mockResolvedValue(undefined),
            handleMeetingConnectionRestartMessage: vi.fn(),
            handleMemberJoined: vi.fn(),
            handleMemberActiveChanged: vi.fn(),
            handleMemberLeft: vi.fn(),
            handleSpaceKindChanged: vi.fn(),
            closeSession: vi.fn().mockReturnValue(false),
            destroy: vi.fn(),
        });

        it("should not stop recording when the removed user is still present in usersToNotify", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const communicationManager = createCommunicationManagerMock();
            const watcher = mock<SpacesWatcher>({ id: "watcher-1", write: vi.fn() });
            const watcher2 = mock<SpacesWatcher>({ id: "watcher-2", write: vi.fn() });
            const user = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-test" });

            (space as unknown as { communicationManager: typeof communicationManager }).communicationManager =
                communicationManager;
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                new Map<string, SpaceUser>(),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher2,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );

            space.removeUser(watcher, "foo_1");

            expect(communicationManager.handleRecorderLeftSpace).not.toHaveBeenCalled();
        });

        it("should stop recording when removeUser removes the recorder from the last raw collection", async () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const communicationManager = createCommunicationManagerMock();
            const write = vi.fn();
            const watcher = mock<SpacesWatcher>({ id: "watcher-1", write });
            const user = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-test" });

            communicationManager.handleRecorderLeftSpace.mockResolvedValue(true);
            (space as unknown as { communicationManager: typeof communicationManager }).communicationManager =
                communicationManager;
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                new Map<string, SpaceUser>([]),
            );

            space.removeUser(watcher, "foo_1");

            await vi.waitFor(() => {
                expect(communicationManager.handleRecorderLeftSpace).toHaveBeenCalledWith("foo_1");
            });
            expect(write).toHaveBeenCalledTimes(1);
            expect(write).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "removeSpaceUserMessage",
                        removeSpaceUserMessage: {
                            spaceName: "test",
                            spaceUserId: "foo_1",
                        },
                    },
                }),
            );
        });

        it("should stop recording when a userToNotify disappears from the last raw collection", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const communicationManager = createCommunicationManagerMock();
            const watcher = mock<SpacesWatcher>({ id: "watcher-1", write: vi.fn() });
            const user = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-test" });

            communicationManager.handleRecorderLeftSpace.mockResolvedValue(true);
            (space as unknown as { communicationManager: typeof communicationManager }).communicationManager =
                communicationManager;
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>(),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );

            space.deleteUserToNotify(watcher, user);

            expect(communicationManager.handleRecorderLeftSpace).toHaveBeenCalledWith("foo_1");
        });

        it("should stop recording only once when removing a watcher containing the user in both raw collections", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const communicationManager = createCommunicationManagerMock();
            const watcher = mock<SpacesWatcher>({ id: "watcher-1", write: vi.fn() });
            const user = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-test" });

            communicationManager.handleRecorderLeftSpace.mockResolvedValue(true);
            (space as unknown as { communicationManager: typeof communicationManager }).communicationManager =
                communicationManager;
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );

            space.removeWatcher(watcher);

            expect(communicationManager.handleRecorderLeftSpace).toHaveBeenCalledTimes(1);
            expect(communicationManager.handleRecorderLeftSpace).toHaveBeenCalledWith("foo_1");
        });

        it("should not stop recording when removeWatcher removes one watcher but the user is still present elsewhere", () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const communicationManager = createCommunicationManagerMock();
            const watcher = mock<SpacesWatcher>({ id: "watcher-1", write: vi.fn() });
            const watcher2 = mock<SpacesWatcher>({ id: "watcher-2", write: vi.fn() });
            const user = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-test" });

            (space as unknown as { communicationManager: typeof communicationManager }).communicationManager =
                communicationManager;
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                new Map<string, SpaceUser>(),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher2,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );

            space.removeWatcher(watcher);

            expect(communicationManager.handleRecorderLeftSpace).not.toHaveBeenCalled();
        });

        it("should not publish a duplicate metadata snapshot when the server stops recording", async () => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const communicationManager = createCommunicationManagerMock();
            const write = vi.fn();
            const watcher = mock<SpacesWatcher>({ id: "watcher-1", write });

            communicationManager.handleServerStopRecording.mockResolvedValue(true);
            (space as unknown as { communicationManager: typeof communicationManager }).communicationManager =
                communicationManager;
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>(),
            );

            await space.stopRecordingByServer();

            expect(write).not.toHaveBeenCalled();
        });
    });

    describe("dispatchPrivateEvent", () => {
        it("should send private event to the watcher that contains the user", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            const mockWriteFunction2 = vi.fn();
            const watcher2 = mock<SpacesWatcher>({
                id: "uuid-watcher-2",
                write: mockWriteFunction2,
            });

            const spaceUser: SpaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
                uuid: "uuid-test",
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", spaceUser]]),
            );
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher2,
                new Map<string, SpaceUser>(),
            );

            space.dispatchPrivateEvent(
                PrivateEvent.fromPartial({
                    senderUserId: spaceUser.spaceUserId,
                    spaceName: "test",
                    receiverUserId: "foo_1",
                }),
            );

            expect(mockWriteFunction).toHaveBeenCalledTimes(1);
            expect(mockWriteFunction2).toHaveBeenCalledTimes(0);

            expect(mockWriteFunction).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "privateEvent",
                        privateEvent: {
                            spaceName: "test",
                            receiverUserId: "foo_1",
                            sender: spaceUser,
                        },
                    },
                }),
            );
        });
    });

    describe("dispatchPrivateEvent sender lookup", () => {
        const sendersSpace = () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const receiverWrite = vi.fn();
            const receiverWatcher = mock<SpacesWatcher>({ id: "uuid-watcher-receiver", write: receiverWrite });
            const senderWatcher = mock<SpacesWatcher>({ id: "uuid-watcher-sender", write: vi.fn() });
            const sender = SpaceUser.fromPartial({ spaceUserId: "sender_1", uuid: "uuid-sender" });
            const receiver = SpaceUser.fromPartial({ spaceUserId: "receiver_1", uuid: "uuid-receiver" });
            const users = (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users;
            users.set(receiverWatcher, new Map([["receiver_1", receiver]]));
            users.set(senderWatcher, new Map([["sender_1", sender]]));
            return { space, receiverWrite, sender };
        };

        it("should attach the sender whichever pusher holds it", () => {
            const { space, receiverWrite, sender } = sendersSpace();

            space.dispatchPrivateEvent(
                PrivateEvent.fromPartial({ senderUserId: "sender_1", spaceName: "test", receiverUserId: "receiver_1" }),
            );

            expect(receiverWrite).toHaveBeenCalledWith(
                BackToPusherSpaceMessage.fromPartial({
                    message: {
                        $case: "privateEvent",
                        privateEvent: { spaceName: "test", receiverUserId: "receiver_1", sender },
                    },
                }),
            );
        });

        it("should throw when the sender is not in the space", () => {
            const { space } = sendersSpace();

            expect(() =>
                space.dispatchPrivateEvent(
                    PrivateEvent.fromPartial({
                        senderUserId: "ghost",
                        spaceName: "test",
                        receiverUserId: "receiver_1",
                    }),
                ),
            ).toThrow("Sender ghost not found in space test");
        });

        it("should drop a message of the server to a receiver who is gone", () => {
            const { space, receiverWrite } = sendersSpace();

            expect(() =>
                space.dispatchPrivateEvent(
                    PrivateEvent.fromPartial({ senderUserId: "gone", spaceName: "test", receiverUserId: "gone" }),
                ),
            ).not.toThrow();
            expect(receiverWrite).not.toHaveBeenCalled();
        });
    });

    describe("getUser", () => {
        const spaceWithPushers = (usersByPusher: SpaceUser[][]) => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const users = (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users;
            const usersToNotify = (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> })
                .usersToNotify;
            const watchers = usersByPusher.map((pusherUsers, index) => {
                const watcher = mock<SpacesWatcher>({ id: `uuid-watcher-${index}`, write: () => true });
                users.set(watcher, new Map(pusherUsers.map((user) => [user.spaceUserId, user])));
                usersToNotify.set(watcher, new Map());
                return watcher;
            });
            return { space, watchers };
        };

        it("should find a user held by any pusher", () => {
            const first = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-1" });
            const second = SpaceUser.fromPartial({ spaceUserId: "foo_2", uuid: "uuid-2" });
            const { space } = spaceWithPushers([[first], [second]]);

            expect(space.getUser("foo_1")).toBe(first);
            expect(space.getUser("foo_2")).toBe(second);
        });

        it("should find nobody for an id the space does not hold", () => {
            const { space } = spaceWithPushers([[SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-1" })], []]);

            expect(space.getUser("foo_2")).toBeUndefined();
        });

        it("should follow the users a pusher synced and the ones that left", () => {
            const kept = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-1" });
            const left = SpaceUser.fromPartial({ spaceUserId: "foo_2", uuid: "uuid-2" });
            const synced = SpaceUser.fromPartial({ spaceUserId: "foo_3", uuid: "uuid-3" });
            const { space, watchers } = spaceWithPushers([[kept, left]]);

            space.removeUser(watchers[0], "foo_2");
            space.syncUsersFromPusher(watchers[0], [kept, synced]);

            expect(space.getUser("foo_2")).toBeUndefined();
            expect(space.getUser("foo_3")).toBe(synced);
        });

        // A megaphone invitation burst looks every listener up: a lookup that visited every user of the space made the
        // burst quadratic, which was 22 ms for 999 listeners on a quiet machine (see SpaceUserLookup.bench.ts).
        it("should answer a lookup without visiting the other users of the space", () => {
            let idReads = 0;
            const crowd = Array.from({ length: 1000 }, (_, index) => {
                const spaceUserId = `user_${index}`;
                const user = SpaceUser.fromPartial({ uuid: `uuid-${index}` });
                Object.defineProperty(user, "spaceUserId", {
                    get: () => {
                        idReads++;
                        return spaceUserId;
                    },
                    enumerable: true,
                });
                return user;
            });
            const { space } = spaceWithPushers([crowd]);
            idReads = 0;

            for (let index = 1; index < crowd.length; index++) {
                space.getUser(`user_${index}`);
            }

            expect(idReads).toBe(0);
        });
    });

    describe("canBeDeleted", () => {
        it("should return true if the space has no users", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            expect(space.canBeDeleted()).toBe(true);
        });
        it("should return false if the space has users", () => {
            const space = new Space("test", FilterType.LIVE_STREAMING_USERS, mock<EventProcessor>(), [], "world");
            const mockWriteFunction = vi.fn();
            const watcher = mock<SpacesWatcher>({
                id: "uuid-watcher",
                write: mockWriteFunction,
            });

            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([]),
            );
            expect(space.canBeDeleted()).toBe(false);
        });
    });

    describe("removeUser and usersToNotify", () => {
        const createCommunicationManagerMock = () => ({
            handleUserDeleted: vi.fn().mockResolvedValue(undefined),
            handleUserToNotifyDeleted: vi.fn().mockResolvedValue(undefined),
            handleRecorderLeftSpace: vi.fn().mockResolvedValue(false),
        });

        const setup = (usersToNotify: Map<string, SpaceUser>) => {
            const space = new Space("test", FilterType.ALL_USERS, mock<EventProcessor>(), [], "world");
            const communicationManager = createCommunicationManagerMock();
            const watcher = mock<SpacesWatcher>({ id: "watcher-1", write: vi.fn() });
            const user = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-test" });

            (space as unknown as { communicationManager: typeof communicationManager }).communicationManager =
                communicationManager;
            (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
                watcher,
                new Map<string, SpaceUser>([["foo_1", user]]),
            );
            (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
                watcher,
                usersToNotify,
            );

            return { space, communicationManager, watcher, user };
        };

        // Without this, the CommunicationManager keeps the departed user in its "users to notify" registry
        // forever: removeUser drops the entry from the space map, so removeWatcher can no longer repair it.
        it("should notify the communication manager when it drops the user from usersToNotify itself", () => {
            const user = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-test" });
            const { space, communicationManager, watcher } = setup(new Map([["foo_1", user]]));

            space.removeUser(watcher, "foo_1");

            expect(communicationManager.handleUserToNotifyDeleted).toHaveBeenCalledTimes(1);
            expect(communicationManager.handleUserToNotifyDeleted).toHaveBeenCalledWith(
                expect.objectContaining({ spaceUserId: "foo_1" }),
            );
        });

        it("should not notify the communication manager when the pusher already unwatched the user", () => {
            const { space, communicationManager, watcher } = setup(new Map());

            space.removeUser(watcher, "foo_1");

            expect(communicationManager.handleUserToNotifyDeleted).not.toHaveBeenCalled();
        });
    });
});

describe("Space state", () => {
    function spaceWithUsers(
        filterType: FilterType.ALL_USERS | FilterType.LIVE_STREAMING_USERS,
        ...users: Partial<SpaceUser>[]
    ) {
        const space = new Space("test", filterType, mock<EventProcessor>(), [], "world");
        const write = vi.fn();
        const watcher = mock<SpacesWatcher>({ id: "uuid-watcher", write });
        (space as unknown as { users: Map<SpacesWatcher, Map<string, SpaceUser>> }).users.set(
            watcher,
            new Map(users.map((user) => [user.spaceUserId ?? "", SpaceUser.fromPartial(user)])),
        );
        (space as unknown as { usersToNotify: Map<SpacesWatcher, Map<string, SpaceUser>> }).usersToNotify.set(
            watcher,
            new Map(),
        );
        return { space, watcher, write };
    }

    function sentPatches(write: ReturnType<typeof vi.fn>): unknown[] {
        return write.mock.calls
            .map(([message]) => (message as BackToPusherSpaceMessage).message)
            .filter((message) => message?.$case === "spaceStatePatchMessage")
            .map((message) =>
                message?.$case === "spaceStatePatchMessage"
                    ? (JSON.parse(message.spaceStatePatchMessage.patch) as unknown)
                    : undefined,
            );
    }

    it("broadcasts a change as a JSON Patch, and nothing when nothing changed", () => {
        const { space, write } = spaceWithUsers(FilterType.ALL_USERS);

        space.updateState((state) => {
            state.raisedHands.push({ spaceUserId: "foo_1", name: "Alice", at: 1 });
        });
        space.updateState(() => {});

        expect(sentPatches(write)).toEqual([
            [{ op: "add", path: "/raisedHands/0", value: { spaceUserId: "foo_1", name: "Alice", at: 1 } }],
        ]);
    });

    it("leaves the state untouched when the mutation throws", () => {
        const { space, write } = spaceWithUsers(FilterType.ALL_USERS);

        expect(() =>
            space.updateState((state) => {
                state.raisedHands.push({ spaceUserId: "foo_1", name: "Alice", at: 1 });
                throw new Error("refused");
            }),
        ).toThrow("refused");

        expect(space.getState().raisedHands).toEqual([]);
        expect(sentPatches(write)).toEqual([]);
    });

    it("sends the whole state to a new watcher", () => {
        const { space } = spaceWithUsers(FilterType.ALL_USERS);
        space.updateState((state) => {
            state.raisedHands.push({ spaceUserId: "foo_1", name: "Alice", at: 1 });
        });
        const write = vi.fn();

        space.addWatcher(mock<SpacesWatcher>({ id: "uuid-watcher-2", write }));

        const message = (write.mock.calls[0][0] as BackToPusherSpaceMessage).message;
        expect(message?.$case).toBe("initSpaceUsersMessage");
        if (message?.$case === "initSpaceUsersMessage") {
            expect(JSON.parse(message.initSpaceUsersMessage.state)).toEqual(space.getState());
        }
    });

    it("applies a state query sent by a user, and answers after the patch", async () => {
        const { space, watcher, write } = spaceWithUsers(FilterType.ALL_USERS, {
            spaceUserId: "foo_1",
            name: "Alice",
        });

        const answer = await space.handleQuery(watcher, {
            id: 1,
            spaceName: "test",
            query: {
                $case: "spaceStateQuery",
                spaceStateQuery: {
                    spaceUserId: "foo_1",
                    query: { query: { $case: "raiseHand", raiseHand: { raised: true } } },
                },
            },
        });

        expect(answer.answer?.$case).toBe("spaceStateAnswer");
        expect(space.getState().raisedHands.map((entry) => entry.name)).toEqual(["Alice"]);
        expect(sentPatches(write)).toHaveLength(1);
    });

    it("answers an error when the query is refused", async () => {
        const { space, watcher } = spaceWithUsers(FilterType.LIVE_STREAMING_USERS, {
            spaceUserId: "foo_1",
            name: "Alice",
        });

        const answer = await space.handleQuery(watcher, {
            id: 1,
            spaceName: "test",
            query: {
                $case: "spaceStateQuery",
                spaceStateQuery: {
                    spaceUserId: "foo_1",
                    query: { query: { $case: "lowerHand", lowerHand: { targetSpaceUserId: "foo_2" } } },
                },
            },
        });

        expect(answer.answer?.$case).toBe("error");
    });

    it("records the kind a client declares, and refuses one outside the enum", async () => {
        const { space, watcher, write } = spaceWithUsers(FilterType.ALL_USERS, { spaceUserId: "foo_1", name: "Alice" });
        const setKind = (kind: string) =>
            space.handleQuery(watcher, {
                id: 1,
                spaceName: "test",
                query: {
                    $case: "spaceStateQuery",
                    spaceStateQuery: {
                        spaceUserId: "foo_1",
                        query: { query: { $case: "setKind", setKind: { kind } } },
                    },
                },
            });

        expect((await setKind("megaphone")).answer?.$case).toBe("spaceStateAnswer");
        expect((await setKind("megaphone")).answer?.$case).toBe("spaceStateAnswer");
        expect((await setKind("lobby")).answer?.$case).toBe("error");

        expect(space.getState().kind).toBe("megaphone");
        expect(sentPatches(write)).toEqual([[{ op: "add", path: "/kind", value: "megaphone" }]]);
    });

    it("takes the floor back from a holder whose stream stops", async () => {
        const { space, watcher } = spaceWithUsers(
            FilterType.LIVE_STREAMING_USERS,
            { spaceUserId: "speaker", name: "Sam", megaphoneState: true },
            { spaceUserId: "guest", name: "Gus" },
        );
        await space.handleQuery(watcher, {
            id: 1,
            spaceName: "test",
            query: {
                $case: "spaceStateQuery",
                spaceStateQuery: {
                    spaceUserId: "speaker",
                    query: { query: { $case: "giveFloor", giveFloor: { targetSpaceUserId: "guest" } } },
                },
            },
        });
        space.updateUser(watcher, SpaceUser.fromPartial({ spaceUserId: "guest", megaphoneState: true }), [
            "megaphoneState",
        ]);
        expect(space.getState().floorHolders).toHaveLength(1);

        space.updateUser(watcher, SpaceUser.fromPartial({ spaceUserId: "guest", megaphoneState: false }), [
            "megaphoneState",
        ]);

        expect(space.getState().floorHolders).toEqual([]);
    });

    it("drops a leaving user from the raised hands", () => {
        const { space, watcher } = spaceWithUsers(
            FilterType.ALL_USERS,
            { spaceUserId: "foo_1", name: "Alice" },
            { spaceUserId: "foo_2", name: "Bob" },
        );
        space.updateState((state) => {
            state.raisedHands.push({ spaceUserId: "foo_1", name: "Alice", at: 1 });
            state.raisedHands.push({ spaceUserId: "foo_2", name: "Bob", at: 2 });
        });

        space.removeUser(watcher, "foo_1");

        expect(space.getState().raisedHands.map((entry) => entry.spaceUserId)).toEqual(["foo_2"]);
    });
});
