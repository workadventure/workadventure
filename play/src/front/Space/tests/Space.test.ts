// @vitest-environment jsdom
import * as Phaser from "phaser";
globalThis.Phaser = Phaser;

import { TimeoutError } from "@workadventure/shared-utils/src/Abort/TimeoutError";
import { afterAll, afterEach, assert, beforeAll, describe, expect, it, vi } from "vitest";
import { FilterType, type SpaceUser } from "@workadventure/messages";
import type { SpaceState } from "@workadventure/shared-utils";
import { Deferred, emptySpaceState } from "@workadventure/shared-utils";
import { get, writable } from "svelte/store";
import { Space } from "../Space";
import { SpaceNameIsEmptyError } from "../Errors/SpaceError";
import type { RoomConnection } from "../../Connection/RoomConnection";
import { CharacterLayerManager } from "../../Phaser/Entity/CharacterLayerManager";
import { recordingStore } from "../../Stores/RecordingStore";
import { LOCAL_SCREEN_SHARING_STREAM_ID } from "../Streamable";
import type { StreamCategory, Streamable } from "../Streamable";
import type { StreamableSubjects } from "../SpacePeerManager/SpacePeerManager";
import type { PeerStatus } from "../../WebRtc/RemotePeer";
import { notificationPlayingStore } from "../../Stores/NotificationStore";

// Mock the entire GameManager module
vi.mock("../../Phaser/Game/GameManager", () => ({
    gameManager: {
        getCurrentGameScene: vi.fn(() => ({
            getRemotePlayersRepository: () => ({
                getPlayer: vi.fn(),
            }),
            roomUrl: "test-room",
        })),
    },
}));

// Mock SimplePeer
vi.mock("../../WebRtc/SimplePeer", () => ({
    SimplePeer: class {
        closeAllConnections = vi.fn();
        shutdown = vi.fn();
        dispatchStream = vi.fn();
        destroy = vi.fn();
    },
}));

vi.mock("../../Stores/ScreenSharingStore", () => {
    const requested = writable(false);
    return {
        requestedScreenSharingState: {
            subscribe: requested.subscribe,
            enableScreenSharing: () => requested.set(true),
            disableScreenSharing: () => requested.set(false),
        },
        screenSharingLocalStreamStore: writable({ type: "success" }),
        screenSharingConstraintsStore: writable({ video: false, audio: false }),
        screenSharingAvailableStore: writable(false),
        screenSharingLocalVideoBox: writable(undefined),
        screenShareQualityStore: {
            subscribe: writable("recommended").subscribe,
            setQuality: vi.fn(),
        },
        screenSharingLocalMedia: writable(undefined),
        activeScreenShareSourceStore: writable(undefined),
    };
});

vi.mock("../../Stores/MegaphoneStore", () => {
    return {
        liveStreamingEnabledStore: writable(false),
        requestedMegaphoneStore: writable(false),
        megaphoneSpaceStore: writable(undefined),
        megaphoneCanBeUsedStore: writable(false),
        givenFloorSpaceStore: writable(undefined),
    };
});

vi.mock("../../Stores/MenuStore", () => {
    return {
        menuIconVisiblilityStore: writable(false),
        menuVisiblilityStore: writable(false),
        screenSharingActivatedStore: writable(false),
        inviteUserActivated: writable(false),
        mapEditorActivated: writable(false),
        roomListActivated: writable(false),
    };
});

vi.mock("../../WebRtc/MediaManager", () => {
    return {
        MediaManager: vi.fn(),
        mediaManager: {
            enableMyCamera: vi.fn(),
            disableMyCamera: vi.fn(),
            enableMyMicrophone: vi.fn(),
            disableMyMicrophone: vi.fn(),
            enableProximityMeeting: vi.fn(),
            disableProximityMeeting: vi.fn(),
        },
    };
});

vi.mock(
    "../../Enum/EnvironmentVariable.ts",
    () => import("../../../../tests/front/mocks/frontEnvironmentVariableMock"),
);

const alterSpaceStateSpy = vi.fn().mockResolvedValue(undefined);

const defaultRoomConnectionMock = {
    emitJoinSpace: vi.fn(),
    emitUpdateSpaceUserMessage: vi.fn(),
    emitLeaveSpace: vi.fn(),
    emitAddSpaceFilter: vi.fn(),
    emitRemoveSpaceFilter: vi.fn(),
    alterSpaceState: alterSpaceStateSpy,
} as unknown as RoomConnection;

// What the pusher sends when the space is joined: the whole state, as a patch replacing the root.
function receiveState(space: Space, changes: Partial<SpaceState>): void {
    space.state.applyPatch(JSON.stringify([{ op: "replace", path: "", value: { ...emptySpaceState(), ...changes } }]));
}

const defaultPropertiesToSync = ["x", "y", "z"];
const videoPropertiesToSync = ["cameraState", "microphoneState", "screenSharingState"];
const signal = new AbortController().signal;

function createSpaceUser(overrides: Partial<SpaceUser> & Pick<SpaceUser, "spaceUserId">): SpaceUser {
    return {
        spaceUserId: overrides.spaceUserId,
        name: overrides.name ?? "",
        playUri: overrides.playUri ?? "",
        color: overrides.color ?? "",
        characterTextures: overrides.characterTextures ?? [],
        isLogged: overrides.isLogged ?? false,
        availabilityStatus: overrides.availabilityStatus ?? 0,
        roomName: overrides.roomName,
        visitCardUrl: overrides.visitCardUrl,
        tags: overrides.tags ?? [],
        cameraState: overrides.cameraState ?? false,
        microphoneState: overrides.microphoneState ?? false,
        screenSharingState: overrides.screenSharingState ?? false,
        megaphoneState: overrides.megaphoneState ?? false,
        jitsiParticipantId: overrides.jitsiParticipantId,
        uuid: overrides.uuid ?? "",
        chatID: overrides.chatID,
        showVoiceIndicator: overrides.showVoiceIndicator ?? false,
        attendeesState: overrides.attendeesState ?? false,
        cpuLimited: overrides.cpuLimited ?? false,
        cameraHeld: overrides.cameraHeld ?? false,
        microphoneHeld: overrides.microphoneHeld ?? false,
    };
}

function createStreamable(uniqueId: string, spaceUserId: string, videoType: StreamCategory = "video"): Streamable {
    return {
        uniqueId,
        media: {
            type: "webrtc",
            streamStore: writable(undefined),
            isBlocked: writable(false),
            setDimensions: vi.fn(),
        },
        volumeStore: undefined,
        hasVideo: writable(true),
        hasAudio: writable(true),
        statusStore: writable<PeerStatus>("connected"),
        name: writable(uniqueId),
        showVoiceIndicator: writable(false),
        flipX: false,
        muteAudio: writable(false),
        displayMode: "cover",
        usePresentationMode: false,
        spaceUserId,
        closeStreamable: vi.fn(),
        canCloseStreamable: () => false,
        volume: writable(1),
        videoType,
        webrtcStats: undefined,
    };
}

function getStreamableSubjects(space: Space): StreamableSubjects {
    return (space.spacePeerManager as unknown as { _streamableSubjects: StreamableSubjects })._streamableSubjects;
}

describe("Space test", () => {
    beforeAll(() => {
        const WebSocketMock = vi.fn(() => {
            return {
                CONNECTING: 0,
                CLOSING: 2,
                CLOSED: 3,
            };
        });
        vi.stubGlobal("WebSocket", WebSocketMock);
    });

    afterAll(() => {
        vi.restoreAllMocks();
    });

    afterEach(() => {
        recordingStore.reset();
        vi.useRealTimers();
        vi.clearAllMocks();
    });

    it("should return a error when pass a empty string as spaceName", async () => {
        const spaceName = "";

        await expect(
            Space.create(
                spaceName,
                FilterType.ALL_USERS,
                defaultRoomConnectionMock,
                defaultPropertiesToSync,
                new AbortController().signal,
            ),
        ).rejects.toThrow(SpaceNameIsEmptyError);
    });
    it("should not return a error when pass a string as spaceName", async () => {
        const spaceName = "space-name";
        const metadata = new Map<string, unknown>();

        const space = await Space.create(
            spaceName,
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata,
            },
        );
        expect(space.getName()).toBe(spaceName);
    });
    it("should emit joinSpace event when you create the space", async () => {
        const spaceName = "space-name";
        const metadata = new Map<string, unknown>();
        const mockRoomConnection = {
            emitJoinSpace: vi.fn(),
        };

        await Space.create(
            spaceName,
            FilterType.ALL_USERS,
            mockRoomConnection as unknown as RoomConnection,
            defaultPropertiesToSync,
            signal,
            {
                metadata,
            },
        );

        expect(mockRoomConnection.emitJoinSpace).toHaveBeenCalledOnce();

        expect(mockRoomConnection.emitJoinSpace).toHaveBeenCalledWith(
            spaceName,
            FilterType.ALL_USERS,
            defaultPropertiesToSync,
            {
                signal: signal,
            },
        );
    });

    it("should emit leaveSpace event when you call destroy", async () => {
        const spaceName = "space-name";
        const metadata = new Map<string, unknown>();

        const mockRoomConnection = {
            emitJoinSpace: vi.fn(),
            emitLeaveSpace: vi.fn(),
        };

        const space = await Space.create(
            spaceName,
            FilterType.ALL_USERS,
            mockRoomConnection as unknown as RoomConnection,
            defaultPropertiesToSync,
            signal,
            {
                metadata,
            },
        );

        await space.destroy();

        expect(mockRoomConnection.emitLeaveSpace).toHaveBeenCalledOnce();

        expect(mockRoomConnection.emitLeaveSpace).toHaveBeenLastCalledWith(spaceName);
    });

    it("should resolve waitForSpaceUser immediately when the user already exists", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );
        const addedUser = space.addUser(
            createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
            }),
        );

        await expect(space.waitForSpaceUser("alice-id", 5_000)).resolves.toBe(addedUser);
    });

    it("should resolve waitForSpaceUser when the user joins later", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );

        const userPromise = space.waitForSpaceUser("alice-id", 5_000);
        const addedUser = space.addUser(
            createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
            }),
        );

        await expect(userPromise).resolves.toBe(addedUser);
    });

    it("should reject waitForSpaceUser when the user does not join before timeout", async () => {
        vi.useFakeTimers();
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );

        const userPromise = expect(space.waitForSpaceUser("missing-user", 5_000)).rejects.toBeInstanceOf(TimeoutError);

        await vi.advanceTimersByTimeAsync(5_000);

        await userPromise;
    });
    it("keeps the replacement peer for a hidden listener who later takes the stage", async () => {
        const space = await Space.create(
            "stage",
            FilterType.LIVE_STREAMING_USERS,
            defaultRoomConnectionMock,
            videoPropertiesToSync,
            signal,
        );
        const subjects = getStreamableSubjects(space);
        const previous = createStreamable("old", "viewer");
        const replacement = createStreamable("new", "viewer");
        const errors = vi.spyOn(console, "error");
        try {
            subjects.videoPeerAdded.next(previous);
            subjects.videoPeerAdded.next(replacement);
            subjects.videoPeerRemoved.next(previous);
            expect(space.getVideoPeerVideoBox("viewer")).toBeUndefined();
            space.addUser(createSpaceUser({ spaceUserId: "viewer", megaphoneState: true, cameraState: true }));
            const box = space.getVideoPeerVideoBox("viewer");
            assert.isDefined(box);
            expect(get(box.streamable)).toBe(replacement);
            expect(errors).not.toHaveBeenCalled();
        } finally {
            errors.mockRestore();
            await space.destroy();
        }
    });

    it.each(["before", "after"])("attaches screen sharing when the peer arrives %s promotion", async (order) => {
        const space = await Space.create(
            "stage",
            FilterType.LIVE_STREAMING_USERS,
            defaultRoomConnectionMock,
            videoPropertiesToSync,
            signal,
        );
        const subjects = getStreamableSubjects(space);
        const screen = createStreamable("screen", "viewer", "screenSharing");
        if (order === "before") {
            subjects.screenSharingPeerAdded.next(screen);
        }
        space.addUser(createSpaceUser({ spaceUserId: "viewer", megaphoneState: true, screenSharingState: true }));
        if (order === "after") {
            subjects.screenSharingPeerAdded.next(screen);
        }
        const box = space.getScreenSharingPeerVideoBox("viewer");
        assert.isDefined(box);
        expect(get(box.streamable)).toBe(screen);
        await space.destroy();
    });

    it("should promote a pending video streamable when the active video peer is removed", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            videoPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );
        const subjects = getStreamableSubjects(space);
        const activeStreamable = createStreamable("active-video", "alice-id");
        const pendingStreamable = createStreamable("pending-video", "alice-id");

        space.addUser(
            createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
                cameraState: true,
            }),
        );

        subjects.videoPeerAdded.next(activeStreamable);
        subjects.videoPeerAdded.next(pendingStreamable);
        subjects.videoPeerRemoved.next(activeStreamable);

        const videoBox = space.getVideoPeerVideoBox("alice-id");
        expect(videoBox).toBeDefined();
        expect(get(videoBox?.streamables ?? writable([]))).toStrictEqual([
            {
                id: 1,
                streamable: pendingStreamable,
                isPending: false,
            },
        ]);
        expect(activeStreamable.closeStreamable).toHaveBeenCalledOnce();
        expect(pendingStreamable.closeStreamable).not.toHaveBeenCalled();
    });

    it("should keep the active video streamable when the pending video peer is removed", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            videoPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );
        const subjects = getStreamableSubjects(space);
        const activeStreamable = createStreamable("active-video", "alice-id");
        const pendingStreamable = createStreamable("pending-video", "alice-id");

        space.addUser(
            createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
                cameraState: true,
            }),
        );

        subjects.videoPeerAdded.next(activeStreamable);
        subjects.videoPeerAdded.next(pendingStreamable);
        subjects.videoPeerRemoved.next(pendingStreamable);

        const videoBox = space.getVideoPeerVideoBox("alice-id");
        expect(videoBox).toBeDefined();
        expect(get(videoBox?.streamables ?? writable([]))).toStrictEqual([
            {
                id: 0,
                streamable: activeStreamable,
                isPending: false,
            },
            {
                id: 1,
                streamable: pendingStreamable,
                isPending: true,
            },
        ]);
        expect(activeStreamable.closeStreamable).not.toHaveBeenCalled();
        expect(pendingStreamable.closeStreamable).not.toHaveBeenCalled();
    });

    it("should promote a pending screen-sharing streamable when the active screen-sharing peer is removed", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            videoPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );
        const subjects = getStreamableSubjects(space);
        const activeStreamable = createStreamable("active-screen-share", "alice-id", "screenSharing");
        const pendingStreamable = createStreamable("pending-screen-share", "alice-id", "screenSharing");

        space.initUsers([
            createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
                screenSharingState: true,
            }),
        ]);

        subjects.screenSharingPeerAdded.next(activeStreamable);
        subjects.screenSharingPeerAdded.next(pendingStreamable);
        subjects.screenSharingPeerRemoved.next(activeStreamable);
        expect(space.spacePeerManager.getScreenSharingForUser("alice-id")).toBe(pendingStreamable);

        const videoBox = space.getScreenSharingPeerVideoBox("alice-id");
        expect(videoBox).toBeDefined();
        expect(get(videoBox?.streamables ?? writable([]))).toStrictEqual([
            {
                id: 1,
                streamable: pendingStreamable,
                isPending: false,
            },
        ]);
        expect(activeStreamable.closeStreamable).toHaveBeenCalledOnce();
        expect(pendingStreamable.closeStreamable).not.toHaveBeenCalled();
    });

    it("should ignore the outgoing peers created to send our own screen share", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            videoPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );
        const subjects = getStreamableSubjects(space);
        // Peers sending our screen carry the *recipient's* spaceUserId, and the recipient is not sharing.
        const localScreenShare = createStreamable(LOCAL_SCREEN_SHARING_STREAM_ID, "alice-id", "screenSharing");
        const consoleErrorSpy = vi.spyOn(console, "error").mockImplementation(() => {});

        space.initUsers([
            createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
                screenSharingState: false,
            }),
        ]);

        subjects.screenSharingPeerAdded.next(localScreenShare);

        expect(consoleErrorSpy).not.toHaveBeenCalled();
        expect(space.getScreenSharingPeerVideoBox("alice-id")).toBeUndefined();
        consoleErrorSpy.mockRestore();
    });

    it("should show a named recording toast immediately when the recorder is already known", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );
        space.addUser(
            createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
            }),
        );
        const showInfoPopupSpy = vi.spyOn(recordingStore, "showInfoPopup");
        const showGenericInfoPopupSpy = vi.spyOn(recordingStore, "showGenericInfoPopup");

        receiveState(space, { recording: { recording: true, recorder: "alice-id", status: "recording" } });

        expect(showInfoPopupSpy).toHaveBeenCalledWith("Alice");
        expect(showGenericInfoPopupSpy).not.toHaveBeenCalled();
    });

    it("should show a generic recording toast after timeout and not upgrade it later", async () => {
        vi.useFakeTimers();
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );
        const showInfoPopupSpy = vi.spyOn(recordingStore, "showInfoPopup");
        const showGenericInfoPopupSpy = vi.spyOn(recordingStore, "showGenericInfoPopup");

        receiveState(space, { recording: { recording: true, recorder: "alice-id", status: "recording" } });

        await vi.advanceTimersByTimeAsync(5_000);

        expect(showGenericInfoPopupSpy).toHaveBeenCalledTimes(1);
        showInfoPopupSpy.mockClear();

        space.addUser(
            createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
            }),
        );

        await Promise.resolve();

        expect(showInfoPopupSpy).not.toHaveBeenCalled();
    });

    it("should not show a recording toast while the recording is only starting", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );

        const showInfoPopupSpy = vi.spyOn(recordingStore, "showInfoPopup");
        const showGenericInfoPopupSpy = vi.spyOn(recordingStore, "showGenericInfoPopup");

        receiveState(space, { recording: { recording: false, recorder: "alice-id", status: "starting" } });

        expect(showInfoPopupSpy).not.toHaveBeenCalled();
        expect(showGenericInfoPopupSpy).not.toHaveBeenCalled();
    });

    it("keeps the current peer on resubscription and releases stale peers on subsequent switches", async () => {
        const space = await Space.create(
            "stage",
            FilterType.LIVE_STREAMING_USERS,
            defaultRoomConnectionMock,
            videoPropertiesToSync,
            signal,
        );
        const announce = (strategy: string) =>
            space.dispatchPrivateMessage({
                spaceName: "stage",
                receiverUserId: "current-user-id",
                sender: createSpaceUser({ spaceUserId: "current-user-id" }),
                spaceEvent: {
                    event: { $case: "switchMessage", switchMessage: { strategy } },
                },
            });

        announce("WEBRTC");
        const peer = space.simplePeer;
        assert.isDefined(peer);
        const shutdown = vi.spyOn(peer, "shutdown");
        const destroy = vi.spyOn(peer, "destroy");
        announce("WEBRTC");
        expect(space.simplePeer).toBe(peer);
        expect(shutdown).not.toHaveBeenCalled();

        const invitations = space.observePrivateEvent("livekitInvitationMessage");
        announce("LIVEKIT");
        expect(shutdown).toHaveBeenCalledTimes(1);
        expect(destroy).not.toHaveBeenCalled();
        expect(invitations.observed).toBe(true);

        // Viewers can miss finalization while unsubscribed.
        announce("WEBRTC");
        expect(destroy).toHaveBeenCalledTimes(1);
        expect(space.simplePeer).toBeDefined();
        expect(space.simplePeer).not.toBe(peer);
        space.dispatchPrivateMessage({
            spaceName: "stage",
            receiverUserId: "current-user-id",
            sender: createSpaceUser({ spaceUserId: "current-user-id" }),
            spaceEvent: {
                event: { $case: "finalizeSwitchMessage", finalizeSwitchMessage: { strategy: "LIVEKIT" } },
            },
        });
        expect(invitations.observed).toBe(false);
        await space.destroy();
    });

    it("should show a private notification when recording stops unexpectedly", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );
        const playNotificationSpy = vi.spyOn(notificationPlayingStore, "playNotification");

        space.dispatchPrivateMessage({
            spaceName: "space-name",
            receiverUserId: "current-user-id",
            sender: createSpaceUser({
                spaceUserId: "alice-id",
                name: "Alice",
            }),
            spaceEvent: {
                event: {
                    $case: "recordingUnexpectedlyStoppedMessage",
                    recordingUnexpectedlyStoppedMessage: {},
                },
            },
        });

        expect(playNotificationSpy).toHaveBeenCalledTimes(1);
    });

    it("does not announce a saved recording after a failure in one of two spaces", async () => {
        const recorder = "my-id";
        const connection = {
            ...defaultRoomConnectionMock,
            emitJoinSpace: vi.fn().mockResolvedValue(recorder),
        } as unknown as RoomConnection;
        const discussion = await Space.create(
            "discussion",
            FilterType.ALL_USERS,
            connection,
            defaultPropertiesToSync,
            signal,
        );
        const stage = await Space.create("stage", FilterType.ALL_USERS, connection, defaultPropertiesToSync, signal);
        const completed = vi.spyOn(recordingStore, "showCompletedPopup");

        for (const space of [discussion, stage]) {
            receiveState(space, { recording: { recording: true, recorder, status: "recording" } });
        }
        receiveState(discussion, { recording: { recording: true, recorder, status: "stopping" } });
        discussion.dispatchPrivateMessage({
            spaceName: discussion.getName(),
            receiverUserId: recorder,
            sender: createSpaceUser({ spaceUserId: recorder }),
            spaceEvent: {
                event: { $case: "recordingUnexpectedlyStoppedMessage", recordingUnexpectedlyStoppedMessage: {} },
            },
        });
        receiveState(discussion, {});

        expect(completed).not.toHaveBeenCalled();
        expect(get(recordingStore).recordingsBySpace.stage?.status).toBe("recording");
        receiveState(stage, { recording: { recording: true, recorder, status: "stopping" } });
        receiveState(stage, {});
        expect(completed).toHaveBeenCalledOnce();
    });

    it("should send startRecording and stopRecording as space state queries", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );

        await space.state.startRecording();
        await space.state.stopRecording();

        expect(alterSpaceStateSpy).toHaveBeenCalledWith(
            "space-name",
            { $case: "startRecording", startRecording: {} },
            { timeout: 60_000 },
        );
        expect(alterSpaceStateSpy).toHaveBeenCalledWith(
            "space-name",
            { $case: "stopRecording", stopRecording: {} },
            { timeout: 60_000 },
        );
    });

    it("only notifies the readers of the slice a patch changed", async () => {
        const space = await Space.create("space-name", FilterType.ALL_USERS, defaultRoomConnectionMock, [], signal);
        receiveState(space, {});
        const pollsListener = vi.fn();
        const raisedHandsListener = vi.fn();
        const unsubscribePolls = space.state.observe("polls").subscribe(pollsListener);
        const unsubscribeHands = space.state.observe("raisedHands").subscribe(raisedHandsListener);

        space.state.applyPatch(
            JSON.stringify([{ op: "add", path: "/raisedHands/-", value: { spaceUserId: "bob", name: "Bob", at: 1 } }]),
        );

        expect(raisedHandsListener).toHaveBeenCalledTimes(2);
        expect(pollsListener).toHaveBeenCalledTimes(1);
        unsubscribePolls();
        unsubscribeHands();
    });

    it("ignores patches until the whole state arrives, then applies them", async () => {
        const space = await Space.create("space-name", FilterType.ALL_USERS, defaultRoomConnectionMock, [], signal);
        const alice = { spaceUserId: "alice-id", name: "Alice", at: 1 };
        const addAlice = JSON.stringify([{ op: "add", path: "/raisedHands/-", value: alice }]);

        space.state.applyPatch(addAlice);
        expect(get(space.state.raisedHandsStore)).toEqual([]);

        receiveState(space, {});
        space.state.applyPatch(addAlice);
        expect(get(space.state.raisedHandsStore)).toEqual([alice]);
    });

    it("shows a personal change right away and drops it once the back answered", async () => {
        let answer: () => void = () => {};
        const alterSpaceState = vi.fn(
            () =>
                new Promise<void>((resolve) => {
                    answer = resolve;
                }),
        );
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            { ...defaultRoomConnectionMock, alterSpaceState } as unknown as RoomConnection,
            [],
            signal,
        );
        receiveState(space, {});

        const raising = space.state.raiseHand(true);
        expect(get(space.state.raisedHandsStore).map((entry) => entry.spaceUserId)).toEqual([space.mySpaceUserId]);

        answer();
        await raising;
        // The back did not send the patch: nothing is left of the optimistic change.
        expect(get(space.state.raisedHandsStore)).toEqual([]);
    });

    it("reports a refused change without rejecting", async () => {
        const alterSpaceState = vi.fn().mockRejectedValue(new Error("refused"));
        const playNotification = vi.spyOn(notificationPlayingStore, "playNotification");
        vi.spyOn(console, "error").mockImplementation(() => {});
        const space = await Space.create(
            "space-name",
            FilterType.ALL_USERS,
            { ...defaultRoomConnectionMock, alterSpaceState } as unknown as RoomConnection,
            [],
            signal,
        );
        receiveState(space, {});

        await space.state.raiseHand(true);

        expect(playNotification).toHaveBeenCalled();
        expect(get(space.state.raisedHandsStore)).toEqual([]);
    });

    it("should add metadata when key is not in metadata map", async () => {
        const spaceName = "space-name";
        const metadata = new Map<string, unknown>();

        const space = await Space.create(
            spaceName,
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata,
            },
        );

        const newMetadata = new Map<string, unknown>([
            ["metadata-1", 0],
            ["metadata-2", "md2"],
            ["metadata-3", "md3"],
        ]);

        space.setMetadata(newMetadata);

        const result = space.getMetadata();

        expect(result).toStrictEqual(newMetadata);
    });
    it("should update metadata when key is already in metadata map ", async () => {
        const spaceName = "space-name";
        const metadata = new Map<string, unknown>([["metadata-1", 4]]);

        const space = await Space.create(
            spaceName,
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata,
            },
        );

        const newMetadata = new Map<string, unknown>([["metadata-1", 0]]);

        space.setMetadata(newMetadata);

        const result = space.getMetadata();

        expect(result).toStrictEqual(newMetadata);
    });
    it("should not delete metadata who is in space data but not in newMetadata map ", async () => {
        const spaceName = "space-name";
        const metadata = new Map<string, unknown>([["metadata-1", 4]]);

        const space = await Space.create(
            spaceName,
            FilterType.ALL_USERS,
            defaultRoomConnectionMock,
            defaultPropertiesToSync,
            signal,
            {
                metadata,
            },
        );

        const newMetadata = new Map<string, unknown>([
            ["metadata-2", 0],
            ["metadata-3", 0],
        ]);

        space.setMetadata(newMetadata);

        newMetadata.set("metadata-1", 4);

        const result = space.getMetadata();

        expect(result).toStrictEqual(newMetadata);
    });

    it("restores the current streaming roles after rejoining a disconnected space", async () => {
        const update = vi.fn();
        const connection = {
            ...defaultRoomConnectionMock,
            emitJoinSpace: vi.fn().mockResolvedValue("my-id"),
            emitUpdateSpaceUserMessage: update,
        };
        const space = await Space.create(
            "stage",
            FilterType.LIVE_STREAMING_USERS_WITH_FEEDBACK,
            connection as unknown as RoomConnection,
            videoPropertiesToSync,
            signal,
            { metadata: new Map<string, unknown>() },
        );
        space.startStreaming();
        space.startListenerStreaming();
        update.mockClear();
        space.onDisconnect();
        await vi.waitFor(() => expect(update).toHaveBeenCalledOnce());
        expect(update).toHaveBeenCalledWith("stage", { megaphoneState: true, attendeesState: true });

        space.onDisconnect();
        space.stopStreaming();
        update.mockClear();
        await vi.waitFor(() => expect(update).toHaveBeenCalledOnce());
        expect(update).toHaveBeenCalledWith("stage", { megaphoneState: false, attendeesState: true });
    });

    it("replaces the avatar for existing subscribers even when the old picture finishes last", async () => {
        const space = await Space.create("avatars", FilterType.ALL_USERS, defaultRoomConnectionMock, [], signal, {
            metadata: new Map(),
        });
        const original = new Deferred<string>();
        const replacement = new Deferred<string>();
        const render = vi
            .spyOn(CharacterLayerManager, "wokaBase64")
            .mockReturnValueOnce(original.promise)
            .mockReturnValueOnce(replacement.promise);
        const spaceUserId = "alice";
        const layers = [
            { id: "body", url: "body.png" },
            { id: "hat", url: "hat.png" },
        ];
        const avatar = [{ id: "robot", url: "robot.png" }];
        const user = space.addUser(createSpaceUser({ spaceUserId, characterTextures: layers }));
        const pictures: (string | undefined)[] = [];
        const unsubscribe = user.pictureStore.subscribe((picture) => pictures.push(picture));
        try {
            space.updateUserData(createSpaceUser({ spaceUserId, name: "Alice" }), ["name"]);
            expect(render).toHaveBeenCalledOnce();
            space.updateUserData(createSpaceUser({ spaceUserId, characterTextures: avatar }), ["characterTextures"]);
            expect(user.characterTextures).toEqual(avatar);
            expect(get(user.reactiveUser.characterTextures)).toEqual(avatar);
            expect(render).toHaveBeenLastCalledWith(avatar);
            replacement.resolve("robot");
            await replacement.promise;
            original.resolve("old");
            await original.promise;
            expect(pictures).toEqual([undefined, "robot"]);
        } finally {
            unsubscribe();
            render.mockRestore();
        }
    });

    it("should report a remote speaker on air, on the edges only", async () => {
        const space = await Space.create(
            "space-name",
            FilterType.LIVE_STREAMING_USERS,
            {
                ...defaultRoomConnectionMock,
                emitJoinSpace: vi.fn().mockResolvedValue("my-id"),
            } as unknown as RoomConnection,
            videoPropertiesToSync,
            signal,
            {
                metadata: new Map<string, unknown>(),
            },
        );

        const onAir: boolean[] = [];
        const unsubscribe = space.hasRemoteSpeakerStore.subscribe((value) => onAir.push(value));

        // My own airtime is not audience: it is megaphone.ended, measured elsewhere.
        space.addUser(createSpaceUser({ spaceUserId: "my-id", megaphoneState: true }));
        space.addUser(createSpaceUser({ spaceUserId: "alice-id", megaphoneState: false }));
        expect(onAir).toEqual([false]);

        // Going on air mid-stay is an update, which usersStore never re-emits for.
        space.updateUserData(createSpaceUser({ spaceUserId: "alice-id", megaphoneState: true }), ["megaphoneState"]);
        expect(onAir).toEqual([false, true]);

        // A second speaker is not a second edge, and neither is the first one leaving.
        space.addUser(createSpaceUser({ spaceUserId: "bob-id", megaphoneState: true }));
        space.removeUser("alice-id");
        expect(onAir).toEqual([false, true]);

        space.updateUserData(createSpaceUser({ spaceUserId: "bob-id", megaphoneState: false }), ["megaphoneState"]);
        expect(onAir).toEqual([false, true, false]);

        unsubscribe();
    });
});
