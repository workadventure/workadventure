import type { BackToPusherSpaceMessage, SubMessage, PusherToBackSpaceMessage } from "@workadventure/messages";
import { FilterType, SpaceUser } from "@workadventure/messages";
import { describe, it, vi, expect } from "vitest";
import { mock } from "vitest-mock-extended";
import { emptySpaceState } from "@workadventure/shared-utils";
import { EventProcessor } from "../../src/pusher/models/EventProcessor";
import type { SpaceToBackForwarder } from "../../src/pusher/models/SpaceToBackForwarder";
import { SpaceToFrontDispatcher } from "../../src/pusher/models/SpaceToFrontDispatcher";
import type { BackSpaceConnection } from "../../src/pusher/models/Websocket/SocketData";
import { Space } from "../../src/pusher/models/Space";
import type { SpaceConnectionInterface } from "../../src/pusher/models/SpaceConnection";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

function connectedSpace(filterType = FilterType.ALL_USERS) {
    const emitInBatch = vi.fn<(message: SubMessage) => void>();
    const socket = mock<PusherWebSocket>({ emitInBatch });
    const member = { ...SpaceUser.fromPartial({ spaceUserId: "local", name: "Alice" }), lowercaseName: "alice" };
    const space = new Space(
        "world.hall",
        "hall",
        new EventProcessor(),
        filterType,
        vi.fn(),
        mock<SpaceConnectionInterface>(),
        "world",
    );
    space.users.set("local", member);
    space._localConnectedUser.set("local", socket);
    space._localConnectedUserWithSpaceUser.set(socket, member);
    space._localWatchers.add("local");
    return { dispatcher: space.dispatcher, space, socket, emitInBatch };
}

describe("avatar updates", () => {
    it.each(["init", "add"] as const)("replaces local layers during %s and subsequent updates", (action) => {
        const { dispatcher, space, socket } = connectedSpace();
        const local = space._localConnectedUserWithSpaceUser.get(socket);
        if (!local) throw new Error("missing local member");
        local.characterTextures = [{ id: "old", url: "old.png" }];
        space.users.clear();
        const spaceName = space.name;
        const user = SpaceUser.fromPartial({
            spaceUserId: "local",
            characterTextures: [
                { id: "body", url: "body.png" },
                { id: "hat", url: "hat.png" },
            ],
        });
        if (action === "init") {
            dispatcher.handleMessage({
                message: {
                    $case: "initSpaceUsersMessage",
                    initSpaceUsersMessage: { spaceName, users: [user], metadata: "{}", state: "" },
                },
            });
        } else {
            dispatcher.handleMessage({
                message: { $case: "addSpaceUserMessage", addSpaceUserMessage: { spaceName, user } },
            });
        }
        expect(space.users.get("local")).toBe(local);
        expect(local.characterTextures).toEqual(user.characterTextures);

        for (const characterTextures of [[{ id: "robot", url: "robot.png" }], []]) {
            dispatcher.handleMessage({
                message: {
                    $case: "updateSpaceUserMessage",
                    updateSpaceUserMessage: {
                        spaceName,
                        user: SpaceUser.fromPartial({ spaceUserId: "local", characterTextures }),
                        updateMask: ["characterTextures"],
                    },
                },
            });
            expect(local.characterTextures).toEqual(characterTextures);
        }
    });
});

describe("live streaming with audience feedback", () => {
    it("keeps role changes consistent with a fresh participant list", () => {
        const { space, dispatcher, emitInBatch, socket } = connectedSpace(
            FilterType.LIVE_STREAMING_USERS_WITH_FEEDBACK,
        );
        const local = space.users.get("local");
        if (!local) throw new Error("missing observer");
        local.attendeesState = true;
        const listener = SpaceUser.fromPartial({ spaceUserId: "listener", attendeesState: true });
        const host = SpaceUser.fromPartial({ spaceUserId: "host", megaphoneState: true });
        space.users.set("listener", { ...listener, lowercaseName: "listener" });
        space.users.set("host", { ...host, lowercaseName: "host" });

        const expectList = (ids: string[]) => {
            dispatcher.notifyMeInit(socket);
            expect(emitInBatch.mock.lastCall?.[0]).toMatchObject({
                message: {
                    initSpaceUsersMessage: { users: ids.map((spaceUserId) => ({ spaceUserId })) },
                },
            });
            emitInBatch.mockClear();
        };
        const expectChange = (action: "add" | "remove") => {
            const emitted = emitInBatch.mock.calls.map(([entry]) => {
                const message = entry.message;
                if (message?.$case === "addSpaceUserMessage")
                    return ["add", message.addSpaceUserMessage.user?.spaceUserId];
                if (message?.$case === "removeSpaceUserMessage")
                    return ["remove", message.removeSpaceUserMessage.spaceUserId];
                return [message?.$case];
            });
            expect(emitted).toEqual([
                [action, "local"],
                [action, "listener"],
            ]);
            emitInBatch.mockClear();
        };
        const setSpeaker = (megaphoneState: boolean) => {
            dispatcher.handleMessage({
                message: {
                    $case: "updateSpaceUserMessage",
                    updateSpaceUserMessage: {
                        spaceName: space.name,
                        user: SpaceUser.fromPartial({ spaceUserId: "local", megaphoneState }),
                        updateMask: ["megaphoneState"],
                    },
                },
            });
        };

        expectList(["host"]);
        setSpeaker(true);
        expectChange("add");
        expectList(["local", "listener", "host"]);
        setSpeaker(false);
        expectChange("remove");
        expectList(["host"]);
        setSpeaker(true);
        expectChange("add");
        dispatcher.handleMessage({
            message: {
                $case: "removeSpaceUserMessage",
                removeSpaceUserMessage: { spaceName: space.name, spaceUserId: "local" },
            },
        });
        expectChange("remove");
        expectList(["host"]);

        dispatcher.handleMessage({
            message: {
                $case: "addSpaceUserMessage",
                addSpaceUserMessage: {
                    spaceName: space.name,
                    user: SpaceUser.fromPartial({ spaceUserId: "local", megaphoneState: true }),
                },
            },
        });
        expectChange("add");
        expectList(["listener", "host", "local"]);
    });
});

describe("late and invalid space events", () => {
    const remote = SpaceUser.fromPartial({ spaceUserId: "remote", name: "Bob" });
    const spaceName = "world.hall";
    const mute = { event: { $case: "muteVideo", muteVideo: { force: false } } } as const;

    it.each<NonNullable<BackToPusherSpaceMessage["message"]>>([
        {
            $case: "addSpaceUserMessage",
            addSpaceUserMessage: {
                spaceName,
                user: SpaceUser.fromPartial({ spaceUserId: "local", name: "Duplicate" }),
            },
        },
        {
            $case: "updateSpaceUserMessage",
            updateSpaceUserMessage: { spaceName, user: remote, updateMask: ["name"] },
        },
        { $case: "removeSpaceUserMessage", removeSpaceUserMessage: { spaceName, spaceUserId: "remote" } },
        {
            $case: "privateEvent",
            privateEvent: { spaceName, sender: remote, receiverUserId: "gone", spaceEvent: mute },
        },
    ])("ignores a stale $case without changing membership or notifying the client", (message) => {
        const { dispatcher, space, emitInBatch } = connectedSpace();
        const warning = vi.spyOn(console, "warn").mockImplementation(() => {});
        try {
            dispatcher.handleMessage({ message });
            expect(warning).toHaveBeenCalledOnce();
            expect(Array.from(space.users.keys())).toEqual(["local"]);
            expect(space.users.get("local")?.name).toBe("Alice");
            expect(emitInBatch).not.toHaveBeenCalled();
        } finally {
            warning.mockRestore();
        }
    });

    it.each<NonNullable<BackToPusherSpaceMessage["message"]>>([
        { $case: "pingMessage", pingMessage: {} },
        { $case: "publicEvent", publicEvent: { spaceName, senderUserId: "remote", spaceEvent: { event: undefined } } },
        {
            $case: "privateEvent",
            privateEvent: { spaceName, sender: remote, receiverUserId: "local", spaceEvent: { event: undefined } },
        },
    ])("reports an invalid $case on the server without emitting a client error", (message) => {
        const { dispatcher, emitInBatch } = connectedSpace();
        const error = vi.spyOn(console, "error").mockImplementation(() => {});
        try {
            dispatcher.handleMessage({ message });
            expect(error).toHaveBeenCalledWith(expect.any(Error));
            expect(emitInBatch).not.toHaveBeenCalled();
        } finally {
            error.mockRestore();
        }
    });

    it("does not send a pending state snapshot to a replacement membership", async () => {
        const { dispatcher, space, socket, emitInBatch } = connectedSpace();
        const pending = dispatcher.notifyMeState(socket);
        space._localConnectedUserWithSpaceUser.set(socket, { ...remote, lowercaseName: "bob" });
        dispatcher.handleMessage({
            message: {
                $case: "initSpaceUsersMessage",
                initSpaceUsersMessage: { spaceName, users: [], metadata: "{}", state: "" },
            },
        });
        await pending;
        expect(emitInBatch).not.toHaveBeenCalled();
    });

    it("delivers a public event from a sender outside the local user list", () => {
        const { dispatcher, emitInBatch } = connectedSpace();
        const spaceEvent = {
            event: { $case: "spaceIsTyping" as const, spaceIsTyping: { isTyping: true, characterTextures: [] } },
        };
        dispatcher.handleMessage({
            message: { $case: "publicEvent", publicEvent: { spaceName, senderUserId: "remote", spaceEvent } },
        });
        expect(emitInBatch).toHaveBeenCalledExactlyOnceWith({
            message: { $case: "publicEvent", publicEvent: { spaceName: "hall", senderUserId: "remote", spaceEvent } },
        });
    });

    it("delivers the private sender snapshot even if the sender has since left", () => {
        const { dispatcher, emitInBatch } = connectedSpace();
        dispatcher.handleMessage({
            message: {
                $case: "privateEvent",
                privateEvent: { spaceName, sender: remote, receiverUserId: "local", spaceEvent: mute },
            },
        });
        expect(emitInBatch).toHaveBeenCalledOnce();
        expect(emitInBatch.mock.calls[0][0]).toMatchObject({
            message: {
                $case: "privateEvent",
                privateEvent: { spaceName: "hall", sender: remote, receiverUserId: "local", spaceEvent: mute },
            },
        });
    });
});

describe("SpaceToFrontDispatcher", () => {
    describe("handleMessage", () => {
        describe("addSpaceUserMessage", () => {
            it("should notify all users", () => {
                const callbackMap = new Map<string, (...args: unknown[]) => void>();

                const mockWriteFunction = vi.fn();

                const mockBackSpaceConnection = mock<BackSpaceConnection>({
                    write: mockWriteFunction,
                    on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                        callbackMap.set(event, callback);
                        return mockBackSpaceConnection;
                    }),
                });

                const mockEmitInBatch = vi.fn();

                const spaceUser = SpaceUser.fromPartial({
                    spaceUserId: "foo_1",
                });

                const mockSocket = mock<PusherWebSocket>({
                    emitInBatch: mockEmitInBatch,
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser,
                    }),
                });
                const mockSpace = {
                    users: new Map<string, SpaceUser>(),
                    _localWatchers: new Set<string>(["foo_1"]),
                    _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                    _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                    metadata: new Map(),
                    spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                    localName: "localTest",
                } as unknown as Space;

                const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());

                spaceDispatcher.handleMessage({
                    message: {
                        $case: "addSpaceUserMessage",
                        addSpaceUserMessage: {
                            spaceName: "test",
                            user: spaceUser,
                        },
                    },
                });
                expect(mockEmitInBatch).toHaveBeenCalledWith({
                    message: {
                        $case: "addSpaceUserMessage",
                        addSpaceUserMessage: { spaceName: "localTest", user: spaceUser },
                    },
                });
                expect(mockEmitInBatch).toHaveBeenCalledOnce();
            });
        });
        describe("updateSpaceUserMessage", () => {
            it("should notify all users", () => {
                const callbackMap = new Map<string, (...args: unknown[]) => void>();

                const mockWriteFunction = vi.fn();

                const mockBackSpaceConnection = mock<BackSpaceConnection>({
                    write: mockWriteFunction,
                    on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                        callbackMap.set(event, callback);
                        return mockBackSpaceConnection;
                    }),
                });

                const mockEmitInBatch = vi.fn();

                const spaceUser = SpaceUser.fromPartial({
                    spaceUserId: "foo_1",
                    name: "foo_1",
                });

                const updatedSpaceUser = SpaceUser.fromPartial({
                    spaceUserId: "foo_1",
                    name: "foo_2",
                });

                const mockSocket = mock<PusherWebSocket>({
                    emitInBatch: mockEmitInBatch,
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser,
                    }),
                });

                const mockSpace = {
                    users: new Map<string, SpaceUser>([["foo_1", spaceUser]]),
                    _localWatchers: new Set<string>(["foo_1"]),
                    _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                    metadata: new Map(),
                    spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                    localName: "localTest",
                } as unknown as Space;

                const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());

                spaceDispatcher.handleMessage({
                    message: {
                        $case: "updateSpaceUserMessage",
                        updateSpaceUserMessage: {
                            spaceName: "test",
                            user: updatedSpaceUser,
                            updateMask: ["name"],
                        },
                    },
                });

                expect(mockEmitInBatch).toHaveBeenCalledWith({
                    message: {
                        $case: "updateSpaceUserMessage",
                        updateSpaceUserMessage: {
                            spaceName: "localTest",
                            user: updatedSpaceUser,
                            updateMask: ["name"],
                        },
                    },
                });
                expect(mockEmitInBatch).toHaveBeenCalledOnce();
            });
        });
        describe("removeSpaceUserMessage", () => {
            it("should notify all users", () => {
                const callbackMap = new Map<string, (...args: unknown[]) => void>();

                const mockWriteFunction = vi.fn();

                const mockBackSpaceConnection = mock<BackSpaceConnection>({
                    write: mockWriteFunction,
                    on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                        callbackMap.set(event, callback);
                        return mockBackSpaceConnection;
                    }),
                });

                const mockEmitInBatch = vi.fn();

                const spaceUser = SpaceUser.fromPartial({
                    spaceUserId: "foo_1",
                    name: "foo_1",
                });

                const mockSocket = mock<PusherWebSocket>({
                    emitInBatch: mockEmitInBatch,
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser,
                    }),
                });

                const mockSpace = {
                    users: new Map<string, SpaceUser>([["foo_1", spaceUser]]),
                    _localWatchers: new Set<string>(["foo_1"]),
                    _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                    metadata: new Map(),
                    spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                    localName: "localTest",
                } as unknown as Space;

                const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());

                spaceDispatcher.handleMessage({
                    message: {
                        $case: "removeSpaceUserMessage",
                        removeSpaceUserMessage: {
                            spaceName: "test",
                            spaceUserId: "foo_1",
                        },
                    },
                });

                expect(mockEmitInBatch).toHaveBeenCalledWith({
                    message: {
                        $case: "removeSpaceUserMessage",
                        removeSpaceUserMessage: { spaceName: "localTest", spaceUserId: "foo_1" },
                    },
                });
                expect(mockEmitInBatch).toHaveBeenCalledOnce();
            });
        });
        describe("updateSpaceMetadataMessage", () => {
            it("should notify all users", () => {
                const callbackMap = new Map<string, (...args: unknown[]) => void>();

                const mockWriteFunction = vi.fn();

                const mockBackSpaceConnection = mock<BackSpaceConnection>({
                    write: mockWriteFunction,
                    on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                        callbackMap.set(event, callback);
                        return mockBackSpaceConnection;
                    }),
                });

                const mockEmitInBatch = vi.fn().mockImplementation((message: SubMessage) => {});

                const spaceUser = SpaceUser.fromPartial({
                    spaceUserId: "foo_1",
                    name: "foo_1",
                });

                const mockSocket = mock<PusherWebSocket>({
                    emitInBatch: mockEmitInBatch,
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser,
                    }),
                });

                const mockSpace = {
                    users: new Map<string, SpaceUser>([["foo_1", spaceUser]]),
                    _localWatchers: new Set<string>(["foo_1"]),
                    _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                    metadata: new Map(),
                    spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                    localName: "localTest",
                } as unknown as Space;

                const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());

                spaceDispatcher.handleMessage({
                    message: {
                        $case: "updateSpaceMetadataMessage",
                        updateSpaceMetadataMessage: {
                            spaceName: "test",
                            metadata: JSON.stringify({
                                foo: "bar",
                            }),
                        },
                    },
                });

                expect(mockEmitInBatch).toHaveBeenCalledWith({
                    message: {
                        $case: "updateSpaceMetadataMessage",
                        updateSpaceMetadataMessage: {
                            spaceName: "localTest",
                            metadata: JSON.stringify({ foo: "bar" }),
                        },
                    },
                });
                expect(mockEmitInBatch).toHaveBeenCalledOnce();
            });
        });
        describe("spaceStatePatchMessage", () => {
            it("applies the patch to the space copy, forwards it, and sends the patched state to a user who joins", async () => {
                const mockEmitInBatch = vi.fn();
                const mockSocket = mock<PusherWebSocket>({ emitInBatch: mockEmitInBatch });
                const mockSpace = {
                    users: new Map<string, SpaceUser>(),
                    _localWatchers: new Set<string>(),
                    _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                    _localConnectedUserWithSpaceUser: new Map(),
                    metadata: new Map(),
                    state: emptySpaceState(),
                    localName: "localTest",
                } as unknown as Space;
                const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());
                const entry = { spaceUserId: "foo_1", name: "Alice", at: 1 };
                const patch = JSON.stringify([{ op: "add", path: "/raisedHands/0", value: entry }]);

                spaceDispatcher.handleMessage({
                    message: {
                        $case: "initSpaceUsersMessage",
                        initSpaceUsersMessage: {
                            spaceName: "test",
                            users: [],
                            metadata: "{}",
                            state: JSON.stringify(emptySpaceState()),
                        },
                    },
                });
                spaceDispatcher.handleMessage({
                    message: {
                        $case: "spaceStatePatchMessage",
                        spaceStatePatchMessage: { spaceName: "test", patch },
                    },
                });

                expect(mockSpace.state.raisedHands).toEqual([entry]);
                expect(mockEmitInBatch).toHaveBeenCalledWith({
                    message: {
                        $case: "spaceStatePatchMessage",
                        spaceStatePatchMessage: { spaceName: "localTest", patch },
                    },
                });

                const newcomerEmitInBatch = vi.fn();
                const newcomer = mock<PusherWebSocket>({ emitInBatch: newcomerEmitInBatch });
                mockSpace._localConnectedUserWithSpaceUser.set(newcomer, {
                    ...SpaceUser.fromPartial({ spaceUserId: "new" }),
                    lowercaseName: "new",
                });
                await spaceDispatcher.notifyMeState(newcomer);
                expect(newcomerEmitInBatch).toHaveBeenCalledWith({
                    message: {
                        $case: "spaceStatePatchMessage",
                        spaceStatePatchMessage: {
                            spaceName: "localTest",
                            patch: JSON.stringify([{ op: "replace", path: "", value: mockSpace.state }]),
                        },
                    },
                });
                expect(mockSpace.state.raisedHands).toEqual([entry]);
            });
        });

        describe("kickOffMessage", () => {
            it("should forward the message to the space back", () => {
                const spaceUser = SpaceUser.fromPartial({
                    spaceUserId: "foo_1",
                });

                const mockEmitInBatch = vi.fn().mockImplementation((message: SubMessage) => {});

                const mockSocket = mock<PusherWebSocket>({
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser,
                        emitInBatch: mockEmitInBatch,
                    }),
                });

                const mockForwardToBackFunction = vi.fn().mockImplementation((message: PusherToBackSpaceMessage) => {});
                const mockForwarder = mock<SpaceToBackForwarder>({
                    forwardMessageToSpaceBack: mockForwardToBackFunction,
                });
                const mockSpace = {
                    name: "test",
                    users: new Map<string, SpaceUser>(),
                    _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                    _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([[mockSocket, spaceUser]]),
                    _localWatchers: new Set<string>(),
                    localName: "test",
                    forwarder: mockForwarder,
                } as unknown as Space;

                const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());
                spaceDispatcher.handleMessage({
                    message: {
                        $case: "kickOffMessage",
                        kickOffMessage: {
                            spaceName: "test",
                            userId: "foo_1",
                        },
                    },
                });

                expect(mockForwardToBackFunction).toHaveBeenCalledWith({
                    $case: "kickOffMessage",
                    kickOffMessage: {
                        spaceName: "test",
                        userId: "foo_1",
                    },
                });
            });
        });
        describe("publicEvent", () => {
            it("should forward the event to the space back", () => {
                const spaceUser = SpaceUser.fromPartial({
                    spaceUserId: "foo_1",
                });

                const spaceUser2 = SpaceUser.fromPartial({
                    spaceUserId: "foo_2",
                });

                const mockEmitInBatch = vi.fn().mockImplementation((message: SubMessage) => {});
                const mockEmitInBatch2 = vi.fn().mockImplementation((message: SubMessage) => {});

                const mockSocket = mock<PusherWebSocket>({
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser,
                        emitInBatch: mockEmitInBatch,
                    }),
                });

                const mockSocket2 = mock<PusherWebSocket>({
                    emitInBatch: mockEmitInBatch2,
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser2,
                    }),
                });

                const mockForwardToBackFunction = vi.fn().mockImplementation((message: PusherToBackSpaceMessage) => {});
                const mockForwarder = mock<SpaceToBackForwarder>({
                    forwardMessageToSpaceBack: mockForwardToBackFunction,
                });
                const mockSpace = {
                    name: "test",
                    users: new Map<string, SpaceUser>([
                        ["foo_1", spaceUser],
                        ["foo_2", spaceUser2],
                    ]),
                    _localConnectedUser: new Map<string, PusherWebSocket>([
                        ["foo_1", mockSocket],
                        ["foo_2", mockSocket2],
                    ]),
                    _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([
                        [mockSocket, spaceUser],
                        [mockSocket2, spaceUser2],
                    ]),
                    _localWatchers: new Set<string>(),
                    localName: "test",
                    forwarder: mockForwarder,
                } as unknown as Space;

                const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());
                spaceDispatcher.handleMessage({
                    message: {
                        $case: "publicEvent",
                        publicEvent: {
                            spaceName: "test",
                            senderUserId: "foo_1",
                            spaceEvent: {
                                event: {
                                    $case: "spaceMessage",
                                    spaceMessage: {
                                        message: "test",
                                        characterTextures: [],
                                    },
                                },
                            },
                        },
                    },
                });

                expect(mockEmitInBatch2).toHaveBeenCalledWith({
                    message: {
                        $case: "publicEvent",
                        publicEvent: {
                            spaceName: "test",
                            senderUserId: "foo_1",
                            spaceEvent: {
                                event: {
                                    $case: "spaceMessage",
                                    spaceMessage: {
                                        message: "test",
                                        characterTextures: [],
                                    },
                                },
                            },
                        },
                    },
                });

                expect(mockEmitInBatch2).toHaveBeenCalledOnce();
                expect(mockEmitInBatch).not.toHaveBeenCalled();
            });
        });
        describe("privateEvent", () => {
            it("should forward the event to the space back", () => {
                const spaceUser = SpaceUser.fromPartial({
                    spaceUserId: "foo_1",
                });

                const spaceUser2 = SpaceUser.fromPartial({
                    spaceUserId: "foo_2",
                });

                const spaceUser3 = SpaceUser.fromPartial({
                    spaceUserId: "foo_3",
                });

                const mockEmitInBatch = vi.fn();
                const mockEmitInBatch2 = vi.fn();

                const mockEmitInBatch3 = vi.fn();

                const mockSocket = mock<PusherWebSocket>({
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser,
                        emitInBatch: mockEmitInBatch,
                    }),
                });

                const mockSocket2 = mock<PusherWebSocket>({
                    emitInBatch: mockEmitInBatch2,
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser2,
                    }),
                });

                const mockSocket3 = mock<PusherWebSocket>({
                    getUserData: vi.fn().mockReturnValue({
                        spaceUser: spaceUser2,
                        emitInBatch: mockEmitInBatch3,
                    }),
                });

                const mockForwardToBackFunction = vi.fn();
                const mockForwarder = mock<SpaceToBackForwarder>({
                    forwardMessageToSpaceBack: mockForwardToBackFunction,
                });
                const mockSpace = {
                    name: "test",
                    users: new Map<string, SpaceUser>([
                        ["foo_1", spaceUser],
                        ["foo_2", spaceUser2],
                        ["foo_3", spaceUser3],
                    ]),
                    _localConnectedUser: new Map<string, PusherWebSocket>([
                        ["foo_1", mockSocket],
                        ["foo_2", mockSocket2],
                        ["foo_3", mockSocket3],
                    ]),
                    _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([
                        [mockSocket, spaceUser],
                        [mockSocket2, spaceUser2],
                        [mockSocket3, spaceUser3],
                    ]),
                    _localWatchers: new Set<string>(),
                    localName: "test",
                    forwarder: mockForwarder,
                } as unknown as Space;

                const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());
                spaceDispatcher.handleMessage({
                    message: {
                        $case: "privateEvent",
                        privateEvent: {
                            spaceName: "test",
                            sender: SpaceUser.fromPartial({
                                spaceUserId: "foo_1",
                                uuid: "uuid-foo-1",
                            }),
                            receiverUserId: "foo_2",
                            spaceEvent: {
                                event: {
                                    $case: "muteVideo",
                                    muteVideo: {
                                        force: true,
                                    },
                                },
                            },
                        },
                    },
                });

                expect(mockEmitInBatch2).toHaveBeenCalledWith({
                    message: {
                        $case: "privateEvent",
                        privateEvent: {
                            spaceName: "test",
                            sender: {
                                ...SpaceUser.fromPartial({
                                    spaceUserId: "foo_1",
                                    uuid: "uuid-foo-1",
                                }),
                                lowercaseName: "",
                            },
                            receiverUserId: "foo_2",
                            spaceEvent: {
                                event: {
                                    $case: "muteVideo",
                                    muteVideo: {
                                        force: true,
                                    },
                                },
                            },
                        },
                    },
                });

                expect(mockEmitInBatch2).toHaveBeenCalledOnce();
                expect(mockEmitInBatch).not.toHaveBeenCalled();
                expect(mockEmitInBatch3).not.toHaveBeenCalled();
            });
        });
    });
    describe("notifyMe", () => {
        it("should notify the user", () => {
            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
            });

            const spaceUser2 = SpaceUser.fromPartial({
                spaceUserId: "foo_2",
            });

            const mockEmitInBatch = vi.fn();

            const mockEmitInBatch2 = vi.fn();

            const mockSocket = mock<PusherWebSocket>({
                emitInBatch: mockEmitInBatch,
                getUserData: vi.fn().mockReturnValue({
                    spaceUser: spaceUser,
                }),
            });

            const mockSocket2 = mock<PusherWebSocket>({
                emitInBatch: mockEmitInBatch2,
                getUserData: vi.fn().mockReturnValue({
                    spaceUser: spaceUser2,
                }),
            });

            const mockSpace = {
                name: "test",
                users: new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser2],
                ]),
                _localConnectedUser: new Map<string, PusherWebSocket>([
                    ["foo_1", mockSocket],
                    ["foo_2", mockSocket2],
                ]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([
                    [mockSocket, spaceUser],
                    [mockSocket2, spaceUser2],
                ]),
                _localWatchers: new Set<string>(),
                localName: "test",
            } as unknown as Space;

            const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());
            spaceDispatcher.notifyMe(mockSocket, {
                message: {
                    $case: "publicEvent",
                    publicEvent: {
                        spaceName: "test",
                        senderUserId: "foo_1",
                        spaceEvent: {
                            event: {
                                $case: "spaceMessage",
                                spaceMessage: {
                                    message: "test",
                                    characterTextures: [],
                                },
                            },
                        },
                    },
                },
            });

            expect(mockEmitInBatch).toHaveBeenCalledWith({
                message: {
                    $case: "publicEvent",
                    publicEvent: {
                        spaceName: "test",
                        senderUserId: "foo_1",
                        spaceEvent: {
                            event: {
                                $case: "spaceMessage",
                                spaceMessage: {
                                    message: "test",
                                    characterTextures: [],
                                },
                            },
                        },
                    },
                },
            });

            expect(mockEmitInBatch).toHaveBeenCalledOnce();
            expect(mockEmitInBatch2).not.toHaveBeenCalled();
        });
    });
    describe("notifyMeAddUser", () => {
        it("should notify the user", () => {
            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
            });

            const spaceUser2 = SpaceUser.fromPartial({
                spaceUserId: "foo_2",
            });

            const mockEmitInBatch = vi.fn();

            const mockEmitInBatch2 = vi.fn();

            const mockSocket = mock<PusherWebSocket>({
                emitInBatch: mockEmitInBatch,
                getUserData: vi.fn().mockReturnValue({
                    spaceUser: spaceUser,
                }),
            });

            const mockSocket2 = mock<PusherWebSocket>({
                emitInBatch: mockEmitInBatch2,
                getUserData: vi.fn().mockReturnValue({
                    spaceUser: spaceUser2,
                }),
            });

            const mockSpace = {
                name: "test",
                users: new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser2],
                ]),
                _localConnectedUser: new Map<string, PusherWebSocket>([
                    ["foo_1", mockSocket],
                    ["foo_2", mockSocket2],
                ]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([
                    [mockSocket, spaceUser],
                    [mockSocket2, spaceUser2],
                ]),
                _localWatchers: new Set<string>(),
                localName: "test",
            } as unknown as Space;

            const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());
            spaceDispatcher.notifyMeAddUser(mockSocket, {
                ...spaceUser,
                lowercaseName: "foo_1",
            });

            expect(mockEmitInBatch).toHaveBeenCalledWith({
                message: {
                    $case: "addSpaceUserMessage",
                    addSpaceUserMessage: {
                        spaceName: "test",
                        user: {
                            ...spaceUser,
                            lowercaseName: "foo_1",
                        },
                    },
                },
            });

            expect(mockEmitInBatch).toHaveBeenCalledOnce();
            expect(mockEmitInBatch2).not.toHaveBeenCalled();
        });
    });
    describe("notifyAll", () => {
        it("should only notify users who are watching the space", () => {
            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
            });

            const spaceUser2 = SpaceUser.fromPartial({
                spaceUserId: "foo_2",
            });

            const mockEmitInBatch = vi.fn();

            const mockEmitInBatch2 = vi.fn();

            const mockSocket = mock<PusherWebSocket>({
                emitInBatch: mockEmitInBatch,
                getUserData: vi.fn().mockReturnValue({
                    spaceUser: spaceUser,
                }),
            });

            const mockSocket2 = mock<PusherWebSocket>({
                emitInBatch: mockEmitInBatch2,
                getUserData: vi.fn().mockReturnValue({
                    spaceUser: spaceUser2,
                }),
            });

            const mockSpace = {
                name: "test",
                users: new Map<string, SpaceUser>([
                    ["foo_1", spaceUser],
                    ["foo_2", spaceUser2],
                ]),
                _localConnectedUser: new Map<string, PusherWebSocket>([
                    ["foo_1", mockSocket],
                    ["foo_2", mockSocket2],
                ]),
                _localWatchers: new Set<string>(["foo_1"]),
                localName: "test",
            } as unknown as Space;

            const spaceDispatcher = new SpaceToFrontDispatcher(mockSpace, new EventProcessor());
            spaceDispatcher.notifyAll({
                message: {
                    $case: "addSpaceUserMessage",
                    addSpaceUserMessage: {
                        spaceName: "test",
                        user: {
                            ...spaceUser,
                        },
                    },
                },
            });

            expect(mockEmitInBatch).toHaveBeenCalledWith({
                message: {
                    $case: "addSpaceUserMessage",
                    addSpaceUserMessage: {
                        spaceName: "test",
                        user: {
                            ...spaceUser,
                        },
                    },
                },
            });

            expect(mockEmitInBatch).toHaveBeenCalledOnce();
            expect(mockEmitInBatch2).not.toHaveBeenCalled();

            mockSpace._localWatchers.add("foo_2");

            spaceDispatcher.notifyAll({
                message: {
                    $case: "addSpaceUserMessage",
                    addSpaceUserMessage: {
                        spaceName: "test",
                        user: {
                            ...spaceUser2,
                        },
                    },
                },
            });

            expect(mockEmitInBatch2).toHaveBeenCalledWith({
                message: {
                    $case: "addSpaceUserMessage",
                    addSpaceUserMessage: {
                        spaceName: "test",
                        user: {
                            ...spaceUser2,
                        },
                    },
                },
            });

            expect(mockEmitInBatch2).toHaveBeenCalledOnce();
        });
    });
});
