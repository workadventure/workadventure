<script lang="ts">
    import { derived, get } from "svelte/store";
    import ActionBarButton from "../ActionBarButton.svelte";
    import SubtitleIcon from "../../Icons/SubtitleIcon.svelte";
    import { analyticsClient } from "../../../Administration/AnalyticsClient";
    import { localUserStore } from "../../../Connection/LocalUserStore";
    import { gameManager } from "../../../Phaser/Game/GameManager";
    import type { SpaceInterface } from "../../../Space/SpaceInterface";
    import { IconAlertTriangle } from "@wa-icons";

    const transcription = gameManager.currentStartedRoom.transcription;
    const spaces = gameManager.getCurrentGameScene().spaceRegistry.spacesEligibleForTranscription;

    // ponytail: no space picker, the click acts on the first space it can; add one (like the recording menu's)
    // if users often sit in several transcribable spaces at once.
    interface TranscriptionTarget {
        // The space this user transcribes, if any
        own: SpaceInterface | undefined;
        // The first space nobody transcribes, if any
        free: SpaceInterface | undefined;
        isTranscribing: boolean;
    }

    const target = derived<typeof spaces, TranscriptionTarget>(spaces, (list, set) => {
        if (list.length === 0) {
            set({ own: undefined, free: undefined, isTranscribing: false });
            return () => {};
        }
        return derived(
            list.map((space) => space.state.observe("transcription")),
            (states): TranscriptionTarget => ({
                own: list.find((space, index) => states[index].transcriber === space.mySpaceUserId),
                free: list.find((_, index) => states[index].transcriber === null),
                isTranscribing: states.some((state) => state.transcriber !== null),
            }),
        ).subscribe(set);
    });

    let pending = $state(false);

    let buttonState = $derived.by((): "disabled" | "normal" | "active" => {
        if (pending || !localUserStore.isLogged()) return "disabled";
        if ($target.own) return "active";
        if ($target.free && transcription?.buttonState === "enabled") return "normal";
        return "disabled";
    });

    async function toggleTranscription(): Promise<void> {
        if (buttonState === "disabled") {
            return;
        }
        const { own, free } = get(target);
        pending = true;
        try {
            if (own) {
                await own.state.stopTranscription();
                analyticsClient.transcriptionStop();
            } else if (free) {
                await free.state.startTranscription();
                analyticsClient.transcriptionStart();
            }
        } catch (error) {
            console.error("Failed to toggle the subtitles", error);
        } finally {
            pending = false;
        }
    }
</script>

<ActionBarButton
    onclick={() => {
        toggleTranscription().catch((error) => console.error(error));
    }}
    classList="group/btn-transcription"
    tooltipTitle={$target.own ? "Stop subtitles" : $target.isTranscribing ? "Subtitles are active" : "Start subtitles"}
    state={buttonState}
    dataTestId="transcriptionButton-{$target.isTranscribing ? 'stop' : 'start'}"
    media="./static/Videos/Record.mp4"
    tooltipDelay={0}
>
    {#if pending}
        <div class="bg-red-500 rounded-full w-4 h-4 max-w-4 max-h-4 animate-pulse"></div>
    {:else}
        <SubtitleIcon />
    {/if}

    {#snippet tooltip()}
        <div class="text-white relative">
            {#if !localUserStore.isLogged()}
                <div class="text-xs italic opacity-80">You need to be logged in to start subtitles.</div>
            {:else if !$target.own && transcription?.buttonState === "disabled" && transcription.disabledReason}
                <div class="text-xs italic opacity-80">{transcription.disabledReason}</div>
            {:else if !$target.isTranscribing}
                <div class="text-sm text-white px-2 py-1">
                    <span class="mr-2 -translate-y-1">
                        <IconAlertTriangle />
                    </span>
                    <span class="text-xs italic opacity-80">
                        Live subtitles will be shown to current participants in the discussion.
                    </span>
                </div>
            {:else if $target.own}
                <div class="text-sm text-white flex flex-row items-center gap-2 px-2 py-1">
                    <div class="bg-red-500 rounded-full min-w-4 min-h-4 animate-pulse"></div>
                    <div class="text-xs italic opacity-80">Subtitles are active. Click to stop them.</div>
                </div>
            {:else}
                <div class="text-sm text-white px-2 py-1 flex flex-row gap-2 items-center">
                    <div class="bg-red-500 rounded-full w-4 h-4 max-w-4 max-h-4 animate-pulse"></div>
                    <div class="text-xs italic opacity-80">Another participant is currently running subtitles.</div>
                </div>
            {/if}
        </div>
    {/snippet}
</ActionBarButton>
