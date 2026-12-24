import type { SpaceUser } from "@workadventure/messages";
import * as Sentry from "@sentry/node";
import type { ICommunicationSpace } from "./Interfaces/ICommunicationSpace";
import type { ICommunicationState, ITranscribableState } from "./Interfaces/ICommunicationState";
import type { ITranscribableStrategy } from "./Interfaces/ICommunicationStrategy";
import type { IStateLifecycleManager } from "./Interfaces/IStateLifecycleManager";
import type { ITransitionOrchestrator } from "./Interfaces/ITransitionOrchestrator";
import type { IUserRegistry } from "./Interfaces/IUserRegistry";
import { CommunicationType } from "./Types/CommunicationTypes";

export interface ITranscriptionManager {
    startTranscription(user: SpaceUser): Promise<void>;
    stopTranscription(user: SpaceUser): Promise<void>;
    /** Stops the transcription if that user started it. Returns that user, or null if nothing was stopped. */
    stopTranscriptionIfTranscriberMatches(spaceUserId: string): Promise<SpaceUser | null>;
    isTranscribing: boolean;
    destroy(): void;
}

/**
 * Runs one transcription per space, owned by the user who started it: the LiveKit agent is dispatched to the
 * space's room (switching a P2P space to LiveKit first) and the space state says who transcribes.
 */
export class TranscriptionManager implements ITranscriptionManager {
    private transcriber: SpaceUser | undefined;

    constructor(
        private readonly _space: ICommunicationSpace,
        private readonly _transitionOrchestrator: ITransitionOrchestrator,
        private readonly _userRegistry: IUserRegistry,
        private readonly _lifecycleManager: IStateLifecycleManager,
    ) {}

    public get isTranscribing(): boolean {
        return this.transcriber !== undefined;
    }

    public async startTranscription(user: SpaceUser): Promise<void> {
        if (this.transcriber) {
            throw new Error("Transcription already started");
        }
        // Set before the (slow) switch to LiveKit, so that the policy does not switch the space back meanwhile.
        this.transcriber = user;

        try {
            const state = await this.getTranscribableState(user);
            await state.handleStartTranscription();
        } catch (error) {
            this.transcriber = undefined;
            throw error;
        }
        this.publishState();
    }

    public async stopTranscription(user: SpaceUser): Promise<void> {
        if (!this.transcriber) {
            return;
        }
        if (this.transcriber.spaceUserId !== user.spaceUserId) {
            throw new Error("User is not the one transcribing");
        }
        await this.stop();
    }

    public async stopTranscriptionIfTranscriberMatches(spaceUserId: string): Promise<SpaceUser | null> {
        const transcriber = this.transcriber;
        if (!transcriber || transcriber.spaceUserId !== spaceUserId) {
            return null;
        }
        await this.stop();
        return transcriber;
    }

    public destroy(): void {
        if (!this.transcriber) {
            return;
        }
        this.stop().catch((error) => {
            console.error("Error while stopping the transcription of a destroyed space", error);
            Sentry.captureException(error);
        });
    }

    private async stop(): Promise<void> {
        this.transcriber = undefined;
        this.publishState();
        const currentState = this._lifecycleManager.getCurrentState();
        if (this.isTranscribableState(currentState)) {
            await currentState.handleStopTranscription();
        }
    }

    private async getTranscribableState(user: SpaceUser): Promise<ITranscribableState<ITranscribableStrategy>> {
        const currentState = this._lifecycleManager.getCurrentState();
        if (this.isTranscribableState(currentState)) {
            return currentState;
        }

        const livekitState = await this._transitionOrchestrator.executeImmediateTransition(CommunicationType.LIVEKIT, {
            space: this._space,
            users: this._userRegistry.getUsers(),
            usersToNotify: this._userRegistry.getUsersToNotify(),
            playUri: user.playUri,
        });
        if (!livekitState || !this.isTranscribableState(livekitState)) {
            throw new Error("Failed to switch to Livekit");
        }
        await this._lifecycleManager.transitionTo(livekitState);
        return livekitState;
    }

    private publishState(): void {
        const transcriber = this.transcriber?.spaceUserId ?? null;
        this._space.updateState((state) => {
            state.transcription = { transcriber };
        });
    }

    private isTranscribableState(
        state: ICommunicationState<ITranscribableStrategy>,
    ): state is ITranscribableState<ITranscribableStrategy> {
        return "handleStartTranscription" in state && "handleStopTranscription" in state;
    }
}
