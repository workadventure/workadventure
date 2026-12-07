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
import { furnitureTip } from "./mapEditor";
import { companionTip, emotesTip, sayThinkTip, statusTip, wokaTip } from "./presence";

/**
 * Every built-in tip, in priority order: when two can start, the first one does. A new tip goes where its priority
 * puts it, not at the end by default. One file per group (`OnboardingTipGroup`), named after it.
 */
export const tips: BuiltinOnboardingItem[] = [
    furnitureTip,
    statusTip,
    emotesTip,
    sayThinkTip,
    companionTip,
    wokaTip,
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
