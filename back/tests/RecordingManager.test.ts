import { setImmediate } from "node:timers/promises";
import { describe, expect, it, vi } from "vitest";
import { FilterType, SpaceUser } from "@workadventure/messages";
import { Deferred, emptySpaceState } from "@workadventure/shared-utils";
import { RecordingManager } from "../src/Model/RecordingManager";
import type { ICommunicationSpace } from "../src/Model/Interfaces/ICommunicationSpace";
import type { IRecordableState } from "../src/Model/Interfaces/ICommunicationState";
import type { IRecordableStrategy } from "../src/Model/Interfaces/ICommunicationStrategy";
import { CommunicationType } from "../src/Model/Types/CommunicationTypes";
import type { ITransitionOrchestrator } from "../src/Model/Interfaces/ITransitionOrchestrator";
import type { IUserRegistry } from "../src/Model/Interfaces/IUserRegistry";
import type { IStateLifecycleManager } from "../src/Model/Interfaces/IStateLifecycleManager";

function createUser(spaceUserId: string): SpaceUser {
    return SpaceUser.fromPartial({
        spaceUserId,
        uuid: `uuid-${spaceUserId}`,
        name: `User ${spaceUserId}`,
        playUri: "https://play.test",
    });
}

function createRecordableState() {
    type StartRecordingResult = { egressId: string; roomName: string };
    const mocks = {
        handleStartRecording: vi
            .fn<(user: SpaceUser, recordingSessionId: string) => Promise<StartRecordingResult>>()
            .mockResolvedValue({ egressId: "egress-1", roomName: "test-space" }),
        handleStopRecording: vi.fn().mockResolvedValue(undefined),
        handleLivekitWebhook: vi.fn().mockResolvedValue("ignored"),
    };

    const state: IRecordableState<IRecordableStrategy> = {
        communicationType: CommunicationType.LIVEKIT,
        init: vi.fn().mockResolvedValue(undefined),
        finalize: vi.fn(),
        switchState: vi.fn(),
        handleUserAdded: vi.fn().mockResolvedValue(undefined),
        handleUserDeleted: vi.fn().mockResolvedValue(undefined),
        handleUserUpdated: vi.fn().mockResolvedValue(undefined),
        handleUserToNotifyAdded: vi.fn().mockResolvedValue(undefined),
        handleUserToNotifyDeleted: vi.fn().mockResolvedValue(undefined),
        handleMeetingConnectionRestartMessage: vi.fn(),
        handleStartRecording: mocks.handleStartRecording,
        handleStopRecording: mocks.handleStopRecording,
        handleLivekitWebhook: mocks.handleLivekitWebhook,
    };

    return { state, mocks };
}

function createDependencies(state: IRecordableState<IRecordableStrategy>) {
    // Records the recording slice each updateState call produces, so the tests read like the broadcast state.
    const publishState = vi.fn();
    const space: ICommunicationSpace = {
        getAllUsers: () => [],
        getUsersInFilter: () => [],
        getUsersToNotify: () => [],
        getRecordingState: () => ({ isRecording: false, recorder: null, status: "idle" }),
        dispatchPrivateEvent: vi.fn(),
        dispatchPublicEvent: vi.fn(),
        getSpaceName: () => "test-space",
        getPropertiesToSync: () => ["cameraState", "microphoneState"],
        updateState: (mutate) => {
            const spaceState = emptySpaceState();
            mutate(spaceState);
            publishState({ recording: spaceState.recording });
        },
        stopRecordingByServer: vi.fn().mockResolvedValue(undefined),
        getUser: vi.fn(),
        world: "world",
        getState: () => emptySpaceState(),
        filterType: FilterType.ALL_USERS,
    };
    const orchestrator: ITransitionOrchestrator = {
        executeImmediateTransition: vi.fn().mockResolvedValue(state),
        scheduleDelayedTransition: vi.fn().mockReturnValue({ abortController: new AbortController() }),
        cancelPendingTransition: vi.fn(),
        hasPendingTransition: vi.fn().mockReturnValue(false),
        waitForTransitionLock: vi.fn().mockResolvedValue(undefined),
        setTransitionLock: vi.fn(),
        clearTransitionLock: vi.fn(),
        dispose: vi.fn(),
    };
    const userRegistry: IUserRegistry = {
        addUser: vi.fn(),
        deleteUser: vi.fn(),
        hasUser: vi.fn().mockReturnValue(false),
        getUsers: vi.fn().mockReturnValue(new Map()),
        addUserToNotify: vi.fn(),
        deleteUserToNotify: vi.fn(),
        hasUserToNotify: vi.fn().mockReturnValue(false),
        getUsersToNotify: vi.fn().mockReturnValue(new Map()),
        getTotalCount: vi.fn().mockReturnValue(0),
    };
    const lifecycleManager: IStateLifecycleManager = {
        getCurrentState: vi.fn().mockReturnValue(state),
        transitionTo: vi.fn().mockResolvedValue(undefined),
        dispatchSwitchEvent: vi.fn(),
        dispose: vi.fn(),
    };

    return { space, publishState, orchestrator, userRegistry, lifecycleManager };
}

function getRecordingSessionId(
    handleStartRecording: ReturnType<typeof vi.fn<(user: SpaceUser, recordingSessionId: string) => Promise<unknown>>>,
): string {
    const lastCall = handleStartRecording.mock.calls.at(-1);
    expect(lastCall).toBeDefined();

    const recordingSessionId = lastCall?.[1];
    expect(recordingSessionId).toEqual(expect.any(String));
    return recordingSessionId as string;
}

describe("RecordingManager", () => {
    it("stays in starting until the start webhook confirms the egress", async () => {
        const { state, mocks } = createRecordableState();
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        await manager.startRecording(user);
        const recordingSessionId = getRecordingSessionId(mocks.handleStartRecording);

        expect(manager.getRecordingState().status).toBe("starting");
        expect(mocks.handleStartRecording).toHaveBeenCalledWith(user, recordingSessionId);
        expect(publishState).toHaveBeenCalledTimes(1);
        expect(publishState).toHaveBeenNthCalledWith(1, {
            recording: {
                recorder: "user-1",
                recording: false,
                status: "starting",
            },
        });

        expect(manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-1", "test-space")).toBe(true);
        expect(publishState).toHaveBeenNthCalledWith(2, {
            recording: {
                recorder: "user-1",
                recording: true,
                status: "recording",
            },
        });
    });

    it("accepts a started webhook before the LiveKit start call resolves", async () => {
        const { state, mocks } = createRecordableState();
        const rpc = new Deferred<{ egressId: string; roomName: string }>();
        mocks.handleStartRecording.mockReturnValueOnce(rpc.promise);
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        const startPromise = manager.startRecording(user);
        expect(mocks.handleStartRecording).toHaveBeenCalledTimes(1);

        const recordingSessionId = getRecordingSessionId(mocks.handleStartRecording);
        expect(manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-1", "test-space")).toBe(true);

        rpc.resolve({ egressId: "egress-1", roomName: "test-space" });
        await startPromise;

        expect(manager.getRecordingState().status).toBe("recording");
        expect(publishState).toHaveBeenCalledTimes(2);
    });

    it("keeps a confirmed recording when the start RPC times out", async () => {
        const { state, mocks } = createRecordableState();
        mocks.handleStartRecording.mockRejectedValueOnce(new Error("timeout"));
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        const start = manager.startRecording(user);
        const sessionId = getRecordingSessionId(mocks.handleStartRecording);
        expect(manager.confirmRecordingStartedByWebhook(sessionId, "egress-1", "test-space")).toBe(true);
        await start;
        expect(manager.getRecordingState().status).toBe("recording");
        expect(publishState).toHaveBeenCalledTimes(2);
        await manager.stopRecording(user);
        expect(mocks.handleStopRecording).toHaveBeenCalledWith("egress-1");
    });

    it("accepts an end webhook before start confirmation when a stop was requested", async () => {
        const { state } = createRecordableState();
        const { space, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        await manager.startRecording(user);
        await manager.stopRecording(user);
        const [sessionId] = manager.getRecordingSessionIds();
        expect(manager.finishRecordingByWebhook(sessionId, "egress-1", "test-space")).toMatchObject({
            processed: true,
            unexpected: false,
            hasActiveSessions: false,
        });
    });

    it("removes the session only once when the end webhook precedes a failed start", async () => {
        const { state, mocks } = createRecordableState();
        mocks.handleStartRecording.mockRejectedValueOnce(new Error("start failed"));
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        manager.onSessionRemoved = vi.fn();

        const start = manager.startRecording(createUser("user-1"));
        const sessionId = getRecordingSessionId(mocks.handleStartRecording);
        expect(manager.finishRecordingByWebhook(sessionId, "egress-1", "test-space").unexpected).toBe(true);
        await expect(start).rejects.toThrow("start failed");
        expect(manager.onSessionRemoved).toHaveBeenCalledTimes(1);
        expect(publishState).toHaveBeenCalledTimes(2);
    });

    it("accepts a confirmed stop even if the stop RPC later fails", async () => {
        const { state, mocks } = createRecordableState();
        mocks.handleStopRecording.mockRejectedValueOnce(new Error("timeout"));
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        await manager.startRecording(user);
        const sessionId = getRecordingSessionId(mocks.handleStartRecording);
        manager.confirmRecordingStartedByWebhook(sessionId, "egress-1", "test-space");
        const stop = manager.stopRecording(user);
        expect(manager.finishRecordingByWebhook(sessionId, "egress-1", "test-space").processed).toBe(true);
        expect(await stop).toBe(user);
        expect(manager.getRecordingState().status).toBe("idle");
        expect(publishState).toHaveBeenCalledTimes(4);
    });

    it("ignores mismatched webhook events", async () => {
        const { state, mocks } = createRecordableState();
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);

        await manager.startRecording(createUser("user-1"));
        const recordingSessionId = getRecordingSessionId(mocks.handleStartRecording);

        expect(manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-2", "test-space")).toBe(false);
        expect(manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-1", "wrong-room")).toBe(false);
        expect(publishState).toHaveBeenCalledTimes(1);
    });

    it("returns recorder information when an unexpected end webhook is processed", async () => {
        const { state, mocks } = createRecordableState();
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        await manager.startRecording(user);
        const recordingSessionId = getRecordingSessionId(mocks.handleStartRecording);
        manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-1", "test-space");

        const result = manager.finishRecordingByWebhook(recordingSessionId, "egress-1", "test-space");

        expect(result).toEqual({
            processed: true,
            recorder: user,
            unexpected: true,
            hasActiveSessions: false,
        });
        expect(publishState).toHaveBeenNthCalledWith(3, {
            recording: {
                recorder: null,
                recording: false,
                status: "idle",
            },
        });
    });

    it("tells its owner when a session starts and stops waiting for its egress", async () => {
        const { state, mocks } = createRecordableState();
        const { space, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        manager.onSessionAdded = vi.fn();
        manager.onSessionRemoved = vi.fn();

        await manager.startRecording(createUser("user-1"));
        const recordingSessionId = getRecordingSessionId(mocks.handleStartRecording);
        expect(manager.onSessionAdded).toHaveBeenCalledWith(recordingSessionId);
        expect(manager.onSessionRemoved).not.toHaveBeenCalled();

        manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-1", "test-space");
        manager.finishRecordingByWebhook(recordingSessionId, "egress-1", "test-space");
        expect(manager.onSessionRemoved).toHaveBeenCalledWith(recordingSessionId);
    });

    it("rejects the start and queued stop and rolls back to idle when start fails", async () => {
        const { state, mocks } = createRecordableState();
        mocks.handleStartRecording.mockRejectedValueOnce(new Error("boom"));
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);

        const user = createUser("user-1");
        const start = manager.startRecording(user);
        const stop = manager.stopRecording(user);
        await Promise.all([expect(start).rejects.toThrow("boom"), expect(stop).rejects.toThrow("boom")]);
        expect(mocks.handleStopRecording).not.toHaveBeenCalled();

        expect(publishState).toHaveBeenNthCalledWith(1, {
            recording: {
                recorder: "user-1",
                recording: false,
                status: "starting",
            },
        });
        expect(publishState).toHaveBeenNthCalledWith(2, {
            recording: {
                recorder: null,
                recording: false,
                status: "idle",
            },
        });
    });

    it("deduplicates duplicate start requests from the same owner", async () => {
        const { state, mocks } = createRecordableState();
        const rpc = new Deferred<{ egressId: string; roomName: string }>();
        mocks.handleStartRecording.mockReturnValueOnce(rpc.promise);
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        const firstStart = manager.startRecording(user);
        const secondStart = manager.startRecording(user);

        expect(mocks.handleStartRecording).toHaveBeenCalledTimes(1);
        rpc.resolve({ egressId: "egress-1", roomName: "test-space" });
        await Promise.all([firstStart, secondStart]);

        expect(publishState).toHaveBeenCalledTimes(1);
    });

    it.each(["success", "failure"])("shares a pending stop with the owner's next start on %s", async (outcome) => {
        const { state, mocks } = createRecordableState();
        const rpc = new Deferred<void>();
        mocks.handleStopRecording.mockReturnValueOnce(rpc.promise);
        const { space, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const owner = createUser("user-1");
        await manager.startRecording(owner);
        const sessionId = getRecordingSessionId(mocks.handleStartRecording);
        manager.confirmRecordingStartedByWebhook(sessionId, "egress-1", "test-space");

        const stop = manager.stopRecording(owner);
        const nextStart = manager.startRecording(owner);
        const replies = Promise.allSettled([stop, nextStart]);
        await expect(manager.startRecording(createUser("user-2"))).rejects.toThrow("Recording is already stopping");
        expect(await Promise.race([nextStart, setImmediate("pending")])).toBe("pending");
        if (outcome === "success") {
            rpc.resolve();
            expect(await replies).toEqual([
                { status: "fulfilled", value: owner },
                { status: "fulfilled", value: undefined },
            ]);
            await expect(manager.startRecording(owner)).rejects.toThrow("Recording is already stopping");
        } else {
            const failure = new Error("stop failed");
            rpc.reject(failure);
            const rejected = { status: "rejected", reason: failure };
            expect(await replies).toEqual([rejected, rejected]);
        }
        expect(mocks.handleStartRecording).toHaveBeenCalledTimes(1);
        expect(mocks.handleStopRecording).toHaveBeenCalledTimes(1);
    });

    it("rejects start and stop requests from another user while a recording is owned", async () => {
        const { state, mocks } = createRecordableState();
        const { space, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const owner = createUser("user-1");
        const otherUser = createUser("user-2");

        await manager.startRecording(owner);
        const recordingSessionId = getRecordingSessionId(mocks.handleStartRecording);
        manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-1", "test-space");

        await expect(manager.startRecording(otherUser)).rejects.toThrow("Recording already started");
        await expect(manager.stopRecording(otherUser)).rejects.toThrow("User is not the one recording");
    });

    it("stops automatically after start completes when the owner leaves during starting", async () => {
        const { state, mocks } = createRecordableState();
        const rpc = new Deferred<{ egressId: string; roomName: string }>();
        mocks.handleStartRecording.mockReturnValueOnce(rpc.promise);
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        const startPromise = manager.startRecording(user);
        const recordingSessionId = getRecordingSessionId(mocks.handleStartRecording);
        const leavePromise = manager.stopRecordingIfRecorderMatches("user-1");

        rpc.resolve({ egressId: "egress-1", roomName: "test-space" });

        await startPromise;
        await expect(leavePromise).resolves.toEqual(user);
        expect(mocks.handleStopRecording).not.toHaveBeenCalled();

        manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-1", "test-space");
        expect(mocks.handleStopRecording).toHaveBeenCalledTimes(1);
        expect(mocks.handleStopRecording).toHaveBeenCalledWith("egress-1");
        expect(publishState).toHaveBeenNthCalledWith(1, {
            recording: {
                recorder: "user-1",
                recording: false,
                status: "starting",
            },
        });
        expect(publishState).toHaveBeenNthCalledWith(2, {
            recording: {
                recorder: "user-1",
                recording: true,
                status: "recording",
            },
        });
        expect(publishState).toHaveBeenNthCalledWith(3, {
            recording: {
                recorder: "user-1",
                recording: true,
                status: "stopping",
            },
        });

        expect(manager.finishRecordingByWebhook(recordingSessionId, "egress-1", "test-space")).toEqual({
            processed: true,
            recorder: user,
            unexpected: false,
            hasActiveSessions: false,
        });
        expect(publishState).toHaveBeenNthCalledWith(4, {
            recording: {
                recorder: null,
                recording: false,
                status: "idle",
            },
        });
    });

    it("settles queued stops from one failed stop even while the start RPC is pending", async () => {
        const { state, mocks } = createRecordableState();
        const rpc = new Deferred<{ egressId: string; roomName: string }>();
        mocks.handleStartRecording.mockReturnValueOnce(rpc.promise);
        const failure = new Error("stop failed");
        mocks.handleStopRecording.mockRejectedValueOnce(failure);
        const { space, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        const starts = Promise.all([manager.startRecording(user), manager.startRecording(user)]);
        const stops = Promise.allSettled([manager.stopRecording(user), manager.stopRecordingByServer()]);
        const sessionId = getRecordingSessionId(mocks.handleStartRecording);
        expect(manager.confirmRecordingStartedByWebhook(sessionId, "egress-1", "test-space")).toBe(true);

        const replies = Promise.all([starts, stops]);
        const beforeStartResponse = await Promise.race([replies, setImmediate()]);
        rpc.reject(new Error("late timeout"));
        await replies;
        expect(mocks.handleStopRecording).toHaveBeenCalledTimes(1);
        const rejected = { status: "rejected", reason: failure };
        expect(beforeStartResponse).toEqual([
            [undefined, undefined],
            [rejected, rejected],
        ]);
        expect(manager.getRecordingState().status).toBe("recording");

        await manager.stopRecording(user);
        expect(mocks.handleStopRecording).toHaveBeenCalledTimes(2);
    });

    it("rolls back to recording when stop fails", async () => {
        const { state, mocks } = createRecordableState();
        mocks.handleStopRecording.mockRejectedValueOnce(new Error("stop-failed"));
        const { space, publishState, orchestrator, userRegistry, lifecycleManager } = createDependencies(state);
        const manager = new RecordingManager(space, orchestrator, userRegistry, lifecycleManager);
        const user = createUser("user-1");

        await manager.startRecording(user);
        const recordingSessionId = getRecordingSessionId(mocks.handleStartRecording);
        manager.confirmRecordingStartedByWebhook(recordingSessionId, "egress-1", "test-space");
        await expect(manager.stopRecording(user)).rejects.toThrow("stop-failed");

        expect(publishState).toHaveBeenNthCalledWith(3, {
            recording: {
                recorder: "user-1",
                recording: true,
                status: "stopping",
            },
        });
        expect(publishState).toHaveBeenNthCalledWith(4, {
            recording: {
                recorder: "user-1",
                recording: true,
                status: "recording",
            },
        });
    });
});
