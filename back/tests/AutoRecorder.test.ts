import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import type { PrivateEvent, SpaceKind, SpaceUser } from "@workadventure/messages";
import { exportPKCS8, generateKeyPair, jwtVerify } from "jose";
import type { BrowserAudioCapture, CapturedTrack } from "../src/Model/BrowserAudioCapture";
import { tokenSigner } from "../src/Model/BrowserAudioCapture";
import { AutoRecorder } from "../src/Model/AutoRecorder";
import { autoRecordingMetrics } from "../src/Services/AutoRecordingMetrics";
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
        {
            world: "org/world",
            getSpaceName: () => "org/world.bubble",
            dispatchPrivateEvent: vi.fn(),
            getUsersInFilter: () => [],
        },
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
            {
                world: "org/world",
                getSpaceName: () => "org/world.bubble",
                dispatchPrivateEvent: vi.fn(),
                getUsersInFilter: () => [],
            },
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
            {
                world: "org/world",
                getSpaceName: () => "org/world.bubble",
                dispatchPrivateEvent: vi.fn(),
                getUsersInFilter: () => [],
            },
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
    const sidecar = (trackId: string, overrides: Partial<CapturedTrack> = {}): CapturedTrack => ({
        trackId,
        speaker: "uuid-a",
        file: `auto-recordings/org_world/office/2026-10-09/meeting-event-id/uuid-a-${OPENED_AT_MS + 2000}.ogg`,
        startMs: OPENED_AT_MS + 2000,
        sampleRate: 48000,
        firstSampleIndex: 96000,
        sampleCount: 480000,
        lostSamples: [[0, 9600]],
        clock: { a: 1, b: OPENED_AT_MS - 1000, uncertaintyMs: 4 },
        encoder: "webcodecs",
        stats: { encodeMsPerSecondP50: 2.1, encodeMsPerSecondP95: 6.4, resentBatches: 3, droppedSamples: 0 },
        ...overrides,
    });

    const captureHarness = (
        mode: "browser" | "both" = "browser",
        delays: { captureManifestDelayMs?: number } = { captureManifestDelayMs: 0 },
    ) => {
        const dispatchPrivateEvent = vi.fn((_event: PrivateEvent) => undefined);
        const sign = vi.fn(({ trackId }: { trackId: string; speaker: string; folder: string }) =>
            Promise.resolve(`token-${trackId}`),
        );
        const readTracks = vi.fn((_folder: string) => Promise.resolve<CapturedTrack[]>([]));
        const capture: BrowserAudioCapture = { gatewayUrl: "wss://audio.example/audio", vad: true, sign, readTracks };
        /** The space's members, as getUsersInFilter gives them. */
        const users: SpaceUser[] = [];
        const state = {
            startTrackEgress: vi.fn(() => Promise.resolve("EG_1")),
            stopEgress: vi.fn(() => Promise.resolve()),
            getEgressFile: vi.fn(() => Promise.resolve(undefined)),
        };
        const currentState = vi.fn(() => state as never);
        const writeManifest = vi.fn((_key: string, _manifest: object) => Promise.resolve());
        let now = OPENED_AT_MS;
        const recorder = new AutoRecorder(
            {
                world: "org/world",
                getSpaceName: () => "org/world.bubble",
                dispatchPrivateEvent,
                getUsersInFilter: () => users,
            },
            currentState,
            {
                mode,
                capture,
                backRecords: true,
                writeManifest,
                nowMs: () => now,
                manifestDelayMs: 0,
                ...delays,
            },
        );
        recorder.decide(true);
        const events = () => dispatchPrivateEvent.mock.calls.map(([event]) => event);
        const startOf = (index: number) => {
            const event = events()[index]?.spaceEvent?.event;
            return event?.$case === "audioCaptureStartMessage" ? event.audioCaptureStartMessage : undefined;
        };
        const tick = (seconds: number) => {
            now += seconds * 1000;
        };
        /** A member joins the space, as Space.addUser does: in its users, then handleUserAdded. */
        const enter = (member: SpaceUser) => {
            users.push(member);
            recorder.userJoined(member);
        };
        const leave = (spaceUserId: string) => {
            users.splice(
                users.findIndex((member) => member.spaceUserId === spaceUserId),
                1,
            );
            recorder.userLeft(spaceUserId);
        };
        return { recorder, enter, leave, sign, readTracks, state, currentState, events, startOf, writeManifest, tick };
    };

    it("keeps the space on LiveKit only when an egress records", () => {
        expect(captureHarness("browser").recorder.isEnabled).toBe(false);
        expect(captureHarness("both").recorder.isEnabled).toBe(true);
        expect(harness().recorder.isEnabled).toBe(true);
    });

    it("asks every member to capture once the meeting opens, and to stop when it closes", async () => {
        const { recorder, enter, events, startOf, currentState } = captureHarness();

        enter(user("a"));
        expect(events()).toEqual([]);
        recorder.sessionChanged(session());
        enter(user("b"));
        await settle();

        expect(
            events().map((event) => [event.receiverUserId, event.senderUserId, event.spaceEvent?.event?.$case]),
        ).toEqual([
            ["a", "a", "audioCaptureStartMessage"],
            ["b", "b", "audioCaptureStartMessage"],
        ]);
        expect(startOf(0)?.gatewayUrl).toBe("wss://audio.example/audio");
        expect(startOf(0)?.vad).toBe(true);
        expect(startOf(0)?.token).toBe(`token-${startOf(0)?.trackId}`);
        expect(startOf(0)?.trackId).not.toBe(startOf(1)?.trackId);
        // In browser mode, nothing looks at the transport: P2P is fine.
        expect(currentState).not.toHaveBeenCalled();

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

    it("signs the browser's folder, under auto-recordings/ alone and under auto-recordings-browser/ in both", async () => {
        const browser = captureHarness("browser");
        const both = captureHarness("both");
        for (const { recorder, enter } of [browser, both]) {
            enter({ spaceUserId: "a", uuid: "user.with.dots@example" } as SpaceUser);
            recorder.sessionChanged(session());
        }
        await settle();

        expect(browser.sign.mock.calls[0][0]).toEqual({
            speaker: "user_with_dots_example",
            trackId: browser.startOf(0)?.trackId,
            folder: "auto-recordings/org_world/office/2026-10-09/meeting-event-id",
        });
        expect(both.sign.mock.calls[0][0].folder).toBe(
            "auto-recordings-browser/org_world/office/2026-10-09/meeting-event-id",
        );
    });

    it("gives a fresh token for the member's own track only", async () => {
        const { recorder, enter, events, startOf } = captureHarness();
        enter(user("a"));
        enter(user("b"));
        recorder.sessionChanged(session());
        await settle();
        const trackId = startOf(0)?.trackId ?? "";

        recorder.audioCaptureTokenRequested("a", { trackId: "someone-else" });
        recorder.audioCaptureTokenRequested("b", { trackId });
        await settle();
        expect(events().length).toBe(2);

        recorder.audioCaptureTokenRequested("a", { trackId });
        await settle();
        expect(events().length).toBe(3);
        expect(startOf(2)?.trackId).toBe(trackId);
    });

    it("stops the capture of a member who leaves, and only theirs", () => {
        const { recorder, enter, leave, events } = captureHarness();
        enter(user("a"));
        enter(user("b"));
        recorder.sessionChanged(session());

        leave("a");

        const stops = events().filter((event) => event.spaceEvent?.event?.$case === "audioCaptureStopMessage");
        expect(stops.map((event) => event.receiverUserId)).toEqual(["a"]);
    });

    it("starts no egress in browser mode, and both in both", async () => {
        const browser = captureHarness("browser");
        const both = captureHarness("both");
        for (const { recorder, enter } of [browser, both]) {
            enter(user("a"));
            recorder.sessionChanged(session());
            recorder.microphonePublished(user("a"), microphone("TR_a"));
        }
        await settle();

        expect(browser.state.startTrackEgress).not.toHaveBeenCalled();
        expect(browser.events()).toHaveLength(1);
        expect(both.state.startTrackEgress).toHaveBeenCalledOnce();
        expect(both.events()).toHaveLength(1);
    });

    it("writes two manifests in both: the egress's and the browsers'", async () => {
        const { recorder, enter, writeManifest } = captureHarness("both");
        enter(user("a"));
        recorder.sessionChanged(session());
        recorder.microphonePublished(user("a"), microphone("TR_a"));
        await settle();

        recorder.sessionChanged(undefined);
        await settle();
        await settle();

        expect(writeManifest.mock.calls.map(([key]) => key).sort()).toEqual([
            "auto-recordings-browser/org_world/office/2026-10-09/meeting-event-id/manifest.json",
            "auto-recordings/org_world/office/2026-10-09/meeting-event-id/manifest.json",
        ]);
    });

    it("writes the manifest of the reference file, a member without capture included", async () => {
        const { recorder, enter, readTracks, writeManifest, startOf, tick } = captureHarness();
        enter(user("a"));
        enter(user("b"));
        recorder.sessionChanged(session());
        await settle();
        const trackA = startOf(0)?.trackId ?? "";
        const trackB = startOf(1)?.trackId ?? "";
        recorder.audioCaptureStarted("a", {
            trackId: trackA,
            language: "fr-FR",
            noiseSuppression: "workadventure",
            encoder: "webcodecs",
            browser: "Chrome 131",
            failure: "",
        });
        // b's browser has no Opus encoder.
        recorder.audioCaptureStarted("b", {
            trackId: trackB,
            language: "en-US",
            noiseSuppression: "none",
            encoder: "none",
            browser: "Safari 17",
            failure: "no_encoder",
        });
        readTracks.mockResolvedValue([sidecar(trackA), sidecar("not-of-this-meeting", { speaker: "uuid-z" })]);
        tick(60);

        recorder.sessionChanged(undefined);
        await settle();
        await settle();

        expect(readTracks).toHaveBeenCalledWith("auto-recordings/org_world/office/2026-10-09/meeting-event-id");
        expect(writeManifest).toHaveBeenCalledOnce();
        const [key, manifest] = writeManifest.mock.calls[0];
        expect(key).toBe("auto-recordings/org_world/office/2026-10-09/meeting-event-id/manifest.json");
        const withoutIds = JSON.parse(
            JSON.stringify(manifest).replaceAll(trackA, "<track a>").replaceAll(trackB, "<track b>"),
        ) as unknown;
        expect(withoutIds).toEqual(JSON.parse(readFileSync(join(__dirname, "fixtures/capture-manifest.json"), "utf8")));
    });

    it("lists every file of a track the recorder resumed, in start order", async () => {
        const { recorder, enter, readTracks, writeManifest, startOf } = captureHarness();
        enter(user("a"));
        recorder.sessionChanged(session());
        await settle();
        const trackId = startOf(0)?.trackId ?? "";
        const file = (name: string, startMs: number) => sidecar(trackId, { file: name, startMs, clock: null });
        readTracks.mockResolvedValue([
            file("resumed.ogg", OPENED_AT_MS + 200_000),
            file("first.ogg", OPENED_AT_MS + 1_000),
        ]);

        recorder.sessionChanged(undefined);
        await settle();
        await settle();

        expect(writeManifest.mock.calls[0][1]).toMatchObject({
            tracks: [
                { file: "first.ogg", captureId: trackId, offsetSeconds: 1 },
                { file: "resumed.ogg", captureId: trackId, offsetSeconds: 200 },
            ],
        });
    });

    it("waits for the recorder to finalize a tab closed without End before writing the manifest", () => {
        vi.useFakeTimers();
        try {
            const { recorder, enter, readTracks } = captureHarness("browser", {});
            enter(user("a"));
            recorder.sessionChanged(session());
            recorder.sessionChanged(undefined);
            vi.advanceTimersByTime(150_000); // The recorder's idle timeout, then its 30 s to write.
            expect(readTracks).not.toHaveBeenCalled();
            vi.advanceTimersByTime(30_000);
            expect(readTracks).toHaveBeenCalledOnce();
        } finally {
            vi.useRealTimers();
        }
    });

    it("lists a member whose browser never answered with encoder none", async () => {
        const { recorder, enter, writeManifest } = captureHarness();
        enter(user("a"));
        recorder.sessionChanged(session());
        await settle();

        recorder.sessionChanged(undefined);
        await settle();
        await settle();

        expect(writeManifest.mock.calls[0][1]).toMatchObject({
            tracks: [{ file: null, speaker: "uuid-a", encoder: "none", browser: null, timesFromCapture: false }],
        });
    });

    const count = async (
        counter: { get: () => Promise<{ values: { labels: object; value: number }[] }> },
        labels: object,
    ) =>
        (await counter.get()).values.find((value) => JSON.stringify(value.labels) === JSON.stringify(labels))?.value ??
        0;

    it("counts the captures asked, started, failed, and the manifests written", async () => {
        const { captureExpected, captureStarted, captureFailed, manifestsWritten } = autoRecordingMetrics;
        const before = {
            expected: await count(captureExpected, {}),
            webcodecs: await count(captureStarted, { encoder: "webcodecs" }),
            none: await count(captureStarted, { encoder: "none" }),
            noEncoder: await count(captureFailed, { reason: "no_encoder" }),
            other: await count(captureFailed, { reason: "other" }),
            egress: await count(manifestsWritten, { mode: "egress" }),
            browser: await count(manifestsWritten, { mode: "browser" }),
        };
        const { recorder, enter, startOf, events } = captureHarness("both");
        enter(user("a"));
        enter(user("b"));
        recorder.sessionChanged(session());
        recorder.microphonePublished(user("a"), microphone("TR_a"));
        await settle();
        const trackA = startOf(0)?.trackId ?? "";
        const trackB = startOf(1)?.trackId ?? "";
        const started = { language: "fr-FR", noiseSuppression: "none", browser: "" };
        recorder.audioCaptureStarted("a", { ...started, trackId: trackA, encoder: "webcodecs", failure: "" });
        // A token renewal is not a new capture.
        recorder.audioCaptureTokenRequested("a", { trackId: trackA });
        recorder.audioCaptureStarted("b", { ...started, trackId: trackB, encoder: "none", failure: "no_encoder" });
        // A capture that fails later, with a reason the back does not know.
        recorder.audioCaptureStarted("a", { ...started, trackId: trackA, encoder: "webcodecs", failure: "weird" });
        await settle();
        expect(events().filter((event) => event.spaceEvent?.event?.$case === "audioCaptureStartMessage")).toHaveLength(
            3,
        );

        recorder.sessionChanged(undefined);
        await settle();
        await settle();

        expect(await count(captureExpected, {})).toBe(before.expected + 2);
        expect(await count(captureStarted, { encoder: "webcodecs" })).toBe(before.webcodecs + 1);
        expect(await count(captureStarted, { encoder: "none" })).toBe(before.none + 1);
        expect(await count(captureFailed, { reason: "no_encoder" })).toBe(before.noEncoder + 1);
        expect(await count(captureFailed, { reason: "other" })).toBe(before.other + 1);
        expect(await count(manifestsWritten, { mode: "egress" })).toBe(before.egress + 1);
        expect(await count(manifestsWritten, { mode: "browser" })).toBe(before.browser + 1);
    });
});

describe("tokenSigner", () => {
    it("signs ES256 tokens with the claims the gateway checks, for about two minutes", async () => {
        const { privateKey, publicKey } = await generateKeyPair("ES256", { extractable: true });
        const sign = tokenSigner(await exportPKCS8(privateKey));

        const token = await sign({ speaker: "uuid-a", trackId: "track-123", folder: "auto-recordings/w/r/d/m" });

        const { payload, protectedHeader } = await jwtVerify(token, publicKey);
        expect(protectedHeader.alg).toBe("ES256");
        expect(payload).toMatchObject({ sub: "uuid-a", trk: "track-123", fld: "auto-recordings/w/r/d/m" });
        expect((payload.exp ?? 0) - (payload.iat ?? 0)).toBe(120);
    });
});
