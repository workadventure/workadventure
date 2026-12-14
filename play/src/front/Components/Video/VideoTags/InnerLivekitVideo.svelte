<script lang="ts">
    import { onDestroy, onMount, tick } from "svelte";
    import type { RemoteVideoTrack } from "livekit-client";
    import { get } from "svelte/store";
    import { activePictureInPictureStore } from "../../../Stores/PeerStore";
    import { NoVideoOutputDetector } from "./NoVideoOutputDetector";

    interface Props {
        style: string;
        className: string;
        videoWidth: number;
        videoHeight: number;
        onloadvideoelement?: (event: Event) => void;
        onvideo?: () => void;
        onnovideo?: () => void;
        remoteVideoTrack: RemoteVideoTrack;
    }

    let {
        style,
        className,
        videoWidth = $bindable(),
        videoHeight = $bindable(),
        onloadvideoelement,
        onvideo,
        onnovideo,
        remoteVideoTrack,
    }: Props = $props();
    let videoElement: HTMLVideoElement;
    let noVideoOutputDetector: NoVideoOutputDetector | undefined;

    /**
     * LiveKit only recognizes the browser's picture-in-picture. In another window of this page (the desktop mini
     * window), the video counts as hidden as soon as WA is in the background, and the SFU pauses it: a frozen image.
     * Tell LiveKit it is displayed there. detach() drops this declaration along with the element's own.
     */
    function declareDisplayInChildWindow() {
        if (videoElement.ownerDocument === document) return;
        remoteVideoTrack.observeElementInfo({
            element: videoElement,
            width: () => videoElement.clientWidth,
            height: () => videoElement.clientHeight,
            visible: true,
            pictureInPicture: true,
            visibilityChangedAt: undefined,
            observe: () => {},
            stopObserving: () => {},
        });
    }

    function refreshTrackAttachmentAfterPictureInPictureMove() {
        remoteVideoTrack.detach(videoElement);
        remoteVideoTrack.attach(videoElement);
        declareDisplayInChildWindow();
    }

    onMount(() => {
        remoteVideoTrack.attach(videoElement);
        declareDisplayInChildWindow();

        // Document PiP reparents the DOM after the first attach(); re-attach so LiveKit's
        // intersection / PiP heuristics run against the element in the PiP document when needed.
        if ($activePictureInPictureStore) {
            tick()
                .then(() => {
                    refreshTrackAttachmentAfterPictureInPictureMove();
                })
                .catch((error) => {
                    console.error("Error refreshing track attachment after Picture-in-Picture move", error);
                });
        }

        // This is a LiveKit bug. When the video element is reparented to the Picture-in-Picture window,
        // the track is detached from the video element. We need to re-attach it to the video element
        // If the track is not re-attached, the track will be considered as backgrounded and the video will be paused.
        // If the track is not re-attached, the visibilityChanged event will not be triggered and the track will not be considered as visible.
        let pip = get(activePictureInPictureStore);
        const unsubscribePictureInPicture = activePictureInPictureStore.subscribe((inPip) => {
            if (inPip === pip) {
                return;
            }
            pip = inPip;
            tick()
                .then(() => {
                    refreshTrackAttachmentAfterPictureInPictureMove();
                })
                .catch((error) => {
                    console.error("Error refreshing track attachment after Picture-in-Picture move", error);
                });
        });

        if (noVideoOutputDetector) {
            noVideoOutputDetector.destroy();
        }

        noVideoOutputDetector = new NoVideoOutputDetector(
            videoElement,
            () => {
                onnovideo?.();
            },
            () => {
                onvideo?.();
            },
        );

        noVideoOutputDetector.expectVideoWithin5Seconds();

        return () => {
            unsubscribePictureInPicture();
        };
    });

    onDestroy(() => {
        remoteVideoTrack.detach(videoElement);

        noVideoOutputDetector?.destroy();
    });
</script>

<video
    {style}
    bind:videoWidth
    bind:videoHeight
    bind:this={videoElement}
    onloadedmetadata={onloadvideoelement}
    class={className}
    autoplay
    playsinline
    muted={true}
></video>
