import type {
    HandleLivekitWebhookRequest,
    MeetingConnectionRestartMessage,
    MicrophoneTrackPublishedMessage,
    SpaceUser,
} from "@workadventure/messages";
import type { ManagedRecordingState } from "../RecordingManager";
import type { SessionEndReason } from "../SessionAnalytics";

export interface ICommunicationManager {
    getRecordingState(): ManagedRecordingState;
    handleUserAdded(user: SpaceUser): Promise<void>;
    handleUserDeleted(user: SpaceUser): Promise<void>;
    handleUserUpdated(user: SpaceUser, updateMask?: string[]): Promise<void>;
    handleStartRecording(user: SpaceUser): Promise<void>;
    handleStopRecording(user: SpaceUser): Promise<void>;
    handleRecorderLeftSpace(spaceUserId: string): Promise<boolean>;
    handleServerStopRecording(): Promise<boolean>;
    handleLivekitWebhook(request: HandleLivekitWebhookRequest): Promise<void>;
    handleStartTranscription(user: SpaceUser): Promise<void>;
    handleStopTranscription(user: SpaceUser): Promise<void>;
    handleTranscriberLeftSpace(spaceUserId: string): Promise<boolean>;
    handleUserToNotifyAdded(user: SpaceUser): Promise<void>;
    handleUserToNotifyDeleted(user: SpaceUser): Promise<void>;
    handleMemberActiveChanged(spaceUserId: string, active: boolean): void;
    handleSpaceKindChanged(): void;
    handleMicrophoneTrackPublished(spaceUserId: string, message: MicrophoneTrackPublishedMessage): void;
    closeSession(endReason: SessionEndReason): boolean;
    handleMeetingConnectionRestartMessage(
        meetingConnectionRestartMessage: MeetingConnectionRestartMessage,
        senderUserId: string,
    ): void;
    destroy(): void;
}
