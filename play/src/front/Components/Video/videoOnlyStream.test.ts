import { describe, expect, it } from "vitest";
import { videoOnlyStream } from "./videoOnlyStream";

function track(kind: "audio" | "video"): MediaStreamTrack {
    return { kind } as MediaStreamTrack;
}

/** A remote stream: the browser adds and removes its tracks and fires addtrack / removetrack. */
class RemoteStream extends EventTarget {
    constructor(private readonly tracks: MediaStreamTrack[]) {
        super();
    }

    getVideoTracks(): MediaStreamTrack[] {
        return this.tracks.filter((t) => t.kind === "video");
    }

    fire(type: "addtrack" | "removetrack", track: MediaStreamTrack): void {
        this.dispatchEvent(Object.assign(new Event(type), { track }));
    }
}

describe("videoOnlyStream", () => {
    it("keeps the video tracks only, as the browser adds and removes them, until stopped", () => {
        const camera = track("video");
        const remote = new RemoteStream([camera, track("audio")]);
        const video = videoOnlyStream(remote as unknown as MediaStream);
        expect(video.stream.getTracks()).toEqual([camera]);

        const screen = track("video");
        remote.fire("addtrack", screen);
        remote.fire("addtrack", track("audio"));
        remote.fire("removetrack", camera);
        expect(video.stream.getTracks()).toEqual([screen]);

        video.stop();
        remote.fire("addtrack", track("video"));
        expect(video.stream.getTracks()).toEqual([screen]);
    });
});
