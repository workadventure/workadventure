import { describe, expect, it, vi } from "vitest";
import type { PrivateEvent, SpaceKind, SpaceUser } from "@workadventure/messages";
import type { BrowserAudioCapture, CapturedTrack } from "../src/Model/BrowserAudioCapture";
import { AutoRecorder } from "../src/Model/AutoRecorder";
import type { EgressFile } from "../src/Model/Interfaces/ICommunicationState";
import type { OpenedSession } from "../src/Model/SessionAnalytics";

const OPENED_AT_MS = Date.parse("2026-10-09T10:00:00.000Z");

const user = (id: string) => ({ spaceUserId: id, uuid: `uuid-${id}` }) as SpaceUser;
const microphone = (trackSid: string) => ({ trackSid, language: "fr-FR", noiseSuppression: "none" });
const session = (kind: SpaceKind = "bubble"): OpenedSession => ({
    eventId: "meeting-event-id",
    kind,
    openedAtMs: OPENED_AT_MS,
    roomId: "https://play.example/@/org/world/office",
});
/** Lets the egress calls, which are promises, settle. */
const settle = () =>
    new Promise<void>((resolve) => {
        setTimeout(resolve, 0);
    });

const harness = (worldRecorded = true) => {
    let egressCount = 0;
    const state = {
        startTrackEgress: vi.fn((_spaceUserId: string, _trackSid: string, _filepath: string, _s3: unknown) =>
            Promise.resolve(`EG_${++egressCount}`),
        ),
        stopEgress: vi.fn((_egressId: string) => Promise.resolve()),
        getEgressFile: vi.fn((_egressId: string): Promise<EgressFile | undefined> => Promise.resolve(undefined)),
    };
    const writeManifest = vi.fn((_key: string, _manifest: object) => Promise.resolve());
    let now = OPENED_AT_MS;
    const recorder = new AutoRecorder(
        { world: "org/world", getSpaceName: () => "org/world.bubble", dispatchPrivateEvent: vi.fn() },
        () => state as never,
        {
            backRecords: true,
            writeManifest,
            nowMs: () => now,
            manifestDelayMs: 0,
        },
    );
    recorder.decide(worldRecorded);
    const tick = (seconds: number) => {
        now += seconds * 1000;
    };
    return { recorder, state, writeManifest, tick };
};

describe("AutoRecorder", () => {
    it("records nothing on a back that does not record, whatever the admin says", () => {
        const recorder = new AutoRecorder(
            { world: "org/world", getSpaceName: () => "org/world.bubble", dispatchPrivateEvent: vi.fn() },
            () => ({}) as never,
            { backRecords: false },
        );

        recorder.decide(true);

        expect(recorder.isEnabled).toBe(false);
    });

    it("records nothing in a world that is not recorded", () => {
        const { recorder, state } = harness(false);

        recorder.microphonePublished(user("a"), microphone("TR_a"));
        recorder.sessionChanged(session());

        expect(recorder.isEnabled).toBe(false);
        expect(state.startTrackEgress).not.toHaveBeenCalled();
    });

    it("records a meeting that opened while the world was being asked", () => {
        const { state } = harness();
        const recorder = new AutoRecorder(
            { world: "org/world", getSpaceName: () => "org/world.bubble", dispatchPrivateEvent: vi.fn() },
            () => state as never,
            { backRecords: true },
        );

        recorder.sessionChanged(session());
        recorder.decide(true);
        recorder.microphonePublished(user("a"), microphone("TR_a"));

        expect(state.startTrackEgress).toHaveBeenCalledOnce();
    });

    it("records each microphone once the meeting opens, in the meeting's folder, named after the speaker", () => {
        const { recorder, state, tick } = harness();

        recorder.microphonePublished(user("a"), microphone("TR_a"));
        expect(state.startTrackEgress).not.toHaveBeenCalled();

        recorder.sessionChanged(session());
        tick(5);
        recorder.microphonePublished(user("b"), microphone("TR_b"));

        expect(state.startTrackEgress.mock.calls.map(([spaceUserId, trackSid]) => [spaceUserId, trackSid])).toEqual([
            ["a", "TR_a"],
            ["b", "TR_b"],
        ]);
        const files = state.startTrackEgress.mock.calls.map(([, , filepath]) => filepath);
        expect(files[0]).toBe(
            `auto-recordings/org_world/office/2026-10-09/meeting-event-id/uuid-a-${OPENED_AT_MS}.ogg`,
        );
        expect(files[1]).toContain(`-${OPENED_AT_MS + 5000}.ogg`);
    });

    it("does not record a broadcast", () => {
        const { recorder, state } = harness();

        recorder.microphonePublished(user("a"), microphone("TR_a"));
        recorder.sessionChanged(session("megaphone"));

        expect(state.startTrackEgress).not.toHaveBeenCalled();
    });

    it("records a new publication of a microphone to a new file, and only once", async () => {
        const { recorder, state } = harness();
        recorder.sessionChanged(session());

        recorder.microphonePublished(user("a"), microphone("TR_1"));
        await settle();
        recorder.microphonePublished(user("a"), microphone("TR_1"));
        recorder.microphonePublished(user("a"), microphone("TR_2"));
        await settle();

        expect(state.startTrackEgress.mock.calls.map(([, trackSid]) => trackSid)).toEqual(["TR_1", "TR_2"]);
        expect(state.stopEgress).toHaveBeenCalledWith("EG_1");
    });

    it("stops recording a member who leaves", async () => {
        const { recorder, state } = harness();
        recorder.sessionChanged(session());
        recorder.microphonePublished(user("a"), microphone("TR_a"));
        await settle();

        recorder.userLeft("a");

        expect(state.stopEgress).toHaveBeenCalledWith("EG_1");
    });

    it("writes a manifest when the meeting ends, with the times each file really starts at", async () => {
        const { recorder, state, writeManifest, tick } = harness();
        state.getEgressFile.mockResolvedValue({
            startedAtMs: OPENED_AT_MS + 1500,
            endedAtMs: OPENED_AT_MS + 60_000,
            durationMs: 58_500,
        });
        recorder.sessionChanged(session());
        recorder.microphonePublished(user("a"), microphone("TR_a"));
        await settle();
        tick(60);

        recorder.sessionChanged(undefined);
        expect(state.stopEgress).toHaveBeenCalledWith("EG_1");
        await settle();
        await settle();

        expect(writeManifest).toHaveBeenCalledTimes(1);
        const [key, manifest] = writeManifest.mock.calls[0];
        expect(key).toBe("auto-recordings/org_world/office/2026-10-09/meeting-event-id/manifest.json");
        expect(manifest).toMatchObject({
            meetingId: "meeting-event-id",
            kind: "bubble",
            startedAt: "2026-10-09T10:00:00.000Z",
            endedAt: "2026-10-09T10:01:00.000Z",
            tracks: [
                {
                    egressId: "EG_1",
                    codec: "opus",
                    language: "fr-FR",
                    noiseSuppression: "none",
                    offsetSeconds: 1.5,
                    durationSeconds: 58.5,
                    timesFromEgress: true,
                },
            ],
        });
    });

    it("writes no manifest for a meeting nobody spoke in", async () => {
        const { recorder, writeManifest } = harness();

        recorder.sessionChanged(session());
        recorder.sessionChanged(undefined);
        await settle();

        expect(writeManifest).not.toHaveBeenCalled();
    });
});

describe("AutoRecorder with the browser capture", () => {
    const captureHarness = (tracks: CapturedTrack[] = []) => {
        const dispatchPrivateEvent = vi.fn((_event: PrivateEvent) => undefined);
        const capture: BrowserAudioCapture = {
            gatewayUrl: "wss://play.example/audio",
            bucket: "recordings",
            sign: vi.fn(({ trackId }: { trackId: string }) => Promise.resolve(`token-${trackId}`)),
            readTracks: vi.fn((_folder: string) => Promise.resolve(tracks)),
        };
        const writeManifest = vi.fn((_key: string, _manifest: object) => Promise.resolve());
        const recorder = new AutoRecorder(
            { world: "org/world", getSpaceName: () => "org/world.bubble", dispatchPrivateEvent },
            () => {
                throw new Error("the browser capture never looks at the transport");
            },
            { capture, writeManifest, nowMs: () => OPENED_AT_MS, manifestDelayMs: 0 },
        );
        recorder.decide(true);
        const events = () => dispatchPrivateEvent.mock.calls.map(([event]) => event);
        return { recorder, events, writeManifest };
    };

    it("does not keep the space on LiveKit", () => {
        const { recorder } = captureHarness();
        expect(recorder.isEnabled).toBe(false);
    });

    it("asks every member to capture once the meeting opens, and to stop when it closes", async () => {
        const { recorder, events } = captureHarness();

        recorder.userJoined(user("a"));
        expect(events()).toEqual([]);
        recorder.sessionChanged(session());
        recorder.userJoined(user("b"));
        await settle();

        const starts = events().map((event) => event.spaceEvent?.event);
        expect(starts.map((event) => event?.$case)).toEqual(["audioCaptureStartMessage", "audioCaptureStartMessage"]);
        expect(events().map((event) => [event.receiverUserId, event.senderUserId])).toEqual([
            ["a", "a"],
            ["b", "b"],
        ]);
        const start = starts[0]?.$case === "audioCaptureStartMessage" ? starts[0].audioCaptureStartMessage : undefined;
        expect(start?.gatewayUrl).toBe("wss://play.example/audio");
        expect(start?.token).toBe(`token-${start?.trackId}`);

        recorder.sessionChanged(undefined);
        expect(
            events()
                .slice(2)
                .map((event) => [event.receiverUserId, event.spaceEvent?.event?.$case]),
        ).toEqual([
            ["a", "audioCaptureStopMessage"],
            ["b", "audioCaptureStopMessage"],
        ]);
    });

    it("gives a fresh token for the member's own track only", async () => {
        const { recorder, events } = captureHarness();
        recorder.userJoined(user("a"));
        recorder.sessionChanged(session());
        await settle();
        const first = events()[0]?.spaceEvent?.event;
        const trackId = first?.$case === "audioCaptureStartMessage" ? first.audioCaptureStartMessage.trackId : "";

        recorder.audioCaptureTokenRequested("a", { trackId: "someone-else" });
        recorder.audioCaptureTokenRequested("b", { trackId });
        recorder.audioCaptureTokenRequested("a", { trackId });
        await settle();

        expect(events().length).toBe(2);
    });

    it("writes the manifest from what the recorder wrote, with what the browser said", async () => {
        const { recorder, events, writeManifest } = captureHarness();
        recorder.userJoined(user("a"));
        recorder.sessionChanged(session());
        await settle();
        const first = events()[0]?.spaceEvent?.event;
        const trackId = first?.$case === "audioCaptureStartMessage" ? first.audioCaptureStartMessage.trackId : "";
        recorder.audioCaptureStarted("a", { trackId, language: "fr-FR", noiseSuppression: "workadventure" });
        const capture = (recorder as unknown as { capture: BrowserAudioCapture }).capture;
        vi.mocked(capture.readTracks).mockResolvedValue([
            {
                trackId,
                speaker: "uuid-a",
                file: "auto-recordings/x/uuid-a-1.ogg",
                startMs: OPENED_AT_MS + 2000,
                sampleRate: 48000,
                firstSampleIndex: 96000,
                sampleCount: 480000,
                lostSamples: [[0, 9600]],
                clock: { a: 1, b: OPENED_AT_MS - 1000, uncertaintyMs: 4 },
            },
            { ...({} as CapturedTrack), trackId: "not-of-this-meeting" },
        ]);

        recorder.sessionChanged(undefined);
        await settle();
        await settle();

        expect(writeManifest).toHaveBeenCalledOnce();
        const [key, manifest] = writeManifest.mock.calls[0];
        expect(key).toBe("auto-recordings/org_world/office/2026-10-09/meeting-event-id/manifest.json");
        expect(manifest).toMatchObject({
            capture: "browser",
            tracks: [
                {
                    file: "auto-recordings/x/uuid-a-1.ogg",
                    speaker: "uuid-a",
                    trackId,
                    language: "fr-FR",
                    noiseSuppression: "workadventure",
                    // firstSampleIndex 96000 = 2000 ms on the client clock, + b
                    startedAt: new Date(OPENED_AT_MS + 1000).toISOString(),
                    offsetSeconds: 1,
                    durationSeconds: 10,
                    lostSeconds: 0.2,
                    clockUncertaintyMs: 4,
                },
            ],
        });
    });
});
