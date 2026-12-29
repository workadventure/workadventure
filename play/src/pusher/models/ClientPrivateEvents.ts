import type { PrivateSpaceEvent } from "@workadventure/messages";

/**
 * Whether a user may send this private event to another user of a space. The others tell a browser which transport to
 * use or who is in the space: only the back sends them. The switch is exhaustive, so a new event needs a decision here.
 */
export function isClientPrivateEvent(event: NonNullable<PrivateSpaceEvent["event"]>): boolean {
    switch (event.$case) {
        // The back checks the moderation rights of these three (back/src/Model/ModerationRights.ts).
        case "muteAudio":
        case "muteVideo":
        case "kickOffUser":
        case "webRtcSignal":
        case "webRtcScreenSharingSignal":
        case "blockUserMessage":
        case "unblockUserMessage":
        case "proximityFileTransferOffer":
        case "proximityFileTransferSignal":
        case "proximityFileTransferDecline":
            return true;
        case "webRtcStartMessage":
        case "webRtcDisconnectMessage":
        case "communicationStrategyMessage":
        case "switchMessage":
        case "finalizeSwitchMessage":
        case "livekitInvitationMessage":
        case "livekitDisconnectMessage":
        case "addSpaceUserMessage":
        case "updateSpaceUserMessage":
        case "removeSpaceUserMessage":
        case "meetingConnectionRestartMessage":
        case "recordingUnexpectedlyStoppedMessage":
            return false;
        default: {
            const _exhaustiveCheck: never = event;
            return false;
        }
    }
}
