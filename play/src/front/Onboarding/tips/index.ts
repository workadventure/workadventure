import type { BuiltinOnboardingItem } from "../onboardingRules";
import {
    annotateTip,
    backgroundTip,
    desktopAnnotateTip,
    followTip,
    inviteTip,
    lockBubbleTip,
    pictureInPictureTip,
    raiseHandTip,
    recordingTip,
    resizeTip,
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
import { announcementTip, goLiveTip, megaphoneSetupTip, recordingSettingsTip } from "./worldAdmin";
import { awayModeTip, blockAmbientTip, desktopTip, notificationsTip } from "./app";

/**
 * Every built-in tip, in priority order: when two can start, the first one does. A new tip goes where its priority
 * puts it, not at the end by default. One file per group (`OnboardingTipGroup`), named after it.
 */
export const tips: BuiltinOnboardingItem[] = [
    // The most useful tip for whoever works in WorkAdventure every day.
    desktopTip,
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
    // Configure my room: the megaphone first, which the Go live tip needs.
    megaphoneSetupTip,
    recordingSettingsTip,
    // At the moment they help: back from another window, or on a map that plays music.
    awayModeTip,
    notificationsTip,
    blockAmbientTip,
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
    // From the Tools menu, for world admins and those who can use the megaphone.
    announcementTip,
    goLiveTip,
    statusTip,
    emotesTip,
    sayThinkTip,
    companionTip,
    wokaTip,
    walkToDeskTip,
    shareLinkTip,
    explorerSearchTip,
    // In a conversation: the rarest occasion first. On the desktop app's bar first: while sharing, the app's own
    // window is behind the shared screen.
    desktopAnnotateTip,
    annotateTip,
    recordingTip,
    raiseHandTip,
    lockBubbleTip,
    resizeTip,
    pictureInPictureTip,
    backgroundTip,
    inviteTip,
    followTip,
    screenShareTip,
];
