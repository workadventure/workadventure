import { describe, expect, it, vi } from "vitest";
import { FilterType, SpaceUser } from "@workadventure/messages";
import { emptySpaceState } from "@workadventure/shared-utils";
import { TranscriptionManager } from "../src/Model/TranscriptionManager";
import type { ICommunicationSpace } from "../src/Model/Interfaces/ICommunicationSpace";
import type { ICommunicationState, ITranscribableState } from "../src/Model/Interfaces/ICommunicationState";
import type { ICommunicationStrategy, ITranscribableStrategy } from "../src/Model/Interfaces/ICommunicationStrategy";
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

function createState(type: CommunicationType): ICommunicationState<ICommunicationStrategy> {
    return {
        communicationType: type,
        init: vi.fn().mockResolvedValue(undefined),
        finalize: vi.fn(),
        switchState: vi.fn(),
        handleUserAdded: vi.fn().mockResolvedValue(undefined),
        handleUserDeleted: vi.fn().mockResolvedValue(undefined),
        handleUserUpdated: vi.fn().mockResolvedValue(undefined),
        handleUserToNotifyAdded: vi.fn().mockResolvedValue(undefined),
        handleUserToNotifyDeleted: vi.fn().mockResolvedValue(undefined),
        handleMeetingConnectionRestartMessage: vi.fn(),
    };
}

function createTranscribableState() {
    const mocks = {
        handleStartTranscription: vi.fn().mockResolvedValue(undefined),
        handleStopTranscription: vi.fn().mockResolvedValue(undefined),
    };
    const state: ITranscribableState<ITranscribableStrategy> = {
        ...createState(CommunicationType.LIVEKIT),
        ...mocks,
    };
    return { state, mocks };
}

function createDependencies(initialState: ICommunicationState<ICommunicationStrategy>) {
    let currentState = initialState;
    // Records the transcription slice each updateState call produces, as the clients receive it.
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
            publishState(spaceState.transcription);
        },
        stopRecordingByServer: vi.fn().mockResolvedValue(undefined),
        getUser: vi.fn(),
        world: "world",
        getState: () => emptySpaceState(),
        filterType: FilterType.ALL_USERS,
    };
    const executeImmediateTransition = vi.fn<ITransitionOrchestrator["executeImmediateTransition"]>();
    const orchestrator: ITransitionOrchestrator = {
        executeImmediateTransition,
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
    const transitionTo = vi.fn((state: ICommunicationState<ICommunicationStrategy>) => {
        currentState = state;
        return Promise.resolve();
    });
    const lifecycleManager: IStateLifecycleManager = {
        getCurrentState: vi.fn(() => currentState),
        transitionTo,
        dispatchSwitchEvent: vi.fn(),
        dispose: vi.fn(),
    };
    const manager = new TranscriptionManager(space, orchestrator, userRegistry, lifecycleManager);

    return { manager, publishState, executeImmediateTransition, transitionTo };
}

describe("TranscriptionManager", () => {
    it("dispatches the agent in a LiveKit space and publishes the transcriber", async () => {
        const { state, mocks } = createTranscribableState();
        const { manager, publishState, executeImmediateTransition } = createDependencies(state);

        await manager.startTranscription(createUser("user-1"));

        expect(mocks.handleStartTranscription).toHaveBeenCalledOnce();
        expect(executeImmediateTransition).not.toHaveBeenCalled();
        expect(manager.isTranscribing).toBe(true);
        expect(publishState).toHaveBeenLastCalledWith({ transcriber: "user-1" });
    });

    it("switches a P2P space to LiveKit before dispatching the agent", async () => {
        const { state, mocks } = createTranscribableState();
        const { manager, executeImmediateTransition, transitionTo } = createDependencies(
            createState(CommunicationType.WEBRTC),
        );
        executeImmediateTransition.mockResolvedValue(state);

        await manager.startTranscription(createUser("user-1"));

        expect(executeImmediateTransition).toHaveBeenCalledWith(
            CommunicationType.LIVEKIT,
            expect.objectContaining({ playUri: "https://play.test" }),
        );
        expect(transitionTo).toHaveBeenCalledWith(state);
        expect(mocks.handleStartTranscription).toHaveBeenCalledOnce();
    });

    it("publishes nothing and accepts a new start when the dispatch fails", async () => {
        const { state, mocks } = createTranscribableState();
        mocks.handleStartTranscription.mockRejectedValueOnce(new Error("LiveKit down"));
        const { manager, publishState } = createDependencies(state);

        await expect(manager.startTranscription(createUser("user-1"))).rejects.toThrow("LiveKit down");
        expect(manager.isTranscribing).toBe(false);
        expect(publishState).not.toHaveBeenCalled();

        await manager.startTranscription(createUser("user-2"));
        expect(publishState).toHaveBeenLastCalledWith({ transcriber: "user-2" });
    });

    it("lets only the transcriber stop it", async () => {
        const { state, mocks } = createTranscribableState();
        const { manager, publishState } = createDependencies(state);
        await manager.startTranscription(createUser("user-1"));

        await expect(manager.stopTranscription(createUser("user-2"))).rejects.toThrow(
            "User is not the one transcribing",
        );
        expect(mocks.handleStopTranscription).not.toHaveBeenCalled();

        await manager.stopTranscription(createUser("user-1"));
        expect(mocks.handleStopTranscription).toHaveBeenCalledOnce();
        expect(manager.isTranscribing).toBe(false);
        expect(publishState).toHaveBeenLastCalledWith({ transcriber: null });
    });

    it("refuses a second start while a transcription runs", async () => {
        const { state } = createTranscribableState();
        const { manager } = createDependencies(state);
        await manager.startTranscription(createUser("user-1"));

        await expect(manager.startTranscription(createUser("user-2"))).rejects.toThrow("Transcription already started");
    });

    it("stops when the transcriber leaves, not when someone else does", async () => {
        const { state, mocks } = createTranscribableState();
        const { manager } = createDependencies(state);
        const transcriber = createUser("user-1");
        await manager.startTranscription(transcriber);

        await expect(manager.stopTranscriptionIfTranscriberMatches("user-2")).resolves.toBeNull();
        expect(mocks.handleStopTranscription).not.toHaveBeenCalled();

        await expect(manager.stopTranscriptionIfTranscriberMatches("user-1")).resolves.toBe(transcriber);
        expect(mocks.handleStopTranscription).toHaveBeenCalledOnce();
        expect(manager.isTranscribing).toBe(false);
    });
});
