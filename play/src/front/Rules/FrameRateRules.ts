import { derived } from "svelte/store";
import { isInActiveConversationStore } from "../Stores/StreamableCollectionStore";
import { inExternalServiceStore } from "../Stores/MyMediaStore";
import { fullScreenCowebsite } from "../Stores/CoWebsiteStore";
import { highlightedEmbedScreen } from "../Stores/HighlightedEmbedScreenStore";
import { highlightFullScreen } from "../Stores/ActionsCamStore";
import { DEFAULT_STEPS_PER_SECOND } from "../Phaser/Game/FrameLimiter";

export { DEFAULT_STEPS_PER_SECOND };
/**
 * In a meeting the encoding and decoding of the videos already take a large share of the CPU and GPU, and the videos
 * take the attention and part of the screen: the map can run at half the rate. Walking keeps its speed.
 */
export const MEETING_STEPS_PER_SECOND = 30;
/**
 * Nothing of the map is on screen: the game still steps a few times per second, so that positions, areas and
 * proximity bubbles stay current, and the map is up to date as soon as it is shown again.
 */
export const HIDDEN_MAP_STEPS_PER_SECOND = 5;

export function maxStepsPerSecond({ inMeeting, mapHidden }: { inMeeting: boolean; mapHidden: boolean }): number {
    if (mapHidden) {
        return HIDDEN_MAP_STEPS_PER_SECOND;
    }
    return inMeeting ? MEETING_STEPS_PER_SECOND : DEFAULT_STEPS_PER_SECOND;
}

const maxStepsPerSecondStore = derived(
    [
        isInActiveConversationStore,
        inExternalServiceStore,
        fullScreenCowebsite,
        highlightedEmbedScreen,
        highlightFullScreen,
    ],
    ([$conversation, $externalService, $fullScreenCowebsite, $highlightedEmbedScreen, $highlightFullScreen]) =>
        maxStepsPerSecond({
            inMeeting: $conversation || $externalService,
            mapHidden: $fullScreenCowebsite || (Boolean($highlightedEmbedScreen) && $highlightFullScreen),
        }),
);

/**
 * Keeps the game's step rate in line with what is on screen: 60 per second, 30 in a meeting, 5 when a co-website or a
 * video covers the whole map.
 */
export function startFrameRateRules(game: { setMaxStepsPerSecond(rate: number): void }): () => void {
    let current: number | undefined;
    return maxStepsPerSecondStore.subscribe((rate) => {
        if (rate !== current) {
            current = rate;
            game.setMaxStepsPerSecond(rate);
        }
    });
}
