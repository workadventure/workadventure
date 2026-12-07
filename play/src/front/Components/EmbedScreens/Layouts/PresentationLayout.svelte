<script lang="ts">
    import { onMount } from "svelte";
    import { writable } from "svelte/store";
    import { highlightedEmbedScreen } from "../../../Stores/HighlightedEmbedScreenStore";
    import CamerasContainer from "../CamerasContainer.svelte";
    import MediaBox from "../../Video/MediaBox.svelte";
    import { inExternalServiceStore, proximityMeetingStore } from "../../../Stores/MyMediaStore";
    import { streamableCollectionStore } from "../../../Stores/StreamableCollectionStore";
    import { highlightFullScreen } from "../../../Stores/ActionsCamStore";
    import { isOnOneLine } from "../../../Stores/VideoLayoutStore";
    import { highlightCollapsedStore } from "../../../Stores/HighlightCollapsedStore";
    import PictureInPictureActionBar from "../../ActionBar/PictureInPictureActionBar.svelte";
    import { activePictureInPictureStore, screenShareStreamElementsStore } from "../../../Stores/PeerStore";
    import type { CamerasContainerMode } from "../../Video/VideoBoxLayout";
    import { selectPictureInPictureHighlight } from "../../Video/PictureInPicture/PictureInPictureHighlightPolicy";
    import { observeElementSize } from "../../Video/PictureInPicture/childWindow";

    interface Props {
        inPictureInPicture: boolean;
    }

    let { inPictureInPicture }: Props = $props();

    let camContainer: HTMLDivElement | undefined = $state();
    let highlightScreen: HTMLDivElement | undefined = $state();
    let containerWidth = $state(0);
    let containerHeight = $state(0);
    let layoutElement: HTMLDivElement | undefined = $state();

    // Measured from the layout's own window: in picture-in-picture it lives in another window, where
    // bind:clientWidth no longer reports. Observe again on each move: back in this window, bind:clientWidth
    // stays silent if the size did not change while away, which left the picture-in-picture size in place.
    $effect(() => {
        // eslint-disable-next-line @typescript-eslint/no-unused-expressions
        inPictureInPicture;
        if (!layoutElement) return;
        return observeElementSize(layoutElement, (width, height) => {
            containerWidth = width;
            containerHeight = height;
        });
    });

    const windowSize = writable({
        height: window.innerHeight,
        width: window.innerWidth,
        camHeight: 0,
        screenShareHeight: 0,
    });

    const handleResize = () => {
        windowSize.set({
            height: window.innerHeight,
            width: window.innerWidth,
            camHeight: camContainer?.offsetHeight || 0,
            screenShareHeight: highlightScreen?.offsetHeight || 0,
        });
        resizeHeight();
    };

    $effect(() => {
        modifySizeCamIfScreenShare();
    });

    onMount(() => {
        resizeHeight();
        window.addEventListener("resize", handleResize);

        return () => {
            window.removeEventListener("resize", handleResize);
        };
    });

    function resizeHeight() {
        let availableHeight = window.innerHeight - (camContainer?.offsetHeight || 0) - 72;
        if (availableHeight < 0) {
            availableHeight = 0;
        }
    }

    $effect(() => {
        if ($highlightedEmbedScreen || $highlightFullScreen) {
            modifySizeCamIfScreenShare();
        }
    });

    function modifySizeCamIfScreenShare() {
        /*if (camContainer) {
            if ($highlightedEmbedScreen !== undefined && !$highlightFullScreen) {
                camContainer.style.transform = "scale(0.7)";
                camContainer.style.marginTop = "-24px";
                camContainer.style.marginBottom = "-8px";
            } else {
                camContainer.style.transform = "scale(1)";
                camContainer.style.marginTop = "0px";
                camContainer.style.marginBottom = "0px";
            }
        }*/
    }

    let oneLineMaxHeight = $derived(containerHeight * 0.2);
    let pictureInPictureHighlightedScreen = $derived(
        selectPictureInPictureHighlight(
            inPictureInPicture,
            $activePictureInPictureStore,
            $screenShareStreamElementsStore,
            $highlightedEmbedScreen,
        ),
    );
    // Alone with a whiteboard, nothing else is on stage and the board would span the whole window: keep the
    // map visible around it.
    let narrowHighlight = $derived(
        $streamableCollectionStore.size === 1 && $highlightedEmbedScreen?.uniqueId.startsWith("whiteboard-") === true,
    );
    let pipHighlightLayoutEnabled = $derived(
        inPictureInPicture && $activePictureInPictureStore && pictureInPictureHighlightedScreen != undefined,
    );
    let pipHighlightLandscape = $derived(pipHighlightLayoutEnabled && containerWidth > containerHeight);
    let pipCameraContainerStyle = $derived(
        pipHighlightLayoutEnabled
            ? pipHighlightLandscape
                ? "flex: 0 0 20%; max-width: 20%; min-width: 20%;"
                : "flex: 0 0 20%; max-height: 20%; min-height: 20%;"
            : "",
    );
    let pipHighlightContainerStyle = $derived(
        pipHighlightLayoutEnabled
            ? pipHighlightLandscape
                ? "flex: 0 0 80%; max-width: 80%; min-width: 80%;"
                : "flex: 0 0 80%; max-height: 80%; min-height: 80%;"
            : "",
    );
    // In picture-in-picture, the cameras fill a grid, except beside a portrait highlight where they form a row.
    // ($isOnOneLine is always true in picture-in-picture.)
    let camerasContainerMode: CamerasContainerMode = $derived(
        (pipHighlightLayoutEnabled ? pipHighlightLandscape : inPictureInPicture)
            ? "pipGrid"
            : $isOnOneLine
              ? "row"
              : "grid",
    );
</script>

{#if $proximityMeetingStore === true && !$inExternalServiceStore}
    <div
        class="presentation-layout flex pointer-events-none h-full w-full absolute mobile:mt-3"
        class:flex-col={!pipHighlightLayoutEnabled || !pipHighlightLandscape}
        class:flex-row-reverse={pipHighlightLayoutEnabled && pipHighlightLandscape}
        style={inPictureInPicture && pictureInPictureHighlightedScreen != undefined
            ? "height: calc(100vh - 80px);"
            : ""}
        bind:clientWidth={containerWidth}
        bind:clientHeight={containerHeight}
        bind:this={layoutElement}
    >
        {#if $streamableCollectionStore.size > 0}
            <div
                class="justify-end md:justify-center w-full relative"
                class:max-height-quarter={$isOnOneLine && !inPictureInPicture}
                class:h-full={!$isOnOneLine || (inPictureInPicture && !pipHighlightLayoutEnabled)}
                class:overflow-y-auto={inPictureInPicture}
                class:flex-1={inPictureInPicture &&
                    pictureInPictureHighlightedScreen != undefined &&
                    !pipHighlightLayoutEnabled}
                style={pipCameraContainerStyle}
                bind:this={camContainer}
            >
                <CamerasContainer {oneLineMaxHeight} mode={camerasContainerMode} />
            </div>
        {/if}

        {#if $streamableCollectionStore.size > 0 && pictureInPictureHighlightedScreen && !$highlightCollapsedStore}
            <div
                id="highlighted-media"
                class="md:mb-0"
                class:flex-1={!inPictureInPicture || pictureInPictureHighlightedScreen == undefined}
                class:flex-[4]={inPictureInPicture &&
                    pictureInPictureHighlightedScreen != undefined &&
                    !pipHighlightLayoutEnabled}
                class:mb-8={!inPictureInPicture || pictureInPictureHighlightedScreen == undefined}
                class:mb-0={inPictureInPicture && pictureInPictureHighlightedScreen != undefined}
                class:w-full={narrowHighlight}
                class:mx-auto={narrowHighlight}
                style={pipHighlightContainerStyle}
                style:max-width={narrowHighlight ? "75%" : undefined}
                bind:this={highlightScreen}
            >
                {#key pictureInPictureHighlightedScreen.uniqueId}
                    <MediaBox videoBox={pictureInPictureHighlightedScreen} />
                {/key}
            </div>
        {/if}

        {#if $activePictureInPictureStore}
            <div
                class="flex-none pip-action-bar"
                class:fixed={inPictureInPicture && pictureInPictureHighlightedScreen != undefined}
                class:bottom-0={inPictureInPicture && pictureInPictureHighlightedScreen != undefined}
                class:left-0={inPictureInPicture && pictureInPictureHighlightedScreen != undefined}
                class:right-0={inPictureInPicture && pictureInPictureHighlightedScreen != undefined}
                class:w-full={inPictureInPicture && pictureInPictureHighlightedScreen != undefined}
                class:transition-all={inPictureInPicture && pictureInPictureHighlightedScreen != undefined}
                class:pointer-events-none={inPictureInPicture && pictureInPictureHighlightedScreen != undefined}
                style="z-index: 20;"
            >
                <PictureInPictureActionBar />
            </div>
        {/if}
    </div>
{/if}

<style>
    .max-height-quarter {
        max-height: 25%;
    }
</style>
