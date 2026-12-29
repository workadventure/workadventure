import { randomUUID } from "crypto";
import type { SpaceUser } from "@workadventure/messages";
import { Deferred } from "@workadventure/shared-utils";
import * as Sentry from "@sentry/node";
import type { ICommunicationSpace } from "./Interfaces/ICommunicationSpace";
import type { ICommunicationState, IRecordableState } from "./Interfaces/ICommunicationState";
import type { ITransitionOrchestrator } from "./Interfaces/ITransitionOrchestrator";
import { CommunicationType } from "./Types/CommunicationTypes";
import type { IUserRegistry } from "./Interfaces/IUserRegistry";
import type { IStateLifecycleManager } from "./Interfaces/IStateLifecycleManager";
import type { IRecordableStrategy } from "./Interfaces/ICommunicationStrategy";
import { getLivekitRoomName } from "./Services/LivekitService";

export type RecordingStatus = "idle" | "starting" | "recording" | "stopping";

interface RecordingSession {
    createdAt: number;
    egressId?: string;
    expectedRoomName: string;
    recorder: SpaceUser;
    recordingSessionId: string;
    pendingStart: Deferred<void> | null;
    status: Exclude<RecordingStatus, "idle">;
    queuedStop?: Deferred<SpaceUser | null>;
    stopPromise: Promise<SpaceUser | null> | null;
}

export interface ManagedRecordingState {
    isRecording: boolean;
    recorder: string | null;
    status: RecordingStatus;
}

export interface IRecordingManager {
    getRecordingState(): ManagedRecordingState;
    startRecording(user: SpaceUser): Promise<void>;
    stopRecording(user: SpaceUser): Promise<SpaceUser | null>;
    stopRecordingByServer(): Promise<SpaceUser | null>;
    stopRecordingIfRecorderMatches(spaceUserId: string): Promise<SpaceUser | null>;
    confirmRecordingStartedByWebhook(recordingSessionId: string, egressId: string, roomName: string): boolean;
    finishRecordingByWebhook(
        recordingSessionId: string,
        egressId: string,
        roomName: string,
        egressStatus?: string,
    ): { processed: boolean; recorder: SpaceUser | null; unexpected: boolean; hasActiveSessions: boolean };
    /** The sessions still waiting for LiveKit to report the end of their egress. */
    getRecordingSessionIds(): string[];
    /** Called when a session starts waiting for its egress, before LiveKit is even asked to start it. */
    onSessionAdded?: (recordingSessionId: string) => void;
    /** Called when a session no longer waits for its egress. */
    onSessionRemoved?: (recordingSessionId: string) => void;
    onUnexpectedStop?: (recorder: SpaceUser) => void;
    handleAddUser(user: SpaceUser): void;
    isRecording: boolean;
    destroy(): void;
}

export class RecordingManager implements IRecordingManager {
    private readonly sessions = new Map<string, RecordingSession>();
    private readonly sessionIdsByEgressId = new Map<string, string>();
    private primarySessionId: string | undefined;
    public onSessionAdded?: (recordingSessionId: string) => void;
    public onSessionRemoved?: (recordingSessionId: string) => void;
    public onUnexpectedStop?: (recorder: SpaceUser) => void;

    constructor(
        private readonly _space: ICommunicationSpace,
        private readonly _transitionOrchestrator: ITransitionOrchestrator,
        private readonly _userRegistry: IUserRegistry,
        private readonly _lifecycleManager: IStateLifecycleManager,
    ) {}

    public async startRecording(user: SpaceUser): Promise<void> {
        const primarySession = this.getPrimarySession();

        if (!primarySession) {
            const session = this.createSession(user);
            return this.runStart(session);
        }

        if (primarySession.recorder.spaceUserId !== user.spaceUserId) {
            switch (primarySession.status) {
                case "starting":
                    throw new Error("Recording is already starting");
                case "recording":
                    throw new Error("Recording already started");
                case "stopping":
                    throw new Error("Recording is already stopping");
            }
        }

        switch (primarySession.status) {
            case "starting":
                if (primarySession.pendingStart) {
                    return primarySession.pendingStart.promise;
                }
                throw new Error("Recording is already starting");
            case "recording":
                return;
            case "stopping":
                if (primarySession.stopPromise) {
                    await primarySession.stopPromise;
                    return;
                }
                throw new Error("Recording is already stopping");
        }
    }

    public async stopRecording(user: SpaceUser): Promise<SpaceUser | null> {
        const primarySession = this.getPrimarySession();
        if (!primarySession) {
            console.warn("No recording is currently active.");
            return null;
        }

        if (primarySession.recorder.spaceUserId !== user.spaceUserId) {
            throw new Error("User is not the one recording");
        }

        return this.stopSession(primarySession);
    }

    public async stopRecordingByServer(): Promise<SpaceUser | null> {
        const primarySession = this.getPrimarySession();
        if (!primarySession) {
            return null;
        }

        return this.stopSession(primarySession);
    }

    public async stopRecordingIfRecorderMatches(spaceUserId: string): Promise<SpaceUser | null> {
        const primarySession = this.getPrimarySession();
        if (!primarySession || primarySession.recorder.spaceUserId !== spaceUserId) {
            return null;
        }

        return this.stopSession(primarySession);
    }

    public handleAddUser(_user: SpaceUser): void {
        // Intentionally empty. Kept for symmetry with deletion hooks.
    }

    public getRecordingSessionIds(): string[] {
        return Array.from(this.sessions.keys());
    }

    public getRecordingState(): ManagedRecordingState {
        return this.buildStateSnapshot();
    }

    public get isRecording(): boolean {
        return this.sessions.size > 0;
    }

    public destroy(): void {
        const sessions = Array.from(this.sessions.values());
        for (const session of sessions) {
            this.stopSession(session).catch((error) => {
                console.error(error);
                Sentry.captureException(error);
            });
        }
    }

    public confirmRecordingStartedByWebhook(recordingSessionId: string, egressId: string, roomName: string): boolean {
        const session = this.sessions.get(recordingSessionId);
        if (!session) {
            return false;
        }

        if (!this.matchesSessionWebhook(session, egressId, roomName)) {
            return false;
        }

        if (session.status === "recording") {
            return true;
        }

        if (session.status === "stopping") {
            return true;
        }

        session.status = "recording";
        this.publishState();

        const pendingStart = session.pendingStart;
        session.pendingStart = null;
        pendingStart?.resolve();
        if (session.queuedStop) {
            const stop = this.runStop(session);
            if (pendingStart) {
                session.queuedStop.resolve(stop);
            } else {
                // The start RPC already acknowledged the queued request.
                stop.catch((error) => {
                    console.error("Error stopping recording after LiveKit start confirmation:", error);
                    Sentry.captureException(error);
                });
            }
            session.queuedStop = undefined;
        }

        return true;
    }

    public finishRecordingByWebhook(
        recordingSessionId: string,
        egressId: string,
        roomName: string,
        egressStatus?: string,
    ): { processed: boolean; recorder: SpaceUser | null; unexpected: boolean; hasActiveSessions: boolean } {
        const session = this.sessions.get(recordingSessionId);
        if (!session) {
            return { processed: false, recorder: null, unexpected: false, hasActiveSessions: this.sessions.size > 0 };
        }

        if (!this.matchesSessionWebhook(session, egressId, roomName)) {
            return {
                processed: false,
                recorder: session.recorder,
                unexpected: false,
                hasActiveSessions: this.sessions.size > 0,
            };
        }

        const failed = egressStatus === "EGRESS_ABORTED" || egressStatus === "EGRESS_FAILED";
        const stopRequested = session.status === "stopping" || (session.status === "starting" && session.queuedStop);
        const unexpected = failed || !stopRequested;
        const recorder = session.recorder;
        this.deleteSession(recordingSessionId);
        // The recorder interprets idle after stopping as a successful save unless warned first.
        if (failed) {
            this.warnRecorder(recorder);
        }
        this.publishState();
        if (!failed && unexpected) {
            this.warnRecorder(recorder);
        }

        return {
            processed: true,
            recorder,
            unexpected,
            hasActiveSessions: this.sessions.size > 0,
        };
    }

    private warnRecorder(recorder: SpaceUser): void {
        try {
            this.onUnexpectedStop?.(recorder);
        } catch (error) {
            // A disconnected watcher must not prevent state publication or the admin notification.
            Sentry.captureException(error);
        }
    }

    private createSession(recorder: SpaceUser): RecordingSession {
        const session: RecordingSession = {
            createdAt: Date.now(),
            expectedRoomName: getLivekitRoomName(this._space.getSpaceName()),
            recorder,
            recordingSessionId: randomUUID(),
            pendingStart: null,
            status: "starting",
            stopPromise: null,
        };

        this.sessions.set(session.recordingSessionId, session);
        this.primarySessionId = session.recordingSessionId;
        this.onSessionAdded?.(session.recordingSessionId);
        return session;
    }

    private getPrimarySession(): RecordingSession | undefined {
        if (this.primarySessionId) {
            const primarySession = this.sessions.get(this.primarySessionId);
            if (primarySession) {
                return primarySession;
            }
        }

        const fallbackSession = Array.from(this.sessions.values()).sort(
            (left, right) => right.createdAt - left.createdAt,
        )[0];
        this.primarySessionId = fallbackSession?.recordingSessionId;
        return fallbackSession;
    }

    private deleteSession(recordingSessionId: string): void {
        const session = this.sessions.get(recordingSessionId);
        if (session?.egressId) {
            this.sessionIdsByEgressId.delete(session.egressId);
        }

        this.sessions.delete(recordingSessionId);
        this.onSessionRemoved?.(recordingSessionId);
        if (this.primarySessionId === recordingSessionId) {
            this.primarySessionId = undefined;
        }
        this.getPrimarySession();
    }

    private runStart(session: RecordingSession): Promise<void> {
        const start = new Deferred<void>();
        session.pendingStart = start;
        this.performStart(session).then(
            () => {
                if (session.pendingStart) {
                    session.pendingStart = null;
                    start.resolve();
                    session.queuedStop?.resolve(session.recorder);
                }
            },
            (error) => {
                session.pendingStart = null;
                start.reject(error);
                session.queuedStop?.reject(error);
            },
        );
        return start.promise;
    }

    private async performStart(session: RecordingSession): Promise<void> {
        session.status = "starting";
        session.egressId = undefined;
        session.expectedRoomName = getLivekitRoomName(this._space.getSpaceName());
        this.publishState();

        try {
            const currentState = this._lifecycleManager.getCurrentState();

            if (this.isRecordableState(currentState)) {
                const recordingStartInfo = await currentState.handleStartRecording(
                    session.recorder,
                    session.recordingSessionId,
                );
                this.reconcileStartResult(
                    session.recordingSessionId,
                    recordingStartInfo.egressId,
                    recordingStartInfo.roomName,
                );
            } else {
                await this.switchToLivekitAndRecord(session);
            }
        } catch (error) {
            // A start webhook can confirm the recording before the RPC times out.
            if (session.status !== "starting") {
                return;
            }
            if (this.sessions.has(session.recordingSessionId)) {
                this.deleteSession(session.recordingSessionId);
                this.publishState();
            }
            throw error;
        }
    }

    private async stopSession(session: RecordingSession): Promise<SpaceUser | null> {
        switch (session.status) {
            case "starting":
                return this.requestStopAfterStart(session);
            case "recording":
                return this.runStop(session);
            case "stopping":
                return session.stopPromise ? await session.stopPromise : null;
        }
    }

    private async requestStopAfterStart(session: RecordingSession): Promise<SpaceUser | null> {
        session.queuedStop ??= new Deferred<SpaceUser | null>();
        if (!session.pendingStart) {
            session.queuedStop.resolve(session.recorder);
        }
        return session.queuedStop.promise;
    }

    private async runStop(session: RecordingSession): Promise<SpaceUser | null> {
        if (session.stopPromise) {
            return session.stopPromise;
        }

        const promise = this.performStop(session);
        session.stopPromise = promise;

        try {
            return await promise;
        } finally {
            if (session.stopPromise === promise) {
                session.stopPromise = null;
            }
        }
    }

    private async performStop(session: RecordingSession): Promise<SpaceUser | null> {
        session.status = "stopping";
        this.publishState();

        try {
            const currentState = this._lifecycleManager.getCurrentState();

            if (!this.isRecordableState(currentState)) {
                throw new Error("Current state is not recordable");
            }

            await currentState.handleStopRecording(session.egressId);
            return session.recorder;
        } catch (error) {
            if (!this.sessions.has(session.recordingSessionId)) {
                return session.recorder;
            }
            session.status = session.egressId ? "recording" : "starting";
            this.publishState();
            throw error;
        }
    }

    private async switchToLivekitAndRecord(session: RecordingSession): Promise<void> {
        const recordableState = await this._transitionOrchestrator.executeImmediateTransition(
            CommunicationType.LIVEKIT,
            {
                space: this._space,
                users: this._userRegistry.getUsers(),
                usersToNotify: this._userRegistry.getUsersToNotify(),
                playUri: session.recorder.playUri,
            },
        );

        if (!recordableState || !this.isRecordableState(recordableState)) {
            throw new Error("Failed to switch to Livekit");
        }

        await this._lifecycleManager.transitionTo(recordableState);
        const recordingStartInfo = await recordableState.handleStartRecording(
            session.recorder,
            session.recordingSessionId,
        );
        this.reconcileStartResult(session.recordingSessionId, recordingStartInfo.egressId, recordingStartInfo.roomName);
    }

    private reconcileStartResult(recordingSessionId: string, egressId: string, roomName: string): void {
        const session = this.sessions.get(recordingSessionId);
        if (!session) {
            return;
        }

        if (roomName !== session.expectedRoomName) {
            return;
        }

        if (!session.egressId) {
            this.assignEgressId(session, egressId);
            return;
        }
    }

    private publishState(): void {
        const snapshot = this.buildStateSnapshot();
        this._space.updateState((state) => {
            state.recording = {
                recorder: snapshot.recorder,
                recording: snapshot.status === "recording" || snapshot.status === "stopping",
                status: snapshot.status,
            };
        });
    }

    private buildStateSnapshot(): ManagedRecordingState {
        const primarySession = this.getPrimarySession();
        if (!primarySession) {
            return {
                isRecording: false,
                recorder: null,
                status: "idle",
            };
        }

        return {
            isRecording: true,
            recorder: primarySession.recorder.spaceUserId,
            status: primarySession.status,
        };
    }

    private matchesSessionWebhook(session: RecordingSession, egressId: string, roomName: string): boolean {
        if (roomName !== session.expectedRoomName) {
            return false;
        }

        if (getLivekitRoomName(this._space.getSpaceName()) !== roomName) {
            return false;
        }

        if (!session.egressId) {
            return this.assignEgressId(session, egressId);
        }

        if (session.egressId !== egressId) {
            return false;
        }

        return true;
    }

    private assignEgressId(session: RecordingSession, egressId: string): boolean {
        const existingSessionId = this.sessionIdsByEgressId.get(egressId);
        if (existingSessionId && existingSessionId !== session.recordingSessionId) {
            return false;
        }

        if (session.egressId && session.egressId !== egressId) {
            this.sessionIdsByEgressId.delete(session.egressId);
        }

        session.egressId = egressId;
        this.sessionIdsByEgressId.set(egressId, session.recordingSessionId);
        return true;
    }

    private isRecordableState(
        state: ICommunicationState<IRecordableStrategy>,
    ): state is IRecordableState<IRecordableStrategy> {
        return "handleStartRecording" in state && "handleStopRecording" in state;
    }
}
