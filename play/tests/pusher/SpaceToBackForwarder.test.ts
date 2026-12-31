import type { PrivateSpaceEvent, PusherToBackSpaceMessage, SubMessage } from "@workadventure/messages";
import { FilterType, SpaceUser } from "@workadventure/messages";
import { describe, it, vi, expect } from "vitest";
import { mock } from "vitest-mock-extended";
import { Space } from "../../src/pusher/models/Space";
import type { SpaceConnectionInterface } from "../../src/pusher/models/SpaceConnection";
import type { Query } from "../../src/pusher/models/SpaceQuery";
import { SpaceToBackForwarder } from "../../src/pusher/models/SpaceToBackForwarder";
import type { SpaceToFrontDispatcher } from "../../src/pusher/models/SpaceToFrontDispatcher";
import type { BackSpaceConnection, SocketData } from "../../src/pusher/models/Websocket/SocketData";
import { eventProcessor } from "../../src/pusher/models/eventProcessorInit";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

//TODO : see if there are not too many repetitions in the tests
const flushPromises = () => new Promise(setImmediate);
describe("SpaceToBackForwarder", () => {
    describe("registerUser", () => {
        it("should throw an error if the user is already added", async () => {
            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUserId: "foo_1",
                }),
            });
            const mockSpace = mock<Space>({
                _localConnectedUser: new Map([["foo_1", mockSocket]]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([
                    [
                        mockSocket,
                        SpaceUser.fromPartial({
                            spaceUserId: "foo_1",
                        }),
                    ],
                ]),
                query: mock<Query>({
                    send: vi.fn().mockResolvedValue({
                        $case: "addSpaceUserAnswer",
                        addSpaceUserAnswer: {
                            spaceName: "test",
                            user: SpaceUser.fromPartial({
                                spaceUserId: "foo_1",
                            }),
                        },
                    }),
                }),
            });
            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            await expect(
                async () => await spaceForwarder.registerUser(mockSocket, FilterType.ALL_USERS),
            ).rejects.toThrow();
        });

        it("should throw an error when the space user id is not found", async () => {
            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUserId: undefined,
                }),
            });
            const mockSpace = mock<Space>({
                _localConnectedUser: new Map(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
            });
            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            await expect(
                async () => await spaceForwarder.registerUser(mockSocket, FilterType.ALL_USERS),
            ).rejects.toThrow();
        });

        it("should forward to back when spaceuserID is found and not already added", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUserId: "foo_1",
                    name: "foo_1",
                    spaces: new Set<string>(),
                }),
            });

            const mockSendQuery = vi.fn().mockResolvedValue({
                $case: "addSpaceUserAnswer",
                addSpaceUserAnswer: {
                    spaceName: "test",
                    user: SpaceUser.fromPartial({
                        spaceUserId: "foo_1",
                        name: "foo_1",
                    }),
                },
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
                query: mock<Query>({
                    send: mockSendQuery,
                }),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            await spaceForwarder.registerUser(mockSocket, FilterType.ALL_USERS);
            await flushPromises();

            expect(mockSendQuery).toHaveBeenCalledWith({
                $case: "addSpaceUserQuery",
                addSpaceUserQuery: {
                    spaceName: "test",
                    user: {
                        ...SpaceUser.fromPartial({
                            spaceUserId: "foo_1",
                            name: "foo_1",
                            color: "#f87ed1",
                        }),
                        lowercaseName: "foo_1",
                    },
                    filterType: FilterType.ALL_USERS,
                },
            });
            expect(mockSendQuery).toHaveBeenCalledOnce();
        });

        it("sends existing metadata on the first watch and deltas to members before they watch", async () => {
            const space = new Space(
                "world.hall",
                "hall",
                eventProcessor,
                FilterType.ALL_USERS,
                vi.fn(),
                mock<SpaceConnectionInterface>(),
                "world",
            );
            const emitInBatch = vi.fn();
            const client = mock<PusherWebSocket>({
                emitInBatch,
                getUserData: vi
                    .fn()
                    .mockReturnValue({ name: "Alice", spaceUserId: "alice", spaces: new Set<string>() }),
            });
            vi.spyOn(space.query, "send").mockResolvedValue({
                $case: "addSpaceUserAnswer",
                addSpaceUserAnswer: { spaceName: space.name, spaceUserId: "alice" },
            });
            vi.spyOn(space.forwarder, "addUserToNotify").mockImplementation(() => {});
            space.dispatcher.handleMessage({
                message: {
                    $case: "initSpaceUsersMessage",
                    initSpaceUsersMessage: {
                        spaceName: space.name,
                        users: [],
                        metadata: '{"topic":"maps","open":false}',
                        state: "",
                    },
                },
            });
            await space.forwarder.registerUser(client, FilterType.ALL_USERS);
            expect(emitInBatch).not.toHaveBeenCalled();
            const metadata = '{"open":true}';
            space.dispatcher.handleMessage({
                message: {
                    $case: "updateSpaceMetadataMessage",
                    updateSpaceMetadataMessage: { spaceName: space.name, metadata },
                },
            });
            expect(emitInBatch).toHaveBeenCalledExactlyOnceWith({
                message: {
                    $case: "updateSpaceMetadataMessage",
                    updateSpaceMetadataMessage: { spaceName: "hall", metadata },
                },
            });
            await space.handleWatch(client);
            expect(emitInBatch).toHaveBeenCalledTimes(2);
            expect(emitInBatch.mock.lastCall?.[0]).toMatchObject({
                message: {
                    $case: "initSpaceUsersMessage",
                    initSpaceUsersMessage: { spaceName: "hall", metadata: '{"topic":"maps","open":true}' },
                },
            });
        });

        it("should not send metadata to client when metadata is empty", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUserId: "foo_1",
                    name: "foo_1",
                    spaces: new Set<string>(),
                }),
            });

            const mockNotifyMeFunction = vi
                .fn()
                .mockImplementation((socket: PusherWebSocket, message: SubMessage) => {});

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
                dispatcher: mock<SpaceToFrontDispatcher>({
                    notifyMe: mockNotifyMeFunction,
                }),
                query: mock<Query>({
                    send: vi.fn().mockResolvedValue({
                        $case: "updateSpaceUserAnswer",
                        updateSpaceUserAnswer: {
                            spaceName: "test",
                            user: SpaceUser.fromPartial({
                                spaceUserId: "foo_1",
                                name: "foo_1",
                            }),
                            updateMask: ["name"],
                        },
                    }),
                }),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            await spaceForwarder.registerUser(mockSocket, FilterType.ALL_USERS);
            await flushPromises();

            expect(mockNotifyMeFunction).not.toHaveBeenCalled();
        });

        it("removes the user from the back when the join timed out, before a new attempt", async () => {
            const sent: PusherToBackSpaceMessage["message"][] = [];
            const connection = mock<BackSpaceConnection>({
                closed: false,
                write: vi.fn().mockImplementation(({ message }: PusherToBackSpaceMessage) => {
                    sent.push(message);
                    return true;
                }),
            });
            const space = new Space(
                "world.hall",
                "hall",
                eventProcessor,
                FilterType.ALL_USERS,
                vi.fn(),
                mock<SpaceConnectionInterface>({
                    getSpaceStreamToBackPromise: vi.fn().mockResolvedValue(connection),
                }),
                "world",
            );
            space.initSpace();
            const client = (id: string) => {
                const data = { name: id, spaceUserId: id, spaces: new Set<string>() };
                return mock<PusherWebSocket>({ getUserData: vi.fn().mockReturnValue(data) });
            };
            const queries = () =>
                sent.flatMap((message): { id: number; add?: string; remove?: string }[] => {
                    const query = message?.$case === "spaceQueryMessage" ? message.spaceQueryMessage : undefined;
                    switch (query?.query?.$case) {
                        case "addSpaceUserQuery":
                            return [{ id: query.id, add: query.query.addSpaceUserQuery.user?.spaceUserId }];
                        case "removeSpaceUserQuery":
                            return [{ id: query.id, remove: query.query.removeSpaceUserQuery.spaceUserId }];
                        default:
                            return [];
                    }
                });
            const accept = (spaceUserId: string) =>
                space.query.receiveAnswer(queries().at(-1)?.id ?? -1, {
                    $case: "addSpaceUserAnswer",
                    addSpaceUserAnswer: { spaceName: space.name, spaceUserId },
                });

            // Another member keeps the space registered on this pusher.
            const other = space.forwarder.registerUser(client("bob"), FilterType.ALL_USERS);
            await flushPromises();
            accept("bob");
            await other;

            const timeout = new AbortController();
            const timeoutSpy = vi.spyOn(AbortSignal, "timeout").mockReturnValueOnce(timeout.signal);
            try {
                const alice = client("alice");
                const late = space.forwarder.registerUser(alice, FilterType.ALL_USERS);
                await flushPromises();
                timeout.abort(new DOMException("The operation was aborted due to timeout", "TimeoutError"));
                await expect(late).rejects.toThrow("timeout");

                const retry = space.forwarder.registerUser(alice, FilterType.ALL_USERS);
                await flushPromises();
                accept("alice");
                await retry;
            } finally {
                timeoutSpy.mockRestore();
            }
            expect(queries().map(({ id, ...query }) => query)).toEqual([
                { add: "bob" },
                { add: "alice" },
                { remove: "alice" },
                { add: "alice" },
            ]);
        });

        it("does not remove a user whose join was refused by the back", async () => {
            const send = vi.fn().mockRejectedValue(new Error("Error received from the back: refused"));
            const space = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                _localWatchers: new Set<string>(),
                isEmpty: () => false,
                query: mock<Query>({ send }),
            } as unknown as Space;
            const client = mock<PusherWebSocket>({
                getUserData: vi
                    .fn()
                    .mockReturnValue({ name: "alice", spaceUserId: "alice", spaces: new Set<string>() }),
            });
            const forwarder = new SpaceToBackForwarder(space, eventProcessor);
            await expect(forwarder.registerUser(client, FilterType.ALL_USERS)).rejects.toThrow("refused");
            expect(send).toHaveBeenCalledOnce();
        });
    });

    describe("updateUser", () => {
        it("should forward to back when user is found and not already added", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUser,
                }),
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            spaceForwarder.updateUser(spaceUser, ["name"]);
            await flushPromises();

            expect(mockWriteFunction).toHaveBeenCalledWith(
                {
                    message: {
                        $case: "updateSpaceUserMessage",
                        updateSpaceUserMessage: { spaceName: "test", user: spaceUser, updateMask: ["name"] },
                    },
                },
                expect.any(Function),
            );
            expect(mockWriteFunction).toHaveBeenCalledOnce();
        });
        it("should throw an error when the user is not found in pusher local connected user", () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            expect(() => spaceForwarder.updateUser(spaceUser, ["name"])).toThrow();
        });
        it("should throw an error when the space user id is not found", () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: undefined,
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUser,
                }),
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            expect(() => spaceForwarder.updateUser(spaceUser, ["name"])).toThrow();
        });
    });

    describe("unregisterUser", () => {
        it("should throw an error when the space user id is not found", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: undefined,
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUser,
                }),
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            await expect(async () => await spaceForwarder.unregisterUser(mockSocket)).rejects.toThrow();
        });
        it("should throw an error when the user is not found in pusher local connected user", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUser,
                }),
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            await expect(async () => await spaceForwarder.unregisterUser(mockSocket)).rejects.toThrow();
        });
        it("should unregister user and send removeSpaceUserQuery when user is found in local connected users", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUserId: "foo_1",
                    spaces: new Set<string>(),
                }),
            });

            const mockSendQuery = vi.fn().mockResolvedValue({
                $case: "removeSpaceUserAnswer",
                removeSpaceUserAnswer: { spaceName: "test", spaceUserId: "foo_1" },
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                _localWatchers: new Map<string, PusherWebSocket>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
                query: mock<Query>({
                    send: mockSendQuery,
                }),
                cleanup: vi.fn(),
                isEmpty: vi.fn().mockReturnValue(true),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            await spaceForwarder.unregisterUser(mockSocket);
            await flushPromises();

            expect(mockSendQuery).toHaveBeenCalledWith({
                $case: "removeSpaceUserQuery",
                removeSpaceUserQuery: { spaceName: "test", spaceUserId: "foo_1" },
            });
            expect(mockSendQuery).toHaveBeenCalledOnce();
        });

        it("should send a single removeSpaceUserQuery when unregisterUser is called twice concurrently", async () => {
            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockReturnThis(),
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUserId: "foo_1",
                    spaces: new Set<string>(["test"]),
                }),
            });

            const spaceUser = SpaceUser.fromPartial({ spaceUserId: "foo_1", uuid: "uuid-foo_1", name: "foo" });

            let resolveRemoveQuery: (answer: unknown) => void = () => {};
            const mockSendQuery = vi.fn().mockImplementation(
                () =>
                    new Promise((resolve) => {
                        resolveRemoveQuery = resolve;
                    }),
            );

            const mockCleanup = vi.fn();
            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([[mockSocket, spaceUser]]),
                _localWatchers: new Set<string>(["foo_1"]),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
                query: mock<Query>({
                    send: mockSendQuery,
                }),
                cleanup: mockCleanup,
                isEmpty: vi.fn().mockReturnValue(true),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            // An explicit leave and the socket-close sweep both unregister the same socket while the
            // first removeSpaceUserQuery is still pending.
            const first = spaceForwarder.unregisterUser(mockSocket);
            const second = spaceForwarder.unregisterUser(mockSocket);
            await flushPromises();
            expect(mockSpace._localWatchers.has("foo_1")).toBe(false);

            resolveRemoveQuery({
                $case: "removeSpaceUserAnswer",
                removeSpaceUserAnswer: { spaceName: "test", spaceUserId: "foo_1" },
            });
            await Promise.all([first, second]);
            await flushPromises();

            expect(mockSendQuery).toHaveBeenCalledOnce();
            const deleteToNotifyWrites = mockWriteFunction.mock.calls.filter(
                (call) =>
                    (call[0] as { message: { $case: string } }).message.$case === "deleteSpaceUserToNotifyMessage",
            );
            expect(deleteToNotifyWrites).toHaveLength(1);
            expect(mockCleanup).toHaveBeenCalledOnce();

            // Once the first unregistration settled, a later call is a fresh attempt again.
            mockSendQuery.mockResolvedValue({
                $case: "removeSpaceUserAnswer",
                removeSpaceUserAnswer: { spaceName: "test", spaceUserId: "foo_1" },
            });
            await expect(spaceForwarder.unregisterUser(mockSocket)).resolves.toBeUndefined();
            expect(mockSendQuery).toHaveBeenCalledTimes(2);
        });

        it("shouldn't call cleanup when there are still local connected users", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });
            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUserId: "foo_1",
                    spaces: new Set<string>(),
                }),
            });
            const cleanupMock = vi.fn();
            const mockSendQuery = vi.fn().mockResolvedValue({
                $case: "removeSpaceUserAnswer",
                removeSpaceUserAnswer: { spaceName: "test", spaceUserId: "foo_1" },
            });
            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>([
                    ["foo_1", mockSocket],
                    ["foo_2", mockSocket],
                ]),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([
                    [
                        mockSocket,
                        SpaceUser.fromPartial({
                            spaceUserId: "foo_1",
                        }),
                    ],
                    [
                        mockSocket,
                        SpaceUser.fromPartial({
                            spaceUserId: "foo_2",
                        }),
                    ],
                ]),
                _localWatchers: new Map<string, PusherWebSocket>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
                cleanup: cleanupMock,
                query: mock<Query>({
                    send: mockSendQuery,
                }),
                isEmpty: vi.fn().mockReturnValue(false),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            await spaceForwarder.unregisterUser(mockSocket);
            await flushPromises();

            expect(cleanupMock).not.toHaveBeenCalled();
            expect(mockSendQuery).toHaveBeenCalledOnce();
            expect(mockSendQuery).toHaveBeenCalledWith({
                $case: "removeSpaceUserQuery",
                removeSpaceUserQuery: { spaceName: "test", spaceUserId: "foo_1" },
            });
        });
    });

    describe("forwardMessageToSpaceBack", () => {
        it("should forward to back", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                _localWatchers: new Map<string, PusherWebSocket>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            spaceForwarder.forwardMessageToSpaceBack({
                $case: "updateSpaceMetadataPusherToBackMessage",
                updateSpaceMetadataPusherToBackMessage: {
                    senderId: "",
                    spaceName: "test",
                    metadata: JSON.stringify({
                        "metadata-1": "value-1",
                    }),
                },
            });
            await flushPromises();

            expect(mockWriteFunction).toHaveBeenCalledWith(
                {
                    message: {
                        $case: "updateSpaceMetadataPusherToBackMessage",
                        updateSpaceMetadataPusherToBackMessage: {
                            senderId: "",
                            spaceName: "test",
                            metadata: JSON.stringify({
                                "metadata-1": "value-1",
                            }),
                        },
                    },
                },
                expect.any(Function),
            );
            expect(mockWriteFunction).toHaveBeenCalledOnce();
        });

        it("should throw an error when spaceStreamToBackPromise is undefined", () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                _localWatchers: new Map<string, PusherWebSocket>(),
                spaceStreamToBackPromise: undefined,
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            expect(() =>
                spaceForwarder.forwardMessageToSpaceBack({
                    $case: "updateSpaceMetadataPusherToBackMessage",
                    updateSpaceMetadataPusherToBackMessage: {
                        senderId: "",
                        spaceName: "test",
                        metadata: JSON.stringify({
                            "metadata-1": "value-1",
                        }),
                    },
                }),
            ).toThrow();
        });

        it("should not write when the space back connection is closed", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();
            const consoleWarnSpy = vi.spyOn(console, "warn").mockImplementation(() => undefined);

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: true,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>(),
                _localWatchers: new Map<string, PusherWebSocket>(),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            spaceForwarder.forwardMessageToSpaceBack({
                $case: "updateSpaceMetadataPusherToBackMessage",
                updateSpaceMetadataPusherToBackMessage: {
                    senderId: "",
                    spaceName: "test",
                    metadata: JSON.stringify({
                        "metadata-1": "value-1",
                    }),
                },
            });
            await flushPromises();

            expect(mockWriteFunction).not.toHaveBeenCalled();
            expect(consoleWarnSpy).toHaveBeenCalledWith(
                "Trying to forward message to space back but the connection is closed",
                {
                    spaceName: "test",
                    messageCase: "updateSpaceMetadataPusherToBackMessage",
                },
            );

            consoleWarnSpy.mockRestore();
        });
    });

    describe("syncLocalUsersWithServer", () => {
        it("should forward to back", async () => {
            const callbackMap = new Map<string, (...args: unknown[]) => void>();

            const mockWriteFunction = vi.fn();

            const mockBackSpaceConnection = mock<BackSpaceConnection>({
                write: mockWriteFunction,
                closed: false,
                on: vi.fn().mockImplementation((event: string, callback: (...args: unknown[]) => void) => {
                    callbackMap.set(event, callback);
                    return mockBackSpaceConnection;
                }),
            });

            const spaceUser = SpaceUser.fromPartial({
                spaceUserId: "foo_1",
            });

            const mockSocket = mock<PusherWebSocket>({
                getUserData: vi.fn().mockReturnValue({
                    spaceUserId: "foo_1",
                }),
            });

            const mockSpace = {
                name: "test",
                _localConnectedUser: new Map<string, PusherWebSocket>([["foo_1", mockSocket]]),
                _localWatchers: new Map<string, PusherWebSocket>(),
                _localConnectedUserWithSpaceUser: new Map<PusherWebSocket, SpaceUser>([[mockSocket, spaceUser]]),
                spaceStreamToBackPromise: Promise.resolve(mockBackSpaceConnection),
                metadata: new Map(),
            } as unknown as Space;

            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);

            spaceForwarder.syncLocalUsersWithServer([spaceUser]);
            await flushPromises();

            expect(mockWriteFunction).toHaveBeenCalledWith(
                {
                    message: {
                        $case: "syncSpaceUsersMessage",
                        syncSpaceUsersMessage: { spaceName: "test", users: [spaceUser] },
                    },
                },
                expect.any(Function),
            );
            expect(mockWriteFunction).toHaveBeenCalledOnce();
        });
    });

    describe("sendPrivateEvent", () => {
        const kickOffUser = (tags: string[]) => {
            const mockSpace = {
                name: "test",
                users: new Map([["foo_1", { spaceUserId: "foo_1", tags }]]),
            } as unknown as Space;
            const spaceForwarder = new SpaceToBackForwarder(mockSpace, eventProcessor);
            const forwardSpy = vi.spyOn(spaceForwarder, "forwardMessageToSpaceBack").mockImplementation(() => {});
            const send = () =>
                spaceForwarder.sendPrivateEvent(
                    {
                        spaceName: "test",
                        receiverUserId: "foo_2",
                        spaceEvent: { event: { $case: "kickOffUser", kickOffUser: {} } },
                    },
                    { spaceUserId: "foo_1" } as SocketData,
                );
            return { send, forwardSpy };
        };

        it("should forward kickOffUser sent by a non-admin, the back checks the meeting room moderator tag", () => {
            const { send, forwardSpy } = kickOffUser([]);
            send();
            expect(forwardSpy).toHaveBeenCalledOnce();
        });

        it("should forward kickOffUser sent by an admin", () => {
            const { send, forwardSpy } = kickOffUser(["admin"]);
            send();
            expect(forwardSpy).toHaveBeenCalledOnce();
        });

        const forwarded = (event: NonNullable<PrivateSpaceEvent["event"]>) => {
            const space = {
                name: "test",
                users: new Map([["foo_1", { spaceUserId: "foo_1", name: "Foo", characterTextures: [] }]]),
            } as unknown as Space;
            const forwarder = new SpaceToBackForwarder(space, eventProcessor);
            const forward = vi.spyOn(forwarder, "forwardMessageToSpaceBack").mockImplementation(() => {});
            forwarder.sendPrivateEvent({ spaceName: "test", receiverUserId: "foo_2", spaceEvent: { event } }, {
                spaceUserId: "foo_1",
            } as SocketData);
            return forward.mock.calls.length === 1;
        };
        const signal = { signal: "{}", connectionId: "c1" };

        it.each<NonNullable<PrivateSpaceEvent["event"]>>([
            { $case: "webRtcSignal", webRtcSignal: signal },
            { $case: "webRtcScreenSharingSignal", webRtcScreenSharingSignal: signal },
            { $case: "muteAudio", muteAudio: { force: false } },
            { $case: "muteVideo", muteVideo: { force: false } },
            { $case: "blockUserMessage", blockUserMessage: {} },
            { $case: "unblockUserMessage", unblockUserMessage: {} },
            {
                $case: "proximityFileTransferOffer",
                proximityFileTransferOffer: {
                    transferId: "t",
                    fileName: "a.png",
                    mimeType: "image/png",
                    size: 1,
                    characterTextures: [],
                },
            },
            { $case: "proximityFileTransferSignal", proximityFileTransferSignal: { transferId: "t", ...signal } },
            { $case: "proximityFileTransferDecline", proximityFileTransferDecline: { transferId: "t" } },
        ])("forwards $$case, which the front emits", (event) => {
            expect(forwarded(event)).toBe(true);
        });

        it.each<NonNullable<PrivateSpaceEvent["event"]>>([
            {
                $case: "webRtcStartMessage",
                webRtcStartMessage: { userId: "foo_1", initiator: true, connectionId: "c1" },
            },
            { $case: "webRtcDisconnectMessage", webRtcDisconnectMessage: { userId: "foo_1" } },
            { $case: "communicationStrategyMessage", communicationStrategyMessage: { strategy: "LIVEKIT" } },
            { $case: "switchMessage", switchMessage: { strategy: "LIVEKIT" } },
            { $case: "finalizeSwitchMessage", finalizeSwitchMessage: { strategy: "WEBRTC" } },
            {
                $case: "livekitInvitationMessage",
                livekitInvitationMessage: { token: "t", serverUrl: "wss://media.invalid" },
            },
            { $case: "livekitDisconnectMessage", livekitDisconnectMessage: {} },
            { $case: "addSpaceUserMessage", addSpaceUserMessage: { spaceName: "test", user: undefined } },
            {
                $case: "updateSpaceUserMessage",
                updateSpaceUserMessage: { spaceName: "test", user: undefined, updateMask: [] },
            },
            { $case: "removeSpaceUserMessage", removeSpaceUserMessage: { spaceName: "test", spaceUserId: "foo_2" } },
            { $case: "meetingConnectionRestartMessage", meetingConnectionRestartMessage: {} },
            { $case: "recordingUnexpectedlyStoppedMessage", recordingUnexpectedlyStoppedMessage: {} },
        ])("does not forward $$case, which only the server sends", (event) => {
            expect(forwarded(event)).toBe(false);
        });
    });
});
