import * as Sentry from "@sentry/node";
import {
    type HandleLivekitWebhookRequest,
    RecordingWebhookPhase,
    type HandleRecordingWebhookRequest,
    type MeetingConnectionRestartMessage,
    type SpaceUser,
    type SpaceKind,
    type MicrophoneTrackPublishedMessage,
    FilterType,
} from "@workadventure/messages";
import { LIVEKIT_SWITCH_ON_CPU_LIMITATION, MAX_USERS_FOR_WEBRTC } from "../Enum/EnvironmentVariable";
import { adminApi, type RecordingEventPayload } from "../Services/AdminApi";
import type { LivekitCredentialsResponse } from "../Services/Repository/LivekitCredentialsResponse";
import type { ICommunicationSpace } from "./Interfaces/ICommunicationSpace";
import type { ICommunicationManager } from "./Interfaces/ICommunicationManager";
import type { ICommunicationState, IRecordableState } from "./Interfaces/ICommunicationState";
import { CommunicationType } from "./Types/CommunicationTypes";
import { WebRTCState } from "./States/WebRTCState";
import { VoidState } from "./States/VoidState";
import { livekitCredentialsFromAdmin } from "./States/StateFactory";
import type { IRecordingManager, ManagedRecordingState } from "./RecordingManager";
import { RecordingManager } from "./RecordingManager";
import type { ITranscriptionManager } from "./TranscriptionManager";
import { TranscriptionManager } from "./TranscriptionManager";
import { SessionAnalytics, type SessionEndReason } from "./SessionAnalytics";
import { AutoRecorder } from "./AutoRecorder";
import { UserRegistry } from "./Services/UserRegistry";
import { TransitionPolicy } from "./Policies/TransitionPolicy";
import { TransitionOrchestrator } from "./Services/TransitionOrchestrator";
import { StateLifecycleManager } from "./Services/StateLifecycleManager";
import { LivekitAvailabilityService } from "./Services/LivekitAvailabilityService";
import type { IUserRegistry } from "./Interfaces/IUserRegistry";
import type { ITransitionPolicy } from "./Interfaces/ITransitionPolicy";
import type { ITransitionOrchestrator, TransitionContext } from "./Interfaces/ITransitionOrchestrator";
import type { IStateLifecycleManager } from "./Interfaces/IStateLifecycleManager";
import type { ICommunicationStrategy, IRecordableStrategy } from "./Interfaces/ICommunicationStrategy";

/**
 * The recordings of this back still waiting for LiveKit to report their egress, by session.
 * A LiveKit webhook finds its recording here rather than through its space: the end of an
 * egress only comes once the file is uploaded, often after the space was destroyed (everyone
 * left the meeting, the bubble dissolved) or even recreated under the same name. A destroyed
 * space's manager stays here until then, so that end still reaches the admin (the customer's
 * recording.completed webhook). The hour bounds an egress that never reports.
 */
const recordingsBySession = new Map<string, CommunicationManager>();
const ORPHANED_RECORDING_TTL_MS = 60 * 60 * 1000;

export function findRecording(recordingSessionId: string): CommunicationManager | undefined {
    return recordingsBySession.get(recordingSessionId);
}

/**
 * Factory interface for creating the initial communication state.
 * Used for dependency injection in tests.
 */
export interface InitialStateFactory {
    createInitialState(
        space: ICommunicationSpace,
        users: ReadonlyMap<string, SpaceUser>,
        usersToNotify: ReadonlyMap<string, SpaceUser>,
    ): ICommunicationState<ICommunicationStrategy>;
}

/**
 * Default implementation of InitialStateFactory.
 * Creates WebRTCState or VoidState based on media properties.
 */
export class DefaultInitialStateFactory implements InitialStateFactory {
    createInitialState(
        space: ICommunicationSpace,
        users: ReadonlyMap<string, SpaceUser>,
        usersToNotify: ReadonlyMap<string, SpaceUser>,
    ): ICommunicationState<ICommunicationStrategy> {
        const propertiesToSync = space.getPropertiesToSync();
        const hasMediaProperties = propertiesToSync.some((prop) =>
            ["cameraState", "microphoneState", "screenSharingState"].includes(prop),
        );

        return hasMediaProperties ? new WebRTCState(space, users, usersToNotify) : new VoidState();
    }
}

/**
 * Dependencies for CommunicationManager.
 * All fields are optional - defaults will be used if not provided.
 */
export interface CommunicationManagerDependencies {
    userRegistry?: IUserRegistry;
    policy?: ITransitionPolicy;
    orchestrator?: ITransitionOrchestrator;
    lifecycleManager?: IStateLifecycleManager;
    initialStateFactory?: InitialStateFactory;
    livekitToWebRTCDelayMs?: number;
    recordingManager?: IRecordingManager;
    transcriptionManager?: ITranscriptionManager;
    sessionAnalytics?: SessionAnalytics;
    autoRecorder?: AutoRecorder;
    /** Where recording lifecycle events go; the admin API by default. */
    recordingEventNotifier?: (payload: RecordingEventPayload) => Promise<void>;
}

/**
 * Facade for managing communication states in a space.
 *
 * This class coordinates multiple specialized services:
 * - UserRegistry: manages user collections
 * - TransitionPolicy: decides when transitions should occur (pure logic)
 * - TransitionOrchestrator: executes transitions with proper timing and cancellation
 * - StateLifecycleManager: manages state initialization and finalization
 *
 * Single Responsibility: Coordinate the services and expose a simple API.
 */
export class CommunicationManager implements ICommunicationManager {
    private readonly userRegistry: IUserRegistry;
    private readonly policy: ITransitionPolicy;
    private readonly orchestrator: ITransitionOrchestrator;
    private readonly lifecycleManager: IStateLifecycleManager;
    private readonly space: ICommunicationSpace;
    private readonly _recordingManager: IRecordingManager;
    private readonly _transcriptionManager: ITranscriptionManager;
    /**
     * The meetings and broadcasts this space held, measured. Owned here like the
     * recording, the other session a space keeps: both begin and end inside the space,
     * and neither is the space's own business to hold.
     *
     * It is fed from `Space`, not derived from the registries above. Those carry who
     * crossed the filter and who is watching — transport facts, true today of everyone
     * present only because every front happens to subscribe to a store of its space.
     * `Space.addUser` IS presence, and a participation's start and end have to be.
     */
    private readonly _sessionAnalytics: SessionAnalytics;
    /** Records every microphone of the space's meetings when its world asks for it; unrelated to `_recordingManager`. */
    private readonly autoRecorder: AutoRecorder;
    private worldSettingsAsked = false;
    /** The world's own P2P threshold, read by the policy: set from the admin's answer (see askWorldSettings). */
    private readonly world: { maxUsersForWebRTC?: number } = {};
    private readonly recordingEventNotifier: (payload: RecordingEventPayload) => Promise<void>;
    private destroyed = false;

    private static readonly DEFAULT_LIVEKIT_TO_WEBRTC_DELAY_MS = 20_000; // 20 seconds

    /**
     * Creates a new CommunicationManager.
     *
     * @param space - The communication space to manage
     * @param dependencies - Optional dependencies for dependency injection (useful for testing)
     */
    constructor(space: ICommunicationSpace, dependencies: CommunicationManagerDependencies = {}) {
        this.space = space;

        const delayMs = dependencies.livekitToWebRTCDelayMs ?? CommunicationManager.DEFAULT_LIVEKIT_TO_WEBRTC_DELAY_MS;

        // Initialize user registry
        this.userRegistry = dependencies.userRegistry ?? new UserRegistry();

        // Initialize transition orchestrator
        this.orchestrator = dependencies.orchestrator ?? new TransitionOrchestrator(delayMs);

        // Create initial state using factory or default
        if (dependencies.lifecycleManager) {
            this.lifecycleManager = dependencies.lifecycleManager;
        } else {
            const stateFactory = dependencies.initialStateFactory ?? new DefaultInitialStateFactory();
            const initialState = stateFactory.createInitialState(
                this.space,
                this.userRegistry.getUsers(),
                this.userRegistry.getUsersToNotify(),
            );
            this.lifecycleManager = new StateLifecycleManager(initialState);
            initialState.init().catch((e) => {
                console.error("Error during initial state initialization:", e);
                Sentry.captureException(e);
            });
        }
        this._recordingManager =
            dependencies.recordingManager ??
            new RecordingManager(this.space, this.orchestrator, this.userRegistry, this.lifecycleManager);
        this._transcriptionManager =
            dependencies.transcriptionManager ??
            new TranscriptionManager(this.space, this.orchestrator, this.userRegistry, this.lifecycleManager);
        this._recordingManager.onSessionAdded = (recordingSessionId) =>
            recordingsBySession.set(recordingSessionId, this);
        this._recordingManager.onSessionRemoved = (recordingSessionId) =>
            recordingsBySession.delete(recordingSessionId);
        this.recordingEventNotifier =
            dependencies.recordingEventNotifier ?? ((payload) => adminApi.notifyRecordingEvent(payload));

        this._sessionAnalytics =
            dependencies.sessionAnalytics ??
            new SessionAnalytics(
                this.space.getSpaceName(),
                this.space.world,
                () => this.sessionKind(),
                undefined,
                undefined,
                () => this.lifecycleManager.getCurrentState().communicationType,
            );
        // Every transition goes through the lifecycle manager, the recording's included.
        this.lifecycleManager.onTransition = () => this._sessionAnalytics.transportChanged();

        // A recorded meeting is a session as the analytics count it, so its files sit under that session's id.
        this.autoRecorder =
            dependencies.autoRecorder ?? new AutoRecorder(this.space, () => this.lifecycleManager.getCurrentState());
        this._sessionAnalytics.onSessionChanged = (session) => this.autoRecorder.sessionChanged(session);

        // Initialize transition policy with LiveKit availability checker
        this.policy =
            dependencies.policy ??
            new TransitionPolicy(
                MAX_USERS_FOR_WEBRTC,
                new LivekitAvailabilityService(),
                this._recordingManager,
                LIVEKIT_SWITCH_ON_CPU_LIMITATION,
                this.autoRecorder,
                this.world,
                this._transcriptionManager,
            );
    }

    public getRecordingState(): ManagedRecordingState {
        return this._recordingManager.getRecordingState();
    }

    public async handleUserAdded(user: SpaceUser): Promise<void> {
        const wasPresent = this.isPresent(user.spaceUserId);
        this._recordingManager.handleAddUser(user);
        this.userRegistry.addUser(user);
        this.syncPresence(user, wasPresent);
        this.cancelPendingTransitionIfNeeded();
        this.askWorldSettings(user);

        // Decide the strategy before telling the joiner which one to use. If this join tips the
        // bubble into LiveKit, the old state's switchState() already told the joiner (the registry
        // maps are shared with the states) and the new state's init() already added them.
        const stateBefore = this.lifecycleManager.getCurrentState();
        await this.evaluateAndHandleTransition(user);
        if (this.lifecycleManager.getCurrentState() === stateBefore) {
            await stateBefore.handleUserAdded(user);
        }
    }

    public async handleUserDeleted(user: SpaceUser): Promise<void> {
        const wasPresent = this.isPresent(user.spaceUserId);
        this.userRegistry.deleteUser(user.spaceUserId);
        this.autoRecorder.userLeft(user.spaceUserId);
        this.syncPresence(user, wasPresent);
        this.cancelPendingTransitionIfNeeded();

        await this.lifecycleManager.getCurrentState().handleUserDeleted(user);
        await this.evaluateAndHandleTransition(user);
    }

    public async handleUserUpdated(user: SpaceUser, updateMask: string[] = []): Promise<void> {
        await this.lifecycleManager.getCurrentState().handleUserUpdated(user);

        // The one field update the policy looks at: a member raising its cpuLimited flag
        if (updateMask.includes("cpuLimited")) {
            this.cancelPendingTransitionIfNeeded();
            await this.evaluateAndHandleTransition(user);
        }
    }

    public async handleUserToNotifyAdded(user: SpaceUser): Promise<void> {
        const wasPresent = this.isPresent(user.spaceUserId);
        this.userRegistry.addUserToNotify(user);
        this.syncPresence(user, wasPresent);
        this.cancelPendingTransitionIfNeeded();

        // Same ordering as handleUserAdded.
        const stateBefore = this.lifecycleManager.getCurrentState();
        await this.evaluateAndHandleTransition(user);
        if (this.lifecycleManager.getCurrentState() === stateBefore) {
            await stateBefore.handleUserToNotifyAdded(user);
        }
    }

    public async handleUserToNotifyDeleted(user: SpaceUser): Promise<void> {
        const wasPresent = this.isPresent(user.spaceUserId);
        this.userRegistry.deleteUserToNotify(user.spaceUserId);
        this.syncPresence(user, wasPresent);
        this.cancelPendingTransitionIfNeeded();

        await this.lifecycleManager.getCurrentState().handleUserToNotifyDeleted(user);
        await this.evaluateAndHandleTransition(user);
    }

    /**
     * At the first join of a media space, asks the admin for the world's LiveKit settings before the transport is
     * chosen: a recorded space starts on LiveKit rather than in P2P, and a world may move to LiveKit at its own user
     * count. The transition lock is held meanwhile, so every join waits for the answer. Without an admin, nothing is
     * asked: the environment's threshold applies and nothing is recorded.
     */
    private askWorldSettings(user: SpaceUser): void {
        if (
            this.worldSettingsAsked ||
            !livekitCredentialsFromAdmin() ||
            this.lifecycleManager.getCurrentState().communicationType !== CommunicationType.WEBRTC
        ) {
            return;
        }
        this.worldSettingsAsked = true;
        this.orchestrator.setTransitionLock(this.decideWorldSettings(user));
    }

    /**
     * Holds the transition lock: once the admin answers, takes the transport decision itself, with the settings it got
     * for a LiveKit state, before releasing it. The lock is awaited once, it is not a mutex: the joins waiting on it
     * must wake on a settled space, or each of them would start its own transition.
     */
    private async decideWorldSettings(user: SpaceUser): Promise<void> {
        let credentials: LivekitCredentialsResponse | undefined;
        try {
            credentials = await adminApi.fetchLivekitCredentials(this.space.getSpaceName(), user.playUri);
        } catch (error) {
            console.error(
                `Could not get the LiveKit settings of ${this.space.getSpaceName()}; it is not recorded and uses the default P2P threshold:`,
                error,
            );
            Sentry.captureException(error);
        }
        this.autoRecorder.decide(credentials?.autoRecording ?? false);
        this.world.maxUsersForWebRTC = credentials?.maxUsersForWebrtc ?? undefined;
        if (!this.destroyed) {
            await this.transitionIfNeeded(user, credentials);
        }
    }

    /**
     * Evaluates if a transition is needed and handles it accordingly.
     */
    private async evaluateAndHandleTransition(user: SpaceUser): Promise<void> {
        // Wait for any ongoing transition to complete
        await this.orchestrator.waitForTransitionLock();
        await this.transitionIfNeeded(user);
    }

    private async transitionIfNeeded(user: SpaceUser, livekitCredentials?: LivekitCredentialsResponse): Promise<void> {
        if (!this.shouldTransition()) {
            return;
        }

        const nextStateType = this.nextStateType();
        if (!nextStateType) {
            return;
        }

        // Execute transition with lock
        await this.executeTransition(nextStateType, user, livekitCredentials);
    }

    /**
     * Executes a state transition to the specified type.
     */
    private async executeTransition(
        nextStateType: CommunicationType,
        user: SpaceUser,
        livekitCredentials?: LivekitCredentialsResponse,
    ): Promise<void> {
        // Cancel any existing pending transition
        this.orchestrator.cancelPendingTransition();

        const context: TransitionContext = {
            space: this.space,
            users: this.userRegistry.getUsers(),
            usersToNotify: this.userRegistry.getUsersToNotify(),
            playUri: user.playUri,
            livekitCredentials,
        };

        // Handle different transition types
        if (nextStateType === CommunicationType.LIVEKIT) {
            // Immediate transition to LiveKit
            await this.executeImmediateTransitionWithValidation(nextStateType, context);
        } else if (nextStateType === CommunicationType.WEBRTC) {
            // Delayed transition to WebRTC
            this.scheduleDelayedTransitionWithValidation(nextStateType, context);
        }
    }

    /**
     * Executes an immediate transition with validation.
     */
    private async executeImmediateTransitionWithValidation(
        type: CommunicationType,
        context: TransitionContext,
    ): Promise<void> {
        // Hold the transition lock while the next state is created, so a handler arriving mid-creation
        // (typically the joiner's watch) waits for this transition instead of cancelling it and creating
        // a second LiveKit state. The lock is released as soon as the new state is current and the switch
        // has been dispatched, NOT after init(): a user joining during init() must be notified through
        // the new state right away, before init() sends them their LiveKit invitation.
        let released = false;
        let release!: () => void;
        this.orchestrator.setTransitionLock(
            new Promise<void>((resolve) => {
                release = resolve;
            }),
        );
        const releaseLock = () => {
            if (released) return;
            released = true;
            this.orchestrator.clearTransitionLock();
            release();
        };
        try {
            const nextState = await this.orchestrator.executeImmediateTransition(type, context);

            if (!nextState) {
                return;
            }

            // Final validation before setting state
            if (!this.shouldTransition()) {
                return;
            }

            const expectedNextType = this.nextStateType();
            if (expectedNextType && nextState.communicationType !== expectedNextType) {
                return;
            }

            // transitionTo() swaps the current state and dispatches the switch synchronously, then awaits init().
            const transition = this.lifecycleManager.transitionTo(nextState);
            releaseLock();
            await transition;
        } finally {
            releaseLock();
        }
    }

    /**
     * Schedules a delayed transition with validation.
     */
    private scheduleDelayedTransitionWithValidation(type: CommunicationType, context: TransitionContext): void {
        this.orchestrator.scheduleDelayedTransition(
            type,
            context,
            (nextState) => {
                // Final validation before setting state
                if (!this.shouldTransition()) {
                    return;
                }

                const expectedNextType = this.nextStateType();
                if (!expectedNextType || nextState.communicationType === expectedNextType) {
                    this.lifecycleManager.transitionTo(nextState).catch((error) => {
                        console.error("Error during delayed transition:", error);
                        Sentry.captureException(error);
                    });
                }
            },
            (error) => {
                console.error("Error during scheduled transition:", error);
            },
        );
    }

    /**
     * Cancels pending transition if conditions no longer allow switching.
     */
    private cancelPendingTransitionIfNeeded(): void {
        if (!this.orchestrator.hasPendingTransition()) {
            return;
        }

        if (!this.shouldTransition()) {
            this.orchestrator.cancelPendingTransition();
        }
    }

    /**
     * Whether the policy wants a transition. Always read on the space here and now — a decision taken on anything
     * else is taken on a space that may have moved on while a transition was awaited.
     */
    private shouldTransition(): boolean {
        const users = this.space.getAllUsers();
        return this.policy.shouldTransition(
            this.lifecycleManager.getCurrentState().communicationType as CommunicationType,
            users.length,
            users.filter((user) => user.cpuLimited).length,
        );
    }

    /** What the policy would transition to, on the state of the space right now. */
    private nextStateType(): CommunicationType | null {
        return this.policy.getNextStateType(
            this.lifecycleManager.getCurrentState().communicationType as CommunicationType,
            this.space.getAllUsers().length,
        );
    }

    public handleMeetingConnectionRestartMessage(
        meetingConnectionRestartMessage: MeetingConnectionRestartMessage,
        senderUserId: string,
    ) {
        this.lifecycleManager
            .getCurrentState()
            .handleMeetingConnectionRestartMessage(meetingConnectionRestartMessage, senderUserId);
    }
    public async handleStartRecording(user: SpaceUser): Promise<void> {
        this.cancelPendingTransitionIfNeeded();
        await this._recordingManager.startRecording(user);
    }

    public async handleStopRecording(user: SpaceUser): Promise<void> {
        await this._recordingManager.stopRecording(user);
    }

    public async handleRecorderLeftSpace(spaceUserId: string): Promise<boolean> {
        const stoppedRecorder = await this._recordingManager.stopRecordingIfRecorderMatches(spaceUserId);
        return stoppedRecorder !== null;
    }

    public async handleServerStopRecording(): Promise<boolean> {
        const stoppedRecorder = await this._recordingManager.stopRecordingByServer();
        return stoppedRecorder !== null;
    }

    public async handleLivekitWebhook(request: HandleLivekitWebhookRequest): Promise<void> {
        const currentState = this.lifecycleManager.getCurrentState();
        if (!this.isRecordableState(currentState)) {
            throw new Error("Current state is not recordable");
        }

        const normalizedRequest = await currentState.handleLivekitWebhook(
            request.rawBody,
            request.authorizationHeader || undefined,
            request.spaceName,
            request.recordingSessionId,
        );
        if (normalizedRequest === "ignored") {
            return;
        }

        this.handleNormalizedRecordingWebhook(normalizedRequest);
    }

    public handleNormalizedRecordingWebhook(request: HandleRecordingWebhookRequest): void {
        switch (request.phase) {
            case RecordingWebhookPhase.RECORDING_WEBHOOK_PHASE_STARTED: {
                this._recordingManager.confirmRecordingStartedByWebhook(
                    request.recordingSessionId,
                    request.egressId,
                    request.roomName,
                );
                return;
            }
            case RecordingWebhookPhase.RECORDING_WEBHOOK_PHASE_ENDED: {
                const result = this._recordingManager.finishRecordingByWebhook(
                    request.recordingSessionId,
                    request.egressId,
                    request.roomName,
                );
                if (!result.processed || !result.recorder) {
                    return;
                }

                this.notifyRecordingEnded(request, result.recorder);
                if (this.destroyed) {
                    // The space is gone: nobody left to tell, no state to transition.
                    return;
                }

                if (result.unexpected) {
                    this.space.dispatchPrivateEvent({
                        spaceName: this.space.getSpaceName(),
                        receiverUserId: result.recorder.spaceUserId,
                        senderUserId: result.recorder.spaceUserId,
                        spaceEvent: {
                            event: {
                                $case: "recordingUnexpectedlyStoppedMessage",
                                recordingUnexpectedlyStoppedMessage: {},
                            },
                        },
                    });
                }

                if (!result.hasActiveSessions) {
                    this.scheduleTransitionToWebRTC(result.recorder);
                }
                return;
            }
            case RecordingWebhookPhase.RECORDING_WEBHOOK_PHASE_UNSPECIFIED:
            case RecordingWebhookPhase.UNRECOGNIZED:
                return;
        }
    }

    /**
     * Fire-and-forget: the admin turning this into customer webhooks must
     * never delay or fail the recording flow itself. Only the end of an
     * egress is reported; the admin reads the status to tell a usable
     * recording from a failed one.
     */
    private notifyRecordingEnded(request: HandleRecordingWebhookRequest, recorder: SpaceUser): void {
        const payload: RecordingEventPayload = {
            phase: "ended",
            status: request.status,
            egressId: request.egressId,
            recordingSessionId: request.recordingSessionId,
            playUri: recorder.playUri,
            recorder: { uuid: recorder.uuid, spaceUserId: recorder.spaceUserId },
            startedAt: request.startedAtMs ? new Date(request.startedAtMs).toISOString() : null,
            endedAt: request.endedAtMs ? new Date(request.endedAtMs).toISOString() : null,
            error: request.error || null,
            files: request.fileResults.map((file) => ({
                filename: file.filename,
                sizeBytes: file.sizeBytes,
                durationSeconds: Math.round(file.durationMs / 1_000),
            })),
        };

        this.recordingEventNotifier(payload).catch((error) => {
            console.error(`Failed to notify the admin of a recording end (egress ${request.egressId}):`, error);
            Sentry.captureException(error);
        });
    }

    private scheduleTransitionToWebRTC(user: SpaceUser): void {
        const context: TransitionContext = {
            space: this.space,
            users: this.userRegistry.getUsers(),
            usersToNotify: this.userRegistry.getUsersToNotify(),
            playUri: user.playUri,
        };
        this.scheduleDelayedTransitionWithValidation(CommunicationType.WEBRTC, context);
    }

    public async handleStartTranscription(user: SpaceUser): Promise<void> {
        this.cancelPendingTransitionIfNeeded();
        await this._transcriptionManager.startTranscription(user);
    }

    public async handleStopTranscription(user: SpaceUser): Promise<void> {
        await this._transcriptionManager.stopTranscription(user);
        this.scheduleTransitionToWebRTC(user);
    }

    public async handleTranscriberLeftSpace(spaceUserId: string): Promise<boolean> {
        const transcriber = await this._transcriptionManager.stopTranscriptionIfTranscriberMatches(spaceUserId);
        if (!transcriber) {
            return false;
        }
        this.scheduleTransitionToWebRTC(transcriber);
        return true;
    }

    private isRecordableState(
        state: ICommunicationState<ICommunicationStrategy>,
    ): state is IRecordableState<IRecordableStrategy> {
        return "handleStartRecording" in state && "handleStopRecording" in state && "handleLivekitWebhook" in state;
    }

    /**
     * What this space is a session of, or undefined while its clients have not said.
     *
     * Read when a session opens rather than once: the kind is in the space state, set after the first join. A
     * space that never declares one never opens a session.
     */
    private sessionKind(): SpaceKind | undefined {
        return this.space.getState().kind;
    }

    /**
     * Whether someone takes part in this space, as this manager sees it.
     *
     * Neither registry answers that alone: `users` holds who crossed the filter — in a
     * broadcast, the speakers — and `usersToNotify` holds who is watching. A megaphone
     * listener is only ever in the second; a speaker is in both.
     *
     * Their union is not an approximation of `getAllUsers()`, it is the narrower set we
     * mean. Watching is how a client receives anything at all: the pusher dispatches the
     * user list and every add, update and remove to `_localWatchers` alone — see
     * `SpaceToFrontDispatcher.notifyAll`, "Notification is done only to watchers". A
     * member of a broadcast space who neither speaks nor watches is shown nobody and
     * hears nobody, and counting them would inflate the audience with tabs that received
     * none of it. In an `ALL_USERS` space the question does not arise: the filter admits
     * everyone, so `users` already holds the room.
     */
    private isPresent(spaceUserId: string): boolean {
        return this.userRegistry.hasUser(spaceUserId) || this.userRegistry.hasUserToNotify(spaceUserId);
    }

    /**
     * Turns a change in either registry into the arrival or departure it is — or into
     * nothing, which is the common case: a speaker going on air enters `users` while
     * already watching, and that is not an arrival.
     *
     * Sampling `isPresent` on both sides of the mutation is what makes this work without
     * a third roster: the two registries remember for us.
     */
    private syncPresence(user: SpaceUser, wasPresent: boolean): void {
        const isPresent = this.isPresent(user.spaceUserId);
        if (isPresent === wasPresent) {
            return;
        }
        if (isPresent) {
            this._sessionAnalytics.join(
                { uuid: user.uuid, spaceUserId: user.spaceUserId, roomId: user.playUri, tags: user.tags },
                // In a broadcast only a speaker is active; in a meeting, being there is.
                this.space.filterType === FilterType.ALL_USERS ? true : user.megaphoneState,
            );
        } else {
            this._sessionAnalytics.leave(user.spaceUserId);
        }
    }

    /** A speaker went on or off air. Meetings never call this: present is active there. */
    public handleMemberActiveChanged(spaceUserId: string, active: boolean): void {
        this._sessionAnalytics.setActive(spaceUserId, active);
    }

    /** A member published their microphone (a new publication after a reconnection, too). */
    public handleMicrophoneTrackPublished(spaceUserId: string, message: MicrophoneTrackPublishedMessage): void {
        const user = this.space.getAllUsers().find((candidate) => candidate.spaceUserId === spaceUserId);
        if (user) {
            this.autoRecorder.microphonePublished(user, message);
        }
    }

    /** The space learnt what it is: a session waiting on that may open now. */
    public handleSpaceKindChanged(): void {
        this._sessionAnalytics.kindChanged();
    }

    /**
     * Ends an open session early, for a shutdown about to take the process with it —
     * a session only exists once it has ended. Says whether there was one to end.
     */
    public closeSession(endReason: SessionEndReason): boolean {
        return this._sessionAnalytics.close(endReason);
    }

    public destroy(): void {
        this.destroyed = true;
        this._sessionAnalytics.close();
        this._recordingManager.destroy();
        this._transcriptionManager.destroy();
        for (const recordingSessionId of this._recordingManager.getRecordingSessionIds()) {
            setTimeout(() => recordingsBySession.delete(recordingSessionId), ORPHANED_RECORDING_TTL_MS).unref();
        }
    }
}
