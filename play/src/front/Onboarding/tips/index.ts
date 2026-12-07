import type { BuiltinOnboardingItem } from "../onboardingRules";
import {
    annotateTip,
    backgroundTip,
    followTip,
    inviteTip,
    lockBubbleTip,
    pictureInPictureTip,
    raiseHandTip,
    recordingTip,
    screenShareTip,
} from "./conversation";
import {
    addTip,
    createRoomTip,
    directMessageTip,
    invitationTip,
    inviteMembersTip,
    muteTip,
    phoneTip,
    wokaMessageTip,
} from "./chat";
import {
    areaToolTip,
    deskTip,
    exitTip,
    fileTip,
    focusableTip,
    furnitureTip,
    linkTip,
    meetingRoomTip,
    podiumTip,
    rightsTip,
    searchableTip,
    selectObjectTip,
    silentTip,
    soundTip,
    startTip,
    tooltipTip,
    uploadTip,
} from "./mapEditor";
import { explorerSearchTip, inviteToJoinTip, shareLinkTip, talkToTip, walkToDeskTip } from "./navigation";
import { companionTip, emotesTip, sayThinkTip, statusTip, wokaTip } from "./presence";

/**
 * Every built-in tip, in priority order: when two can start, the first one does. A new tip goes where its priority
 * puts it, not at the end by default. One file per group (`OnboardingTipGroup`), named after it.
 */
export const tips: BuiltinOnboardingItem[] = [
    furnitureTip,
    // In the map editor: the object list and the area tool, then the options of an object or an area, the most used
    // ones first.
    selectObjectTip,
    uploadTip,
    areaToolTip,
    linkTip,
    meetingRoomTip,
    deskTip,
    searchableTip,
    silentTip,
    fileTip,
    startTip,
    soundTip,
    exitTip,
    tooltipTip,
    focusableTip,
    podiumTip,
    rightsTip,
    // They start when the user opens the user list.
    talkToTip,
    inviteToJoinTip,
    // In the chat: the rarest occasion first.
    invitationTip,
    muteTip,
    inviteMembersTip,
    addTip,
    directMessageTip,
    wokaMessageTip,
    createRoomTip,
    phoneTip,
    statusTip,
    emotesTip,
    sayThinkTip,
    companionTip,
    wokaTip,
    walkToDeskTip,
    shareLinkTip,
    explorerSearchTip,
    // In a conversation: the rarest occasion first.
    annotateTip,
    recordingTip,
    raiseHandTip,
    lockBubbleTip,
    pictureInPictureTip,
    backgroundTip,
    inviteTip,
    followTip,
    screenShareTip,
];
