// @vitest-environment jsdom
import type { MatrixClient, Room } from "matrix-js-sdk";
import {
    ClientEvent,
    ConnectionError,
    HttpApiEvent,
    EventType,
    MatrixError,
    PendingEventOrdering,
    RoomEvent,
    SyncState,
} from "matrix-js-sdk";
import * as Sentry from "@sentry/svelte";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { KnownMembership } from "matrix-js-sdk/lib/types";
import type { Readable } from "svelte/store";
import { get, readable, writable } from "svelte/store";
import type { AvailabilityStatus } from "@workadventure/messages";
import { MatrixChatConnection } from "../MatrixChatConnection";
import { MatrixRoomFolder } from "../MatrixRoomFolder";
import type { CreateRoomOptions } from "../../ChatConnection";
import type { MatrixChatRoom } from "../MatrixChatRoom";
import { MatrixChatRoom as MatrixChatRoomClass } from "../MatrixChatRoom";
import { selectedRoomStore } from "../../../Stores/SelectRoomStore";
import type { MatrixSecurity } from "../MatrixSecurity";
import type { RequestedStatus } from "../../../../Rules/StatusRules/statusRules";

vi.mock("@sentry/svelte", () => ({ captureException: vi.fn() }));

vi.mock("../../../../Phaser/Game/GameManager", () => {
    return {
        gameManager: {
            getCurrentGameScene: () => ({}),
        },
    };
});

vi.mock("../../../../Phaser/Entity/CharacterLayerManager", () => {
    return {
        CharacterLayerManager: {
            wokaBase64(): Promise<string> {
                return Promise.resolve("");
            },
        },
    };
});

vi.mock(
    "../../../../Enum/EnvironmentVariable.ts",
    () => import("../../../../../../tests/front/mocks/frontEnvironmentVariableMock"),
);

vi.mock("../../../Stores/ChatStore.ts", () => {
    return {
        selectedRoomStore: writable(undefined),
    };
});
describe("MatrixChatConnection", () => {
    const flushPromises = () => new Promise(setImmediate);

    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    const basicStatusStore: Readable<
        | AvailabilityStatus.ONLINE
        | AvailabilityStatus.SILENT
        | AvailabilityStatus.AWAY
        | AvailabilityStatus.JITSI
        | AvailabilityStatus.BBB
        | AvailabilityStatus.DENY_PROXIMITY_MEETING
        | AvailabilityStatus.SPEAKER
        | AvailabilityStatus.LIVEKIT
        | RequestedStatus
    > = {
        subscribe: vi.fn(),
    };

    const basicMockMatrixSecurity = {
        isEncryptionRequiredAndNotSet: false,
        updateMatrixClientStore: vi.fn(),
    } as unknown as MatrixSecurity;

    const getMatrixConnection = async (
        clientPromise: Promise<MatrixClient>,
        matrixSecurity = basicMockMatrixSecurity,
    ) => {
        const matrixChatConnection = new MatrixChatConnection(clientPromise, basicStatusStore, matrixSecurity);
        await matrixChatConnection.init();
        return matrixChatConnection;
    };
    describe("Constructor", () => {
        const directChatRoom = {
            id: "directChatRoom",
            type: readable("direct"),
            myMembership: readable(KnownMembership.Join),
        } as unknown as MatrixChatRoom;
        const InviteDirectChatRoom = {
            id: "InviteDirectChatRoom",
            type: readable("direct"),
            myMembership: readable(KnownMembership.Invite),
        } as unknown as MatrixChatRoom;
        const multipleChatRoom = {
            id: "multipleChatRoom",
            type: readable("multiple"),
            myMembership: readable(KnownMembership.Join),
        } as unknown as MatrixChatRoom;
        const InviteMultipleChatRoom = {
            id: "InviteMultipleChatRoom",
            type: readable("multiple"),
            myMembership: readable(KnownMembership.Invite),
        } as unknown as MatrixChatRoom;

        beforeAll(() => {
            vi.restoreAllMocks();
        });

        it("should contains all room with type direct and KnownMembership = join from roomList in directRooms", async () => {
            const mockMatrixClient = {} as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);
            const matrixChatConnection = await getMatrixConnection(clientPromise);

            //set matrixChatConnection RoomList
            matrixChatConnection["roomList"].set(directChatRoom.id, directChatRoom);
            matrixChatConnection["roomList"].set(InviteDirectChatRoom.id, InviteDirectChatRoom);
            matrixChatConnection["roomList"].set(multipleChatRoom.id, multipleChatRoom);
            matrixChatConnection["roomList"].set(InviteMultipleChatRoom.id, InviteMultipleChatRoom);

            // createJoinedRoomsReadable defers updates with queueMicrotask; flush after roomList changes.
            await Promise.resolve();

            expect(get(matrixChatConnection["directRooms"])).toHaveLength(1);

            matrixChatConnection["roomList"].set(directChatRoom.id + "2", directChatRoom);

            await Promise.resolve();

            expect(get(matrixChatConnection["directRooms"])).toHaveLength(2);
            expect(get(matrixChatConnection["directRooms"]).includes(directChatRoom)).toBeTruthy();

            expect(get(matrixChatConnection["directRooms"]).includes(InviteMultipleChatRoom)).toBeFalsy();
            expect(get(matrixChatConnection["directRooms"]).includes(multipleChatRoom)).toBeFalsy();
            expect(get(matrixChatConnection["directRooms"]).includes(InviteDirectChatRoom)).toBeFalsy();
        });
        it("should contains all room with type multiple and KnownMembership = join from roomList in rooms", async () => {
            const mockMatrixClient = {} as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);
            const matrixChatConnection = await getMatrixConnection(clientPromise);

            //set matrixChatConnection RoomList
            matrixChatConnection["roomList"].set(directChatRoom.id, directChatRoom);
            matrixChatConnection["roomList"].set(InviteDirectChatRoom.id, InviteDirectChatRoom);
            matrixChatConnection["roomList"].set(multipleChatRoom.id, multipleChatRoom);
            matrixChatConnection["roomList"].set(InviteMultipleChatRoom.id, InviteMultipleChatRoom);

            // Unlike directRooms (constructor subscribes for unread sync), `rooms` has no subscriber until first read.
            // Prime so roomList updates schedule the join-list microtask before we flush.
            get(matrixChatConnection["rooms"]);
            await Promise.resolve();

            expect(get(matrixChatConnection["rooms"])).toHaveLength(1);

            matrixChatConnection["roomList"].set(multipleChatRoom.id + "2", multipleChatRoom);

            await Promise.resolve();

            expect(get(matrixChatConnection["rooms"])).toHaveLength(2);
            expect(get(matrixChatConnection["rooms"]).includes(multipleChatRoom)).toBeTruthy();

            expect(get(matrixChatConnection["rooms"]).includes(InviteMultipleChatRoom)).toBeFalsy();
            expect(get(matrixChatConnection["rooms"]).includes(directChatRoom)).toBeFalsy();
            expect(get(matrixChatConnection["rooms"]).includes(InviteDirectChatRoom)).toBeFalsy();
        });
        it("should contains all room with KnownMembership = invite from roomList in invitations", async () => {
            const mockMatrixClient = {} as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);
            const matrixChatConnection = await getMatrixConnection(clientPromise);

            //set matrixChatConnection RoomList
            matrixChatConnection["roomList"].set(directChatRoom.id, directChatRoom);
            matrixChatConnection["roomList"].set(InviteDirectChatRoom.id, InviteDirectChatRoom);
            matrixChatConnection["roomList"].set(multipleChatRoom.id, multipleChatRoom);
            matrixChatConnection["roomList"].set(InviteMultipleChatRoom.id, InviteMultipleChatRoom);

            expect(get(matrixChatConnection["invitations"])).toHaveLength(2);

            expect(get(matrixChatConnection["invitations"]).includes(InviteMultipleChatRoom)).toBeTruthy();
            expect(get(matrixChatConnection["invitations"]).includes(InviteDirectChatRoom)).toBeTruthy();

            expect(get(matrixChatConnection["invitations"]).includes(multipleChatRoom)).toBeFalsy();
            expect(get(matrixChatConnection["invitations"]).includes(directChatRoom)).toBeFalsy();

            matrixChatConnection["roomList"].set(InviteMultipleChatRoom.id + "2", InviteMultipleChatRoom);
            expect(get(matrixChatConnection["invitations"])).toHaveLength(3);
        });
        it("should set isEncryptionRequiredAndNotSet with value of isEncryptionRequiredAndNotSet from matrixSecurity", async () => {
            const mockMatrixClient = {} as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const mockMatrixSecurity = {
                isEncryptionRequiredAndNotSet: false,
                updateMatrixClientStore: vi.fn(),
            } as unknown as MatrixSecurity;

            const matrixChatConnection = await getMatrixConnection(clientPromise, mockMatrixSecurity);

            expect(matrixChatConnection["isEncryptionRequiredAndNotSet"]).toBe(
                mockMatrixSecurity.isEncryptionRequiredAndNotSet,
            );
        });
        it.each([[true], [false]])(
            "should set isEncryptionRequiredAndNotSet with value of isEncryptionRequiredAndNotSet from matrixSecurity ",
            async (expected) => {
                const mockMatrixClient = {} as unknown as MatrixClient;

                const clientPromise = Promise.resolve(mockMatrixClient);

                const mockMatrixSecurity = {
                    isEncryptionRequiredAndNotSet: expected,
                    updateMatrixClientStore: vi.fn(),
                } as unknown as MatrixSecurity;

                const matrixChatConnection = await getMatrixConnection(clientPromise, mockMatrixSecurity);

                expect(matrixChatConnection["isEncryptionRequiredAndNotSet"]).toBe(expected);
            },
        );

        it("should call startMatrixClient when client promise resolve", async () => {
            const mockMatrixClient = {} as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const startMatrixClientSpy = vi.spyOn(MatrixChatConnection.prototype, "startMatrixClient");

            await getMatrixConnection(clientPromise);

            await clientPromise;
            expect(startMatrixClientSpy).toHaveBeenCalledOnce();
        });
        it("should not call startMatrixClient when client promise reject", async () => {
            const clientPromise = Promise.reject(new Error(""));

            const startMatrixClientSpy = vi.spyOn(MatrixChatConnection.prototype, "startMatrixClient");

            await getMatrixConnection(clientPromise);

            await expect(clientPromise).rejects.toThrow();
            expect(startMatrixClientSpy).not.toHaveBeenCalled();
        });
    });

    describe("init", () => {
        it("should not put the chat on error when the profile sync with the Woka fails", async () => {
            const getProfileInfo = vi.fn().mockRejectedValue(new Error("profile sync failed"));
            const mockMatrixClient = {
                isGuest: vi.fn().mockReturnValue(false),
                getSafeUserId: vi.fn().mockReturnValue("@alice:matrix.example"),
                getProfileInfo,
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
            } as unknown as MatrixClient;

            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));

            expect(getProfileInfo).toHaveBeenCalled();
            expect(get(matrixChatConnection.connectionStatus)).not.toBe("ON_ERROR");
        });

        it("should not wait for the initial sync once the session is logged out", async () => {
            const handlers = new Map<string, (error: MatrixError) => void>();
            const mockMatrixClient = {
                isGuest: vi.fn().mockReturnValue(false),
                getSafeUserId: vi.fn().mockReturnValue("@alice:matrix.example"),
                getProfileInfo: vi.fn().mockResolvedValue({}),
                on: vi.fn((event: string, handler: (error: MatrixError) => void) => handlers.set(event, handler)),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                // The homeserver rejects the access token as soon as the client starts: the sync never completes.
                startClient: vi.fn(() => {
                    handlers.get(HttpApiEvent.SessionLoggedOut)?.(
                        new MatrixError({ errcode: "M_UNKNOWN_TOKEN", error: "Invalid access token passed." }, 401),
                    );
                }),
                isInitialSyncComplete: vi.fn().mockReturnValue(false),
            } as unknown as MatrixClient;

            // Without the early exit, init() would poll for the 30s initial sync timeout, far past this test's.
            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));

            expect(get(matrixChatConnection.connectionStatus)).toBe("ON_ERROR");
        });
    });

    describe("startMatrixClient", () => {
        it.each([
            [ClientEvent.Sync],
            [ClientEvent.Room],
            [ClientEvent.DeleteRoom],
            [RoomEvent.MyMembership],
            [RoomEvent.Name],
            ["RoomState.events"],
        ])("should call this.client.on for event %s", async (expectedEventName) => {
            const onMock = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: onMock,
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            onMock.mockRestore();
            await matrixChatConnection.startMatrixClient();

            expect(onMock.mock.calls.some(([eventName, _]) => eventName === expectedEventName)).toBeTruthy();
        });
        it("should start store from matrix client", async () => {
            const startUpMock = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: startUpMock,
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;
            startUpMock.mockRestore();
            await matrixChatConnection.startMatrixClient();

            expect(startUpMock).toHaveBeenCalledOnce();
        });

        it("should init crypto", async () => {
            const initCryptoMock = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: initCryptoMock,
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;
            await flushPromises();
            initCryptoMock.mockRestore();
            await matrixChatConnection.startMatrixClient();

            expect(initCryptoMock).toHaveBeenCalledOnce();
        });
        it("should start client with options", async () => {
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            await flushPromises();

            mockStartClient.mockRestore();
            await matrixChatConnection.startMatrixClient();

            expect(mockStartClient).toHaveBeenCalledOnce();

            expect(mockStartClient).toHaveBeenCalledWith({
                threadSupport: true,
                pendingEventOrdering: PendingEventOrdering.Detached,
                lazyLoadMembers: true,
            });
        });
    });

    describe("computeInitialState", () => {
        it("should add encryption option to initial state when encrypt from roomOptions is true", async () => {
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            const roomOptions = {
                encrypt: true,
            };

            expect(matrixChatConnection["computeInitialState"](roomOptions)).toContainEqual({
                type: EventType.RoomEncryption,
                content: { algorithm: "m.megolm.v1.aes-sha2" },
            });
        });
        it("should not add encryption option to initial state when encrypt from roomOptions is false", async () => {
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            const roomOptions = {
                encrypt: false,
            };

            expect(matrixChatConnection["computeInitialState"](roomOptions)).not.toContainEqual({
                type: EventType.RoomEncryption,
                content: { algorithm: "m.megolm.v1.aes-sha2" },
            });
        });
        it("should add historyVisibility option to initial state when historyVisibility from roomOptions is defined", async () => {
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            const roomOptions = {
                historyVisibility: "joined",
            } as unknown as CreateRoomOptions;

            expect(matrixChatConnection["computeInitialState"](roomOptions)).toContainEqual({
                type: EventType.RoomHistoryVisibility,
                content: { history_visibility: roomOptions.historyVisibility },
            });
        });

        it("should not add historyVisibility option to initial state when historyVisibility from roomOptions is undefined", async () => {
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            const roomOptions = {} as unknown as CreateRoomOptions;

            expect(
                matrixChatConnection["computeInitialState"](roomOptions).find(
                    (option) => option.type === EventType.RoomHistoryVisibility,
                ),
            ).toEqual(undefined);
        });
    });

    describe("createRoom", () => {
        it("should reject promise when roomOptions is undefined", async () => {
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await expect(matrixChatConnection.createRoom()).rejects.toThrowError("CreateRoomOptions is empty");
        });

        it("should return client.createRoom Reject error when roomOptions is defined but name is undefined", async () => {
            const expected = {
                room_id: "1",
            };
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(expected),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            await expect(matrixChatConnection.createRoom({})).rejects.toThrowError("Room name is undefined");
        });
        it("should return client.createRoom Result when roomOptions is defined", async () => {
            const expected = {
                room_id: "1",
            };
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                off: vi.fn(),
                on: vi.fn((_, callback) => {
                    callback(SyncState.Syncing);
                }),
                once: vi.fn().mockImplementation((_, callback) => {
                    callback(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(expected),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;
            // No sync in this mock: the room never shows up in the room list.
            vi.spyOn(
                matrixChatConnection as unknown as {
                    waitForPlacedRoom: (roomId: string) => Promise<undefined>;
                },
                "waitForPlacedRoom",
            ).mockResolvedValue(undefined);
            expect(await matrixChatConnection.createRoom({ name: "Test" })).toEqual(expected);
        });

        it("should not hand back an encrypted room before its encryption event has synced", async () => {
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: { startup: vi.fn() },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
            } as unknown as MatrixClient;
            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));

            // The server sent the room with its creator only: the encryption event comes on a later sync.
            const isEncrypted = writable(false);
            const placedRoom = Object.assign(Object.create(MatrixChatRoomClass.prototype) as MatrixChatRoom, {
                isEncrypted,
            });
            vi.spyOn(
                matrixChatConnection as unknown as { findRoomOrFolder: (roomId: string) => Promise<MatrixChatRoom> },
                "findRoomOrFolder",
            ).mockResolvedValue(placedRoom);
            const waitForPlacedRoom = (encrypted: boolean) =>
                (
                    matrixChatConnection as unknown as {
                        waitForPlacedRoom: (
                            roomId: string,
                            parentSpaceID: string | undefined,
                            encrypted: boolean,
                            deadline: number,
                        ) => Promise<MatrixChatRoom | undefined>;
                    }
                ).waitForPlacedRoom("!room:server", undefined, encrypted, Date.now());

            expect(await waitForPlacedRoom(false)).toBe(placedRoom);
            expect(await waitForPlacedRoom(true)).toBeUndefined();
            isEncrypted.set(true);
            expect(await waitForPlacedRoom(true)).toBe(placedRoom);
        });
    });
    describe("createDirectRoom", () => {
        it("should return existing direct room when a direct room already exist with this user  ", async () => {
            const expected = {
                room_id: "1",
            };
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(expected),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);
            await clientPromise;

            const userId = "AliceID";
            const oldDirectRoom = {
                id: "old_direct_room",
            } as unknown as MatrixChatRoom;

            const spyGetDirectRoomFor = vi.spyOn(matrixChatConnection, "getDirectRoomFor");

            spyGetDirectRoomFor.mockResolvedValue(oldDirectRoom);
            matrixChatConnection["addDMRoomInAccountData"] = vi.fn();

            expect(await matrixChatConnection.createDirectRoom(userId)).toEqual(oldDirectRoom);
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.createRoom).not.toHaveBeenCalled();
            expect(matrixChatConnection["addDMRoomInAccountData"]).not.toHaveBeenCalled();
        });
        it("should create new room / add it to account data and add it to roomList ", async () => {
            const expected = {
                room_id: "1",
            };
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                off: vi.fn(),
                on: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(expected),
                getRoom: vi.fn(),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            const userId = "AliceID";

            const spyGetDirectRoomFor = vi.spyOn(matrixChatConnection, "getDirectRoomFor");
            spyGetDirectRoomFor.mockResolvedValue(undefined);

            matrixChatConnection["createRoom"] = vi.fn().mockResolvedValue({
                room_id: "newRoomId",
            });

            matrixChatConnection["addDMRoomInAccountData"] = vi.fn();

            await matrixChatConnection.createDirectRoom(userId);

            expect(mockMatrixClient["createRoom"]).toHaveBeenCalledOnce();
            expect(matrixChatConnection["addDMRoomInAccountData"]).toHaveBeenCalledOnce();
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.getRoom).toHaveBeenCalledOnce();
        });
        it("should deduplicate concurrent creations for the same user", async () => {
            const mockMatrixClient = {
                isGuest: vi.fn(),
                off: vi.fn(),
                on: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                createRoom: vi.fn().mockResolvedValue({ room_id: "1" }),
                getRoom: vi.fn(),
            } as unknown as MatrixClient;

            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));

            const spyGetDirectRoomFor = vi.spyOn(matrixChatConnection, "getDirectRoomFor");
            spyGetDirectRoomFor.mockResolvedValue(undefined);
            matrixChatConnection["addDMRoomInAccountData"] = vi.fn();

            // A double click issues two concurrent calls: only one room must be created.
            await Promise.all([
                matrixChatConnection.createDirectRoom("AliceID"),
                matrixChatConnection.createDirectRoom("AliceID"),
            ]);
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.createRoom).toHaveBeenCalledOnce();

            // Once settled, a later call goes through the whole flow again.
            await matrixChatConnection.createDirectRoom("AliceID");
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.createRoom).toHaveBeenCalledTimes(2);
        });
    });
    describe("getDirectRoomFor", () => {
        const createSdkRoomStub = (
            roomId: string,
            memberships: [string, string][],
            {
                myMembership = KnownMembership.Join,
                lastActiveTimestamp = 0,
                isSpace = false,
                // Defaults to the loaded memberships; set it to mimic lazy loading, where the summary
                // counts the whole room while only a couple of member events are loaded.
                summaryMemberCount,
            }: {
                myMembership?: string;
                lastActiveTimestamp?: number;
                isSpace?: boolean;
                summaryMemberCount?: number;
            } = {},
        ) => {
            const members = memberships.map(([userId, membership]) => ({ userId, membership }));
            const activeMembers = members.filter(
                ({ membership }) => membership === KnownMembership.Join || membership === KnownMembership.Invite,
            );
            return {
                roomId,
                isSpaceRoom: () => isSpace,
                getMyMembership: () => myMembership,
                getMembers: () => members,
                getMember: (userId: string) => members.find((member) => member.userId === userId),
                getJoinedMemberCount: () => summaryMemberCount ?? activeMembers.length,
                getInvitedMemberCount: () => 0,
                getLastActiveTimestamp: () => lastActiveTimestamp,
            } as unknown as Room;
        };

        // The lookup must read the SDK client directly: roomList is filled asynchronously
        // and can miss a DM the client already knows about (cold start, reconciliation).
        const getConnectionWithSdkRooms = async (
            sdkRooms: Room[],
            directRoomsPerUser: Record<string, string[]> = {},
        ) => {
            const mockMatrixClient = {
                getRooms: () => sdkRooms,
                getAccountData: () => ({ getContent: () => directRoomsPerUser }),
            } as unknown as MatrixClient;
            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));
            const createAndAddNewRootRoom = vi.fn(
                (room: Room) => ({ id: room.roomId, createdFrom: room }) as unknown as MatrixChatRoom,
            );
            matrixChatConnection["createAndAddNewRootRoom"] = createAndAddNewRootRoom;
            return { matrixChatConnection, createAndAddNewRootRoom };
        };

        const directMemberships: [string, string][] = [
            ["@me:matrix.org", KnownMembership.Join],
            ["@alice:matrix.org", KnownMembership.Join],
        ];

        it("should find an existing direct room from the SDK client even when roomList is empty", async () => {
            const directRoom = createSdkRoomStub("dm", directMemberships);
            const { matrixChatConnection, createAndAddNewRootRoom } = await getConnectionWithSdkRooms([directRoom]);

            const foundRoom = await matrixChatConnection.getDirectRoomFor("@alice:matrix.org");

            expect(createAndAddNewRootRoom).toHaveBeenCalledWith(directRoom);
            expect(foundRoom?.id).toBe("dm");
        });

        it("should return the already-registered wrapper instead of creating a new one", async () => {
            const directRoom = createSdkRoomStub("dm", directMemberships);
            const { matrixChatConnection, createAndAddNewRootRoom } = await getConnectionWithSdkRooms([directRoom]);
            const existingWrapper = Object.create(MatrixChatRoomClass.prototype) as MatrixChatRoom;
            matrixChatConnection["roomList"].set("dm", existingWrapper);

            const foundRoom = await matrixChatConnection.getDirectRoomFor("@alice:matrix.org");

            expect(foundRoom).toBe(existingWrapper);
            expect(createAndAddNewRootRoom).not.toHaveBeenCalled();
        });

        it("should find a direct room where the other user is still invited", async () => {
            const directRoom = createSdkRoomStub("dm", [
                ["@me:matrix.org", KnownMembership.Join],
                ["@alice:matrix.org", KnownMembership.Invite],
            ]);
            const { matrixChatConnection } = await getConnectionWithSdkRooms([directRoom]);

            expect(await matrixChatConnection.getDirectRoomFor("@alice:matrix.org")).toBeDefined();
        });

        it("should find a direct room I am still invited to", async () => {
            const directRoom = createSdkRoomStub(
                "dm",
                [
                    ["@me:matrix.org", KnownMembership.Invite],
                    ["@alice:matrix.org", KnownMembership.Join],
                ],
                { myMembership: KnownMembership.Invite },
            );
            const { matrixChatConnection } = await getConnectionWithSdkRooms([directRoom]);

            expect(await matrixChatConnection.getDirectRoomFor("@alice:matrix.org")).toBeDefined();
        });

        it("should ignore rooms with more than two active members", async () => {
            const crowdedRoom = createSdkRoomStub("crowded", [
                ["@me:matrix.org", KnownMembership.Join],
                ["@alice:matrix.org", KnownMembership.Join],
                ["@bob:matrix.org", KnownMembership.Join],
            ]);
            const { matrixChatConnection } = await getConnectionWithSdkRooms([crowdedRoom]);

            expect(await matrixChatConnection.getDirectRoomFor("@alice:matrix.org")).toBeUndefined();
        });

        it("should ignore a crowded room whose only loaded members are the two of us", async () => {
            // Lazy loading: the summary says five people, but only the heroes are loaded.
            const crowdedRoom = createSdkRoomStub("crowded", directMemberships, { summaryMemberCount: 5 });
            const { matrixChatConnection } = await getConnectionWithSdkRooms([crowdedRoom]);

            expect(await matrixChatConnection.getDirectRoomFor("@alice:matrix.org")).toBeUndefined();
        });

        it("should prefer the room flagged as a direct room in m.direct", async () => {
            const leftoverGroup = createSdkRoomStub("leftoverGroup", directMemberships, { lastActiveTimestamp: 200 });
            const flaggedDm = createSdkRoomStub("flaggedDm", directMemberships, { lastActiveTimestamp: 100 });
            const { matrixChatConnection } = await getConnectionWithSdkRooms([leftoverGroup, flaggedDm], {
                "@alice:matrix.org": ["flaggedDm"],
            });

            expect((await matrixChatConnection.getDirectRoomFor("@alice:matrix.org"))?.id).toBe("flaggedDm");
        });

        it("should ignore rooms the other user has left", async () => {
            const abandonedRoom = createSdkRoomStub("abandoned", [
                ["@me:matrix.org", KnownMembership.Join],
                ["@alice:matrix.org", KnownMembership.Leave],
            ]);
            const { matrixChatConnection } = await getConnectionWithSdkRooms([abandonedRoom]);

            expect(await matrixChatConnection.getDirectRoomFor("@alice:matrix.org")).toBeUndefined();
        });

        it("should ignore rooms I have left", async () => {
            const leftRoom = createSdkRoomStub("left", directMemberships, {
                myMembership: KnownMembership.Leave,
            });
            const { matrixChatConnection } = await getConnectionWithSdkRooms([leftRoom]);

            expect(await matrixChatConnection.getDirectRoomFor("@alice:matrix.org")).toBeUndefined();
        });

        it("should ignore space rooms", async () => {
            const spaceRoom = createSdkRoomStub("space", directMemberships, { isSpace: true });
            const { matrixChatConnection } = await getConnectionWithSdkRooms([spaceRoom]);

            expect(await matrixChatConnection.getDirectRoomFor("@alice:matrix.org")).toBeUndefined();
        });

        it("should pick the most recently active room when duplicates exist", async () => {
            const staleRoom = createSdkRoomStub("stale", directMemberships, { lastActiveTimestamp: 100 });
            const activeRoom = createSdkRoomStub("active", directMemberships, { lastActiveTimestamp: 200 });
            const { matrixChatConnection, createAndAddNewRootRoom } = await getConnectionWithSdkRooms([
                staleRoom,
                activeRoom,
            ]);

            const foundRoom = await matrixChatConnection.getDirectRoomFor("@alice:matrix.org");

            expect(createAndAddNewRootRoom).toHaveBeenCalledWith(activeRoom);
            expect(foundRoom?.id).toBe("active");
        });
    });
    describe("searchAccessibleRooms", () => {
        it("should search all public rooms with searchText in the options", async () => {
            const roomSearchText = "roomToSearch";
            const mockStartClient = vi.fn();
            const mockPublicRoom = vi.fn().mockResolvedValue({
                chunk: [],
            });

            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(""),
                getRoom: vi.fn(),
                getRooms: vi.fn().mockReturnValue([]),
                publicRooms: mockPublicRoom,
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;
            await flushPromises();

            await matrixChatConnection.searchAccessibleRooms(roomSearchText);

            expect(mockPublicRoom).toHaveBeenCalledOnce();
            expect(mockPublicRoom.mock.calls[0][0].filter.generic_search_term).toEqual(roomSearchText);
        });
        it("should only return rooms that are not in the room list", async () => {
            const roomSearchText = "roomToSearch";
            const mockStartClient = vi.fn();
            const mockPublicRoom = vi.fn().mockResolvedValue({
                chunk: [
                    {
                        room_id: roomSearchText,
                        name: roomSearchText,
                    },
                    {
                        room_id: "Other_room",
                        name: "Other_room",
                        topic: "Weekly sync",
                        num_joined_members: 3,
                    },
                ],
            });
            const joinedSpace = {
                name: "Team folder",
                isSpaceRoom: () => true,
                getMyMembership: () => "join",
                getLiveTimeline: () => ({
                    getState: () => ({
                        getStateEvents: () => [
                            { getStateKey: () => "Other_room", getContent: () => ({ via: ["example.org"] }) },
                        ],
                    }),
                }),
            };

            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(""),
                getRoom: vi.fn(),
                getRooms: vi.fn().mockReturnValue([joinedSpace]),
                publicRooms: mockPublicRoom,
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            const roomAlreadyInRoomList = {
                id: roomSearchText,
            } as unknown as MatrixChatRoom;

            matrixChatConnection["roomList"].set(roomAlreadyInRoomList.id, roomAlreadyInRoomList);

            await clientPromise;
            await flushPromises();

            const result = await matrixChatConnection.searchAccessibleRooms(roomSearchText);

            expect(result).toEqual([
                {
                    id: "Other_room",
                    name: "Other_room",
                    pictureStore: expect.objectContaining({ subscribe: expect.any(Function) }),
                    topic: "Weekly sync",
                    memberCount: 3,
                    folderName: "Team folder",
                },
            ]);
        });
    });

    describe("joinRoom", () => {
        it("should join new room and set roomlist with new data", async () => {
            const mockGetDMInviter = vi.fn().mockReturnValue(undefined);

            const expected = {
                room_id: "1",
            };
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                off: vi.fn(),
                on: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(expected),
                getRoom: vi.fn().mockReturnValue({
                    getDMInviter: mockGetDMInviter,
                }),
                joinRoom: vi.fn().mockResolvedValue(""),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            vi.mock("../MatrixChatRoom", () => ({
                MatrixChatRoom: vi.fn(),
            }));

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            const roomID = "room-id";

            matrixChatConnection["addDMRoomInAccountData"] = vi.fn();
            await matrixChatConnection.joinRoom(roomID);

            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.joinRoom).toHaveBeenCalledOnce();
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.getRoom).toHaveBeenCalledOnce();
            expect(mockGetDMInviter).toHaveBeenCalledOnce();

            expect(matrixChatConnection["addDMRoomInAccountData"]).not.toHaveBeenCalledOnce();
        });
        it("should add room in account data when user join a direct room", async () => {
            const mockGetDMInviter = vi.fn().mockReturnValue("dmInviterID");

            const expected = {
                room_id: "1",
            };
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                off: vi.fn(),
                on: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(expected),
                getRoom: vi.fn().mockReturnValue({
                    getDMInviter: mockGetDMInviter,
                }),
                joinRoom: vi.fn().mockResolvedValue(""),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            vi.mock("../MatrixChatRoom", () => ({
                MatrixChatRoom: vi.fn(),
            }));

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            const roomID = "room-id";

            matrixChatConnection["addDMRoomInAccountData"] = vi.fn();

            await matrixChatConnection.joinRoom(roomID);
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.joinRoom).toHaveBeenCalledOnce();
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.getRoom).toHaveBeenCalledOnce();
            expect(mockGetDMInviter).toHaveBeenCalledOnce();

            expect(matrixChatConnection["addDMRoomInAccountData"]).toHaveBeenCalledOnce();
        });

        it("should fall back to the room returned by joinRoom when it is not yet in the client store", async () => {
            // Newer matrix-js-sdk sync timing can leave a freshly-joined room momentarily absent
            // from the client store (getRoom returns null) even though client.joinRoom() already
            // resolved with the Room. joinRoom must use that returned room instead of failing.
            const roomID = "room-id";
            const mockGetDMInviter = vi.fn().mockReturnValue(undefined);
            const expected = {
                room_id: "1",
            };
            const mockStartClient = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                off: vi.fn(),
                on: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn().mockResolvedValue(expected),
                getRoom: vi.fn().mockReturnValue(null),
                joinRoom: vi.fn().mockResolvedValue({ roomId: roomID, getDMInviter: mockGetDMInviter }),
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            vi.mock("../MatrixChatRoom", () => ({
                MatrixChatRoom: vi.fn(),
            }));

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            matrixChatConnection["addDMRoomInAccountData"] = vi.fn();

            await expect(matrixChatConnection.joinRoom(roomID)).resolves.toBeDefined();
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.joinRoom).toHaveBeenCalledOnce();
            // getDMInviter is read from the fallback room returned by joinRoom.
            expect(mockGetDMInviter).toHaveBeenCalledOnce();
        });
    });
    describe("addDMRoomInAccountData", () => {
        it("should create and set account data when account data is undefined", async () => {
            const mockStartClient = vi.fn();
            const mockGetContent = vi.fn().mockReturnValue(null);
            const mockSetAccountData = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn(),
                getRoom: vi.fn().mockReturnValue(null),
                joinRoom: vi.fn().mockResolvedValue(""),
                getAccountData: vi.fn().mockReturnValue({
                    getContent: mockGetContent,
                }),
                setAccountData: mockSetAccountData,
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            const userId = "AliceId";
            const roomId = "roomTest";
            await matrixChatConnection["addDMRoomInAccountData"](userId, roomId);

            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.getAccountData).toHaveBeenCalledOnce();
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.getAccountData).toHaveBeenCalledWith("m.direct");
            expect(mockGetContent).toHaveBeenCalledOnce();
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.setAccountData).toHaveBeenCalledOnce();

            expect(mockSetAccountData.mock.calls[0][0]).toBe("m.direct");
            expect(mockSetAccountData.mock.calls[0][1][userId]).toEqual([roomId]);
        });
        it("should get account data / add new direct room in Account Data and set account data when account data is defined", async () => {
            const userId = "AliceId";
            const roomId = "roomTest";
            const roomId2 = "roomTest2";

            const directRoomAccountData: Record<string, string[]> = { [userId]: [roomId] };

            const mockStartClient = vi.fn();
            const mockGetContent = vi.fn().mockReturnValue(directRoomAccountData);
            const mockSetAccountData = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: mockStartClient,
                createRoom: vi.fn(),
                getRoom: vi.fn().mockReturnValue(null),
                joinRoom: vi.fn().mockResolvedValue(""),
                getAccountData: vi.fn().mockReturnValue({
                    getContent: mockGetContent,
                }),
                setAccountData: mockSetAccountData,
            } as unknown as MatrixClient;

            const clientPromise = Promise.resolve(mockMatrixClient);

            const matrixChatConnection = await getMatrixConnection(clientPromise);

            await clientPromise;

            await matrixChatConnection["addDMRoomInAccountData"](userId, roomId2);

            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.getAccountData).toHaveBeenCalledOnce();
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.getAccountData).toHaveBeenCalledWith("m.direct");
            expect(mockGetContent).toHaveBeenCalledOnce();
            //eslint-disable-next-line @typescript-eslint/unbound-method
            expect(mockMatrixClient.setAccountData).toHaveBeenCalledOnce();

            expect(mockSetAccountData.mock.calls[0][0]).toBe("m.direct");
            expect(mockSetAccountData.mock.calls[0][1][userId]).toContain(roomId);
            expect(mockSetAccountData.mock.calls[0][1][userId]).toContain(roomId2);
        });
        it("should not rewrite account data when the room is already recorded for this user", async () => {
            const userId = "AliceId";
            const roomId = "roomTest";

            const mockGetContent = vi.fn().mockReturnValue({ [userId]: [roomId] });
            const mockSetAccountData = vi.fn();
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                createRoom: vi.fn(),
                getRoom: vi.fn().mockReturnValue(null),
                joinRoom: vi.fn().mockResolvedValue(""),
                getAccountData: vi.fn().mockReturnValue({
                    getContent: mockGetContent,
                }),
                setAccountData: mockSetAccountData,
            } as unknown as MatrixClient;

            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));

            await matrixChatConnection["addDMRoomInAccountData"](userId, roomId);

            expect(mockSetAccountData).not.toHaveBeenCalled();
        });
    });

    describe("isUserExist", () => {
        const getConnectionWithProfileInfo = async (getProfileInfo: ReturnType<typeof vi.fn>) => {
            const mockMatrixClient = {
                isGuest: vi.fn(),
                on: vi.fn(),
                once: vi.fn().mockImplementation((_, funcToResolve) => {
                    funcToResolve(SyncState.Syncing);
                }),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                createRoom: vi.fn(),
                getRoom: vi.fn().mockReturnValue(null),
                joinRoom: vi.fn().mockResolvedValue(""),
                getProfileInfo,
            } as unknown as MatrixClient;

            return getMatrixConnection(Promise.resolve(mockMatrixClient));
        };

        it("should look the exact user up instead of searching the user directory", async () => {
            // The user directory matches on words, so searching it for "@admin:matrix.localhost" returns any
            // other user of matrix.localhost and reports an existing user as missing.
            const getProfileInfo = vi.fn().mockResolvedValue({ displayname: "Admin" });
            const matrixChatConnection = await getConnectionWithProfileInfo(getProfileInfo);

            await expect(matrixChatConnection.isUserExist("@admin:matrix.localhost")).resolves.toBe(true);
            expect(getProfileInfo).toHaveBeenCalledWith("@admin:matrix.localhost");
        });

        it("should return false when the homeserver knows no such user", async () => {
            const matrixChatConnection = await getConnectionWithProfileInfo(
                vi.fn().mockRejectedValue(new MatrixError({ errcode: "M_NOT_FOUND" }, 404)),
            );

            await expect(matrixChatConnection.isUserExist("@nobody:matrix.localhost")).resolves.toBe(false);
        });

        it("should rethrow any other error instead of reporting the user as missing", async () => {
            const matrixChatConnection = await getConnectionWithProfileInfo(
                vi.fn().mockRejectedValue(new MatrixError({ errcode: "M_UNKNOWN" }, 500)),
            );

            await expect(matrixChatConnection.isUserExist("@admin:matrix.localhost")).rejects.toThrow();
        });
    });

    describe("space topology handling", () => {
        it("should remove existing child when folder getChildren sees an m.space.child event without via", () => {
            const roomId = "!child:server";
            const childRoom = {
                roomId,
                getMyMembership: vi.fn().mockReturnValue(KnownMembership.Join),
                isSpaceRoom: vi.fn().mockReturnValue(false),
            };
            const parentRoom = {
                client: {
                    getRoomUpgradeHistory: vi.fn().mockReturnValue([childRoom]),
                },
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi.fn().mockReturnValue([
                            {
                                getStateKey: vi.fn().mockReturnValue(roomId),
                                getContent: vi.fn().mockReturnValue({}),
                            },
                        ]),
                    }),
                }),
            };
            const staleRoom = { destroy: vi.fn() };
            const folder = Object.create(MatrixRoomFolder.prototype) as MatrixRoomFolder;
            folder["room"] = parentRoom as never;
            folder.roomList = new Map([[roomId, staleRoom]]) as never;
            folder.folderList = new Map() as never;

            folder.getChildren();

            expect(folder.roomList.has(roomId)).toBeFalsy();
            expect(staleRoom.destroy).toHaveBeenCalledOnce();
        });

        it("should repoint selectedRoomStore to the rebuilt wrapper when folder getChildren re-adds the open room", () => {
            // Reproduces the invite-accept regression: the open room's previous wrapper was destroyed when the
            // room was detached from its old placement, leaving selectedRoomStore on a dead wrapper. getChildren
            // rebuilds the wrapper for the same room id and must re-point selectedRoomStore at the live one,
            // otherwise messages sent right after joining never render until the room is re-opened.
            const roomId = "!child:server";
            const childRoom = {
                roomId,
                getMyMembership: vi.fn().mockReturnValue(KnownMembership.Join),
                isSpaceRoom: vi.fn().mockReturnValue(false),
            };
            const parentRoom = {
                client: {
                    getRoomUpgradeHistory: vi.fn().mockReturnValue([childRoom]),
                },
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi.fn().mockReturnValue([
                            {
                                getStateKey: vi.fn().mockReturnValue(roomId),
                                getContent: vi.fn().mockReturnValue({ via: ["server"] }),
                            },
                        ]),
                    }),
                }),
            };

            vi.mocked(MatrixChatRoomClass).mockImplementation(function (this: unknown, room: { roomId: string }) {
                return {
                    id: room.roomId,
                    conversationKind: "room",
                    isEncrypted: writable(false),
                    destroy: vi.fn(),
                } as unknown as MatrixChatRoom;
            });

            const destroyedWrapper = {
                id: roomId,
                conversationKind: "room",
                isEncrypted: writable(false),
                destroy: vi.fn(),
            } as unknown as MatrixChatRoom;
            selectedRoomStore.set(destroyedWrapper);

            const folder = Object.create(MatrixRoomFolder.prototype) as MatrixRoomFolder;
            folder["room"] = parentRoom as never;
            folder.roomList = new Map() as never;
            folder.folderList = new Map() as never;

            folder.getChildren();

            const rebuiltWrapper = folder.roomList.get(roomId);
            expect(rebuiltWrapper).toBeDefined();
            expect(get(selectedRoomStore)).toBe(rebuiltWrapper);
            expect(get(selectedRoomStore)).not.toBe(destroyedWrapper);

            selectedRoomStore.set(undefined);
        });

        it("should ignore a parent relation when the parent has no matching m.space.child", () => {
            const roomId = "!child:server";
            const staleParentId = "!space-parent:server";
            const directParentId = "!space-direct-parent:server";

            const makeStateEvent = (stateKey: string, content: unknown) => ({
                getStateKey: vi.fn().mockReturnValue(stateKey),
                getContent: vi.fn().mockReturnValue(content),
            });
            const makeRoomWithChildren = (childEvents: ReturnType<typeof makeStateEvent>[]) => ({
                getMyMembership: vi.fn().mockReturnValue(KnownMembership.Join),
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi.fn().mockReturnValue(childEvents),
                    }),
                }),
            });

            const staleParentRoom = makeRoomWithChildren([makeStateEvent(directParentId, { via: ["server"] })]);
            const directParentRoom = makeRoomWithChildren([makeStateEvent(roomId, { via: ["server"] })]);
            const matrixClient = {
                getRoom: vi.fn().mockImplementation((id: string) => {
                    if (id === staleParentId) return staleParentRoom;
                    if (id === directParentId) return directParentRoom;
                    return undefined;
                }),
            };
            const room = {
                roomId,
                client: matrixClient,
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi
                            .fn()
                            .mockReturnValue([
                                makeStateEvent(staleParentId, { via: ["server"] }),
                                makeStateEvent(directParentId, { via: ["server"] }),
                            ]),
                    }),
                }),
            };
            const matrixChatConnection = new MatrixChatConnection(
                Promise.resolve(matrixClient as unknown as MatrixClient),
                basicStatusStore,
                basicMockMatrixSecurity,
            );

            expect(matrixChatConnection["getParentRoomID"](room as never)).toEqual([directParentId]);
        });

        it("should ignore a parent relation when the parent space is left", () => {
            const roomId = "!child:server";
            const leftParentId = "!space-left-parent:server";

            const childEvent = {
                getStateKey: vi.fn().mockReturnValue(roomId),
                getContent: vi.fn().mockReturnValue({ via: ["server"] }),
            };
            const leftParentRoom = {
                getMyMembership: vi.fn().mockReturnValue(KnownMembership.Leave),
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi.fn().mockReturnValue([childEvent]),
                    }),
                }),
            };
            const matrixClient = {
                getRoom: vi.fn().mockImplementation((id: string) => {
                    if (id === leftParentId) return leftParentRoom;
                    return undefined;
                }),
            };
            const room = {
                roomId,
                client: matrixClient,
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi.fn().mockReturnValue([
                            {
                                getStateKey: vi.fn().mockReturnValue(leftParentId),
                                getContent: vi.fn().mockReturnValue({ via: ["server"] }),
                            },
                        ]),
                    }),
                }),
            };
            const matrixChatConnection = new MatrixChatConnection(
                Promise.resolve(matrixClient as unknown as MatrixClient),
                basicStatusStore,
                basicMockMatrixSecurity,
            );

            expect(matrixChatConnection["getParentRoomID"](room as never)).toEqual([]);
        });

        it("should return the nested folder itself when searching a deep folder node", async () => {
            const rootFolder = Object.assign(Object.create(MatrixRoomFolder.prototype), {
                id: "!space-root:server",
                roomList: new Map(),
                folderList: new Map(),
                loadRoomsAndFolderPromise: { promise: Promise.resolve() },
            }) as MatrixRoomFolder;
            const intermediateFolder = Object.assign(Object.create(MatrixRoomFolder.prototype), {
                id: "!space-intermediate:server",
                roomList: new Map(),
                folderList: new Map(),
                loadRoomsAndFolderPromise: { promise: Promise.resolve() },
            }) as MatrixRoomFolder;
            const nestedFolder = Object.assign(Object.create(MatrixRoomFolder.prototype), {
                id: "!space-nested:server",
                roomList: new Map(),
                folderList: new Map(),
                loadRoomsAndFolderPromise: { promise: Promise.resolve() },
            }) as MatrixRoomFolder;
            rootFolder.folderList.set(intermediateFolder.id, intermediateFolder);
            intermediateFolder.folderList.set(nestedFolder.id, nestedFolder);

            await expect(rootFolder.getNode(nestedFolder.id)).resolves.toBe(nestedFolder);
        });

        it("should reconcile joined child rooms when leaving a folder", async () => {
            const folderId = "!space-left:server";
            const childRoomId = "!child:server";
            const childNode = {
                id: childRoomId,
                myMembership: readable(KnownMembership.Join),
            };
            const folder = Object.assign(Object.create(MatrixRoomFolder.prototype), {
                id: folderId,
                roomList: new Map([[childRoomId, childNode]]),
                folderList: new Map(),
                loadRoomsAndFolderPromise: { promise: Promise.resolve() },
            }) as MatrixRoomFolder;
            const matrixChatConnection = new MatrixChatConnection(
                Promise.resolve({} as MatrixClient),
                basicStatusStore,
                basicMockMatrixSecurity,
            );
            matrixChatConnection["roomFolders"].set(folderId, folder);
            const reconcileRoomPlacement = vi
                .spyOn(
                    matrixChatConnection as unknown as {
                        reconcileRoomPlacement: (roomId: string) => Promise<"root">;
                    },
                    "reconcileRoomPlacement",
                )
                .mockResolvedValue("root");

            matrixChatConnection["onRoomEventMembership"](
                { roomId: folderId, name: "Left space" } as never,
                KnownMembership.Leave,
                KnownMembership.Join,
            );
            await flushPromises();

            expect(matrixChatConnection["roomFolders"].has(folderId)).toBeFalsy();
            expect(reconcileRoomPlacement).toHaveBeenCalledWith(childRoomId);
        });

        it("should reparent child rooms to the visible parent space when leaving a nested folder", async () => {
            const parentFolderId = "!space-parent:server";
            const leftFolderId = "!space-left:server";
            const childRoomId = "!child:server";
            const childNode = {
                id: childRoomId,
                myMembership: readable(KnownMembership.Join),
            };
            const leftFolder = Object.assign(Object.create(MatrixRoomFolder.prototype), {
                id: leftFolderId,
                roomList: new Map([[childRoomId, childNode]]),
                folderList: new Map(),
                myMembership: readable(KnownMembership.Leave),
                loadRoomsAndFolderPromise: { promise: Promise.resolve() },
            }) as MatrixRoomFolder;
            const parentFolder = Object.assign(Object.create(MatrixRoomFolder.prototype), {
                id: parentFolderId,
                roomList: new Map(),
                folderList: new Map([[leftFolderId, leftFolder]]),
                myMembership: readable(KnownMembership.Join),
                loadRoomsAndFolderPromise: { promise: Promise.resolve() },
            }) as MatrixRoomFolder;
            parentFolder.deleteNode = vi.fn().mockImplementation((id: string) => {
                parentFolder.folderList.delete(id);
                return true;
            });
            const makeStateEvent = (stateKey: string, content: unknown) => ({
                getStateKey: vi.fn().mockReturnValue(stateKey),
                getContent: vi.fn().mockReturnValue(content),
            });
            const makeParentRoom = (membership: KnownMembership) => ({
                getMyMembership: vi.fn().mockReturnValue(membership),
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi.fn().mockReturnValue([makeStateEvent(childRoomId, { via: ["server"] })]),
                    }),
                }),
            });
            const matrixClient = {
                getRoom: vi.fn(),
            };
            const childRoom = {
                roomId: childRoomId,
                client: matrixClient,
                isSpaceRoom: vi.fn().mockReturnValue(false),
                getMyMembership: vi.fn().mockReturnValue(KnownMembership.Join),
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi
                            .fn()
                            .mockReturnValue([
                                makeStateEvent(leftFolderId, { via: ["server"] }),
                                makeStateEvent(parentFolderId, { via: ["server"] }),
                            ]),
                    }),
                }),
            };
            matrixClient.getRoom.mockImplementation((id: string) => {
                if (id === childRoomId) return childRoom;
                if (id === leftFolderId) return makeParentRoom(KnownMembership.Leave);
                if (id === parentFolderId) return makeParentRoom(KnownMembership.Join);
                return undefined;
            });
            const matrixChatConnection = new MatrixChatConnection(
                Promise.resolve(matrixClient as unknown as MatrixClient),
                basicStatusStore,
                basicMockMatrixSecurity,
            );
            matrixChatConnection["client"] = matrixClient as never;
            matrixChatConnection["roomFolders"].set(parentFolderId, parentFolder);
            const addRoomToParentFolder = vi
                .spyOn(
                    matrixChatConnection as unknown as {
                        addRoomToParentFolder: (room: unknown, folder: MatrixRoomFolder) => void;
                    },
                    "addRoomToParentFolder",
                )
                .mockImplementation(() => undefined);

            matrixChatConnection["onRoomEventMembership"](
                { roomId: leftFolderId, name: "Left nested space" } as never,
                KnownMembership.Leave,
                KnownMembership.Join,
            );
            await flushPromises();

            expect(addRoomToParentFolder).toHaveBeenCalledOnce();
            expect(addRoomToParentFolder.mock.calls[0][0]).toBe(childRoom);
            expect(addRoomToParentFolder.mock.calls[0][1]).toBe(parentFolder);
        });

        it("should fallback a pending joined room to root after bounded placement retries", async () => {
            vi.useFakeTimers();
            const roomId = "!child:server";
            const unknownParentId = "!unknown-parent:server";
            const room = {
                roomId,
                isSpaceRoom: vi.fn().mockReturnValue(false),
                getMyMembership: vi.fn().mockReturnValue(KnownMembership.Join),
                getLiveTimeline: vi.fn().mockReturnValue({
                    getState: vi.fn().mockReturnValue({
                        getStateEvents: vi.fn().mockReturnValue([
                            {
                                getStateKey: vi.fn().mockReturnValue(unknownParentId),
                                getContent: vi.fn().mockReturnValue({ via: ["server"] }),
                            },
                        ]),
                    }),
                }),
            };
            const matrixClient = {
                getRoom: vi.fn().mockImplementation((id: string) => {
                    if (id === roomId) return room;
                    return undefined;
                }),
            };
            const matrixChatConnection = new MatrixChatConnection(
                Promise.resolve(matrixClient as unknown as MatrixClient),
                basicStatusStore,
                basicMockMatrixSecurity,
            );
            matrixChatConnection["client"] = matrixClient as never;
            vi.spyOn(
                matrixChatConnection as unknown as { removeRoomFromAllFolders: (roomId: string) => Promise<boolean> },
                "removeRoomFromAllFolders",
            ).mockResolvedValue(false);
            const handleOrphanRoom = vi
                .spyOn(
                    matrixChatConnection as unknown as { handleOrphanRoom: (room: unknown) => void },
                    "handleOrphanRoom",
                )
                .mockImplementation(() => undefined);

            matrixChatConnection["scheduleRoomPlacementReconciliation"](roomId);
            await vi.advanceTimersByTimeAsync(3000);

            expect(handleOrphanRoom).toHaveBeenCalledWith(room);
        });

        it("should remove an invalidated m.space.child from its parent folder and reschedule placement reconciliation", async () => {
            const roomId = "!child:server";
            const parentId = "!space:server";
            const staleRoom = { destroy: vi.fn() };
            const parentFolder = Object.assign(Object.create(MatrixRoomFolder.prototype), {
                id: parentId,
                roomList: new Map([[roomId, staleRoom]]),
                folderList: new Map(),
                deleteNode: vi.fn().mockResolvedValue(true),
            }) as MatrixRoomFolder & { deleteNode: ReturnType<typeof vi.fn> };

            const mockMatrixClient = {
                isGuest: vi.fn().mockReturnValue(true),
                on: vi.fn(),
                off: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
                getVisibleRooms: vi.fn().mockReturnValue([]),
                getRoom: vi.fn(),
            } as unknown as MatrixClient;

            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));
            matrixChatConnection["roomFolders"].set(parentId, parentFolder);
            const scheduleReconciliationSpy = vi.spyOn(
                matrixChatConnection as unknown as { scheduleRoomPlacementReconciliation: (id: string) => void },
                "scheduleRoomPlacementReconciliation",
            );

            const event = {
                getType: vi.fn().mockReturnValue(EventType.SpaceChild),
                getStateKey: vi.fn().mockReturnValue(roomId),
                getRoomId: vi.fn().mockReturnValue(parentId),
                getContent: vi.fn().mockReturnValue({}),
            };

            matrixChatConnection["onRoomStateEvent"](event as never);
            await flushPromises();

            expect(parentFolder.deleteNode).toHaveBeenCalledWith(roomId);
            expect(scheduleReconciliationSpy).toHaveBeenCalledWith(roomId);
        });

        it("should keep retrying room placement while reconciliation is pending", async () => {
            vi.useFakeTimers();
            const roomId = "!child:server";
            const mockMatrixClient = {
                isGuest: vi.fn().mockReturnValue(true),
                on: vi.fn(),
                off: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
                getVisibleRooms: vi.fn().mockReturnValue([]),
                getRoom: vi.fn(),
            } as unknown as MatrixClient;
            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));
            const reconcileRoomPlacement = vi.fn().mockResolvedValue("pending");
            matrixChatConnection["reconcileRoomPlacement"] = reconcileRoomPlacement as never;

            matrixChatConnection["scheduleRoomPlacementReconciliation"](roomId);
            await vi.advanceTimersByTimeAsync(100);

            expect(reconcileRoomPlacement).toHaveBeenCalledTimes(2);
        });

        it("should stop retrying room placement when reconciliation succeeds", async () => {
            vi.useFakeTimers();
            const roomId = "!child:server";
            const mockMatrixClient = {
                isGuest: vi.fn().mockReturnValue(true),
                on: vi.fn(),
                off: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
                getVisibleRooms: vi.fn().mockReturnValue([]),
                getRoom: vi.fn(),
            } as unknown as MatrixClient;
            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));
            const reconcileRoomPlacement = vi.fn().mockResolvedValue("placed");
            matrixChatConnection["reconcileRoomPlacement"] = reconcileRoomPlacement as never;

            matrixChatConnection["scheduleRoomPlacementReconciliation"](roomId);
            await vi.advanceTimersByTimeAsync(1600);

            expect(reconcileRoomPlacement).toHaveBeenCalledOnce();
        });

        it("should not recreate a placement retry timer when an old reconciliation resolves after cleanup", async () => {
            vi.useFakeTimers();
            const roomId = "!child:server";
            const mockMatrixClient = {
                isGuest: vi.fn().mockReturnValue(true),
                on: vi.fn(),
                off: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
                getVisibleRooms: vi.fn().mockReturnValue([]),
                getRoom: vi.fn(),
            } as unknown as MatrixClient;
            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));
            let resolveReconciliation: (result: "pending") => void = () => undefined;
            matrixChatConnection["reconcileRoomPlacement"] = vi.fn().mockReturnValue(
                new Promise((resolve) => {
                    resolveReconciliation = resolve;
                }),
            ) as never;

            matrixChatConnection["scheduleRoomPlacementReconciliation"](roomId);
            matrixChatConnection["clearRoomPlacementRetry"](roomId);
            resolveReconciliation("pending");
            await vi.advanceTimersByTimeAsync(1600);

            expect(matrixChatConnection["roomPlacementRetryTimers"].has(roomId)).toBeFalsy();
            expect(matrixChatConnection["reconcileRoomPlacement"]).toHaveBeenCalledOnce();
        });

        it("should keep root room when m.space.child event has no via", async () => {
            const roomId = "!child:server";
            const parentId = "!space:server";
            const matrixRoom = {
                roomId,
                isSpaceRoom: vi.fn().mockReturnValue(false),
                getMyMembership: vi.fn().mockReturnValue(KnownMembership.Join),
            };

            const mockMatrixClient = {
                isGuest: vi.fn().mockReturnValue(true),
                on: vi.fn(),
                off: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
                getVisibleRooms: vi.fn().mockReturnValue([]),
                getRoom: vi.fn().mockImplementation((id: string) => (id === roomId ? matrixRoom : undefined)),
            } as unknown as MatrixClient;

            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));
            const rootRoom = { id: roomId, destroy: vi.fn() } as unknown as MatrixChatRoom;
            matrixChatConnection["roomList"].set(roomId, rootRoom);

            const event = {
                getType: vi.fn().mockReturnValue(EventType.SpaceChild),
                getStateKey: vi.fn().mockReturnValue(roomId),
                getRoomId: vi.fn().mockReturnValue(parentId),
                getContent: vi.fn().mockReturnValue({}),
            };

            matrixChatConnection["onRoomStateEvent"](event as never);

            expect(matrixChatConnection["roomList"].has(roomId)).toBeTruthy();
        });

        it("should keep root room when parent folder is not found", async () => {
            const roomId = "!child:server";
            const parentId = "!space:server";
            const matrixRoom = {
                roomId,
                isSpaceRoom: vi.fn().mockReturnValue(false),
                getMyMembership: vi.fn().mockReturnValue(KnownMembership.Join),
            };

            const mockMatrixClient = {
                isGuest: vi.fn().mockReturnValue(true),
                on: vi.fn(),
                off: vi.fn(),
                store: {
                    startup: vi.fn(),
                },
                initRustCrypto: vi.fn(),
                startClient: vi.fn(),
                isInitialSyncComplete: vi.fn().mockReturnValue(true),
                getVisibleRooms: vi.fn().mockReturnValue([]),
                getRoom: vi.fn().mockImplementation((id: string) => (id === roomId ? matrixRoom : undefined)),
            } as unknown as MatrixClient;

            const matrixChatConnection = await getMatrixConnection(Promise.resolve(mockMatrixClient));
            const rootRoom = { id: roomId, destroy: vi.fn() } as unknown as MatrixChatRoom;
            matrixChatConnection["roomList"].set(roomId, rootRoom);
            const scheduleReconciliationSpy = vi.spyOn(
                matrixChatConnection as unknown as { scheduleRoomPlacementReconciliation: (id: string) => void },
                "scheduleRoomPlacementReconciliation",
            );

            const event = {
                getType: vi.fn().mockReturnValue(EventType.SpaceChild),
                getStateKey: vi.fn().mockReturnValue(roomId),
                getRoomId: vi.fn().mockReturnValue(parentId),
                getContent: vi.fn().mockReturnValue({ via: ["server"] }),
            };

            matrixChatConnection["onRoomStateEvent"](event as never);
            await flushPromises();

            expect(matrixChatConnection["roomList"].has(roomId)).toBeTruthy();
            expect(scheduleReconciliationSpy).toHaveBeenCalledWith(roomId);
        });

        it("should init existing nested folder when adding a space child", async () => {
            const roomId = "!child-space:server";
            const existingChildFolder = {
                refreshRooms: vi.fn().mockResolvedValue(undefined),
                init: vi.fn(),
            };
            const folderList = {
                get: vi.fn().mockReturnValue(existingChildFolder),
                set: vi.fn(),
            };
            const parentFolder = {
                folderList,
                roomList: new Map(),
                myMembership: readable(KnownMembership.Invite),
            };
            const spaceRoom = {
                roomId,
                isSpaceRoom: vi.fn().mockReturnValue(true),
            };

            const matrixChatConnection = await getMatrixConnection(
                Promise.resolve({ isGuest: vi.fn().mockReturnValue(true) } as unknown as MatrixClient),
            );
            matrixChatConnection["roomFolders"].set(roomId, { id: roomId, destroy: vi.fn() } as never);

            matrixChatConnection["addRoomToParentFolder"](spaceRoom as never, parentFolder as never);

            expect(existingChildFolder.refreshRooms).not.toHaveBeenCalled();
            expect(existingChildFolder.init).toHaveBeenCalledOnce();
        });
    });

    describe("onSyncStateChange", () => {
        it("should report sync errors to Sentry, except when the homeserver cannot be reached", async () => {
            const matrixChatConnection = await getMatrixConnection(Promise.resolve({} as unknown as MatrixClient));
            vi.mocked(Sentry.captureException).mockClear();

            matrixChatConnection["onSyncStateChange"](SyncState.Error, SyncState.Reconnecting, {
                error: new ConnectionError("fetch failed", new TypeError("Failed to fetch")),
            });
            expect(Sentry.captureException).not.toHaveBeenCalled();

            const error = new MatrixError({ errcode: "M_UNKNOWN" }, 500);
            matrixChatConnection["onSyncStateChange"](SyncState.Error, SyncState.Syncing, { error });
            expect(Sentry.captureException).toHaveBeenCalledWith(error);
        });
    });
});
