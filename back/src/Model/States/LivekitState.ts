import * as Sentry from "@sentry/node";
import type { HandleRecordingWebhookRequest, SpaceUser } from "@workadventure/messages";
import type { S3Upload } from "livekit-server-sdk";
import { CommunicationType } from "../Types/CommunicationTypes";
import { LivekitCommunicationStrategy } from "../Strategies/LivekitCommunicationStrategy";
import type { ICommunicationSpace } from "../Interfaces/ICommunicationSpace";
import type { LivekitCredentialsResponse } from "../../Services/Repository/LivekitCredentialsResponse";
import { LIVEKIT_API_KEY, LIVEKIT_API_SECRET, LIVEKIT_HOST, PLAY_URL } from "../../Enum/EnvironmentVariable";
import { LiveKitService, type RecordingStartInfo } from "../Services/LivekitService";
import type {
    EgressFile,
    IAutoRecordableState,
    IRecordableState,
    ITranscribableState,
} from "../Interfaces/ICommunicationState";
import type { IRecordableStrategy, ITranscribableStrategy } from "../Interfaces/ICommunicationStrategy";
import { CommunicationState } from "./AbstractCommunicationState";

export class LivekitState
    extends CommunicationState<LivekitCommunicationStrategy>
    implements IRecordableState<IRecordableStrategy>, IAutoRecordableState, ITranscribableState<ITranscribableStrategy>
{
    protected _communicationType: CommunicationType = CommunicationType.LIVEKIT;
    protected _nextCommunicationType: CommunicationType = CommunicationType.WEBRTC;
    constructor(
        protected readonly _space: ICommunicationSpace,
        protected readonly _livekitServerCredentials: LivekitCredentialsResponse = {
            livekitApiKey: LIVEKIT_API_KEY ?? "",
            livekitApiSecret: LIVEKIT_API_SECRET ?? "",
            livekitHost: LIVEKIT_HOST ?? "",
        },
        users: ReadonlyMap<string, SpaceUser>,
        usersToNotify: ReadonlyMap<string, SpaceUser>,
    ) {
        super(
            _space,
            new LivekitCommunicationStrategy(
                _space,
                new LiveKitService(
                    _livekitServerCredentials.livekitHost,
                    _livekitServerCredentials.livekitApiKey,
                    _livekitServerCredentials.livekitApiSecret,
                    _livekitServerCredentials.livekitHost.replace("http", "ws"),
                    PLAY_URL,
                ),
            ),
            users,
            usersToNotify,
        );
    }
    async handleUserDeleted(user: SpaceUser): Promise<void> {
        try {
            await super.handleUserDeleted(user);
        } catch (e) {
            console.error(`Error deleting user ${user.spaceUserId} from Livekit:`, e);
            Sentry.captureException(e);
        }
    }

    async handleUserToNotifyDeleted(user: SpaceUser): Promise<void> {
        try {
            await super.handleUserToNotifyDeleted(user);
        } catch (e) {
            console.error(`Error deleting user ${user.spaceUserId} from Livekit:`, e);
            Sentry.captureException(e);
        }
    }

    async handleStartRecording(user: SpaceUser, recordingSessionId: string): Promise<RecordingStartInfo> {
        return await this._currentStrategy.startRecording(user, recordingSessionId).catch((error) => {
            console.error("Error starting recording:", error);
            throw new Error("Failed to start recording");
        });
    }

    async handleStopRecording(egressId?: string): Promise<void> {
        await this._currentStrategy.stopRecording(egressId);
    }

    startTrackEgress(spaceUserId: string, trackSid: string, filepath: string, s3: S3Upload): Promise<string> {
        return this._currentStrategy.startTrackEgress(spaceUserId, trackSid, filepath, s3);
    }

    stopEgress(egressId: string): Promise<void> {
        return this._currentStrategy.stopEgress(egressId);
    }

    getEgressFile(egressId: string): Promise<EgressFile | undefined> {
        return this._currentStrategy.getEgressFile(egressId);
    }

    async handleLivekitWebhook(
        rawBody: Buffer | Uint8Array,
        authorizationHeader: string | undefined,
        spaceName: string,
        recordingSessionId: string,
    ): Promise<HandleRecordingWebhookRequest | "ignored"> {
        return this._currentStrategy.handleLivekitWebhook(rawBody, authorizationHeader, spaceName, recordingSessionId);
    }

    async handleStartTranscription(): Promise<void> {
        await this._currentStrategy.startTranscription();
    }

    async handleStopTranscription(): Promise<void> {
        await this._currentStrategy.stopTranscription();
    }
}
