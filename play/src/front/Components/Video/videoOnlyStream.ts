/**
 * A MediaStream with only the video tracks of `stream`, following the tracks the browser adds to it and removes from
 * it. This is what a <video> showing a remote user must play: their audio is played by AudioStreamWrapper, in the main
 * window.
 *
 * In Chromium, a <video> holding a remote WebRTC audio track, even muted, takes part in playing the page's WebRTC
 * audio. When that <video> was in the desktop app's mini window (a child window of this page), nobody heard the remote
 * users anymore, in the mini window or in the main window, until they left the conversation.
 */
export function videoOnlyStream(stream: MediaStream): { stream: MediaStream; stop: () => void } {
    const videoStream = new MediaStream(stream.getVideoTracks());
    const onAddTrack = ({ track }: MediaStreamTrackEvent) => {
        if (track.kind === "video") {
            videoStream.addTrack(track);
        }
    };
    const onRemoveTrack = ({ track }: MediaStreamTrackEvent) => {
        videoStream.removeTrack(track);
    };
    stream.addEventListener("addtrack", onAddTrack);
    stream.addEventListener("removetrack", onRemoveTrack);
    return {
        stream: videoStream,
        stop: () => {
            stream.removeEventListener("addtrack", onAddTrack);
            stream.removeEventListener("removetrack", onRemoveTrack);
        },
    };
}
