import type { Locator } from "@playwright/test";

export function playingVideoTracks(videos: Locator) {
    return videos.evaluateAll((elements: HTMLVideoElement[]) =>
        elements.flatMap((video) => {
            if (!(video.srcObject instanceof MediaStream) || video.paused || !video.videoWidth) {
                return [];
            }
            return video.srcObject
                .getVideoTracks()
                .filter((track) => track.readyState === "live" && !track.muted)
                .map((track) => track.id);
        }),
    );
}
