import * as Sentry from "@sentry/node";
import { PutObjectCommand } from "@aws-sdk/client-s3";
import type {
    PrivateEvent,
    AudioCaptureStartedMessage,
    AudioCaptureTokenRequestMessage,
    MicrophoneTrackPublishedMessage,
    SpaceUser,
} from "@workadventure/messages";
import { S3Upload } from "livekit-server-sdk";
import type { EnvironmentVariables } from "../Enum/EnvironmentVariableValidator";
import {
    AUTO_RECORDING_CAPTURE,
    LIVEKIT_RECORDING_S3_ACCESS_KEY,
    LIVEKIT_RECORDING_S3_BUCKET,
    LIVEKIT_RECORDING_S3_ENDPOINT,
    LIVEKIT_RECORDING_S3_REGION,
    LIVEKIT_RECORDING_S3_SECRET_KEY,
} from "../Enum/EnvironmentVariable";
import { autoRecordingMetrics, encoderLabel, failureLabel } from "../Services/AutoRecordingMetrics";
import type { ICommunicationSpace } from "./Interfaces/ICommunicationSpace";
import {
    type BrowserAudioCapture,
    type CapturedTrack,
    browserAudioCaptureFromEnv,
    capturedStartMs,
    recordingsS3,
} from "./BrowserAudioCapture";
import type { EgressFile, IAutoRecordableState, ICommunicationState } from "./Interfaces/ICommunicationState";
import type { ICommunicationStrategy } from "./Interfaces/ICommunicationStrategy";
import type { OpenedSession } from "./SessionAnalytics";

/** Where the automatic recordings go in the LiveKit recordings bucket, apart from the recordings users start. */
const FOLDER = "auto-recordings";
/** In `both`, where the browsers' copy goes, so the two recordings of a meeting can be compared folder by folder. */
const BROWSER_FOLDER_IN_BOTH = "auto-recordings-browser";
/** The S3 of the LiveKit recordings. */
const bucketUpload = (): S3Upload =>
    new S3Upload({
        endpoint: LIVEKIT_RECORDING_S3_ENDPOINT,
        accessKey: LIVEKIT_RECORDING_S3_ACCESS_KEY,
        secret: LIVEKIT_RECORDING_S3_SECRET_KEY,
        region: LIVEKIT_RECORDING_S3_REGION,
        bucket: LIVEKIT_RECORDING_S3_BUCKET,
        forcePathStyle: true,
    });

export type ManifestWriter = (key: string, manifest: object) => Promise<void>;

const writeManifestToBucket: ManifestWriter = async (key, manifest) => {
    await recordingsS3().send(
        new PutObjectCommand({
            Bucket: LIVEKIT_RECORDING_S3_BUCKET,
            Key: key,
            Body: JSON.stringify(manifest, null, 2),
            ContentType: "application/json",
        }),
    );
};

/** A path segment any bucket takes. */
const segment = (value: string): string => value.replace(/[^A-Za-z0-9._-]+/g, "_").slice(0, 100) || "_";

/** The speaker as the audio gateway takes it in a token (`sub`): no dot. */
const captureSpeaker = (uuid: string): string => segment(uuid).replaceAll(".", "_");

/** The last segment of the room URL: the room's slug, or its map file. */
const roomSegment = (playUri: string): string => {
    try {
        return segment(new URL(playUri).pathname.split("/").filter(Boolean).pop() ?? "");
    } catch {
        return "_";
    }
};

const isAutoRecordable = (
    state: ICommunicationState<ICommunicationStrategy>,
): state is IAutoRecordableState & ICommunicationState<ICommunicationStrategy> => "startTrackEgress" in state;

/** Only conversations are recorded: a broadcast is one voice heard by many. */
const RECORDED_KINDS = new Set<string>(["bubble", "area"]);

type Microphone = { user: SpaceUser; trackSid: string; language: string; noiseSuppression: string };

/** A microphone copied by a LiveKit track egress. */
type EgressRecording = {
    file: string;
    speaker: string;
    trackSid: string;
    language: string;
    noiseSuppression: string;
    requestedAtMs: number;
    stoppedAtMs?: number;
    egressId?: string;
    state: IAutoRecordableState;
};

/** A microphone the member's own browser captures and streams to the audio gateway (see BrowserAudioCapture). */
type BrowserRecording = {
    trackId: string;
    spaceUserId: string;
    speaker: string;
    requestedAtMs: number;
    /** What the browser answered (AudioCaptureStartedMessage); absent if it never did. */
    started?: AudioCaptureStartedMessage;
};

type Meeting = {
    session: OpenedSession;
    /** Where the egresses write, in `egress` and `both`. */
    folder: string;
    recordings: EgressRecording[];
    /** Where the browsers write (the `fld` of their tokens), in `browser` and `both`. */
    captureFolder: string;
    captures: BrowserRecording[];
};

export type AutoRecorderDependencies = {
    /** The LiveKit recordings bucket is set: whether this back can record at all. */
    backRecords?: boolean;
    writeManifest?: ManifestWriter;
    nowMs?: () => number;
    /** How long after a meeting the egress manifest is written: the egresses need that long to report their files. */
    manifestDelayMs?: number;
    /**
     * How long after a meeting the browser manifest is written. A tab closed without End is only finalized after the
     * recorder's TRACK_IDLE_TIMEOUT_SECONDS (120 s by default), plus up to 30 s of writing: raise the two together.
     */
    captureManifestDelayMs?: number;
    /** Who records the microphones: LiveKit track egresses, the members' browsers, or both. Defaults to the env's. */
    mode?: EnvironmentVariables["AUTO_RECORDING_CAPTURE"];
    /** The gateway tokens and the recorder's files. Defaults to the environment's (AUDIO_CAPTURE_*). */
    capture?: BrowserAudioCapture;
};

/**
 * Records every microphone of a meeting, each to its own file, when the world's LiveKit settings say so (see
 * `decide`). Independent of the recording a user starts (RecordingManager): neither starts nor stops the other.
 *
 * A meeting is a session as the analytics count it — a bubble or a meeting area with at least two people — so its
 * files go under the id of its meeting.ended row, `auto-recordings/<world>/<room>/<date>/<meeting>/<user uuid>-<ms>.ogg`,
 * and every file keeps the meeting's timeline (a muted microphone becomes silence). When the meeting ends, a
 * `manifest.json` next to the files says who spoke when, in which language and through which noise suppression.
 *
 * AUTO_RECORDING_CAPTURE says who records:
 * - `egress`: each client names its microphone publication and one LiveKit track egress copies it. The space stays on
 *   LiveKit (see TransitionPolicy).
 * - `browser`: the back asks every member's browser to capture its microphone and stream it to the audio gateway
 *   (audio-capture/CONTRACT.md); the audio recorder writes the files. Works in P2P.
 * - `both`: the two at once, the browsers under `auto-recordings-browser/` with a manifest of their own.
 */
export class AutoRecorder {
    private enabled = false;
    private readonly microphones = new Map<string, Microphone>();
    private meeting: Meeting | undefined;
    /** The space's open session, recorded or not: it may open before the world has answered (see `decide`). */
    private session: OpenedSession | undefined;
    /** What each member's microphone is being recorded to by an egress, now. */
    private readonly recordings = new Map<string, EgressRecording>();
    /** What each member's browser is capturing, now. */
    private readonly captures = new Map<string, BrowserRecording>();
    /** The LiveKit recordings bucket is set: only such a back asks whether a space is recorded, there is nowhere to write otherwise. */
    public readonly backRecords: boolean;
    private readonly writeManifest: ManifestWriter;
    private readonly nowMs: () => number;
    private readonly manifestDelayMs: number;
    private readonly captureManifestDelayMs: number;
    private readonly egress: boolean;
    private readonly capture: BrowserAudioCapture | undefined;

    constructor(
        private readonly space: Pick<
            ICommunicationSpace,
            "world" | "getSpaceName" | "dispatchPrivateEvent" | "getUsersInFilter"
        >,
        private readonly currentState: () => ICommunicationState<ICommunicationStrategy>,
        dependencies: AutoRecorderDependencies = {},
    ) {
        const mode = dependencies.mode ?? AUTO_RECORDING_CAPTURE;
        this.egress = mode !== "browser";
        this.capture = mode === "egress" ? undefined : (dependencies.capture ?? browserAudioCaptureFromEnv());
        this.backRecords = dependencies.backRecords ?? !!LIVEKIT_RECORDING_S3_BUCKET;
        this.writeManifest = dependencies.writeManifest ?? writeManifestToBucket;
        this.nowMs = dependencies.nowMs ?? Date.now;
        this.manifestDelayMs = dependencies.manifestDelayMs ?? 30_000;
        this.captureManifestDelayMs = dependencies.captureManifestDelayMs ?? 180_000;
    }

    /**
     * Read by the transition policy: a space recorded by LiveKit egresses stays on LiveKit. A space only captured in
     * the browsers does not care about the transport.
     */
    public get isEnabled(): boolean {
        return this.enabled && this.egress;
    }

    /**
     * Whether the world records this space, decided once, at the space's first join, before the transport is chosen
     * (see `CommunicationManager.askWorldSettings`): turning the recording off means kicking everyone out of the room.
     */
    public decide(worldRecorded: boolean): void {
        this.enabled = this.backRecords && worldRecorded;
        // The meeting opens with the second arrival, which may come while the admin is being asked.
        if (this.session && !this.meeting) {
            this.open(this.session);
        }
    }

    /** A member joined: with the browser capture, every member is captured, P2P or not, microphone on or off. */
    public userJoined(user: SpaceUser): void {
        this.startCapture(user);
    }

    /**
     * The member's browser started the capture the back asked for, said it cannot (`encoder: "none"`), or, later, that
     * the capture failed (`failure`, same trackId).
     */
    public audioCaptureStarted(spaceUserId: string, message: AudioCaptureStartedMessage): void {
        const capture = this.captures.get(spaceUserId);
        if (capture?.trackId !== message.trackId) {
            return;
        }
        if (message.failure) {
            autoRecordingMetrics.captureFailed.inc({ reason: failureLabel(message.failure) });
        }
        if (!capture.started) {
            capture.started = message;
            autoRecordingMetrics.captureStarted.inc({ encoder: encoderLabel(message.encoder) });
        }
    }

    /** The member's browser lost the gateway and needs a fresh token for its own track to reconnect. */
    public audioCaptureTokenRequested(spaceUserId: string, message: AudioCaptureTokenRequestMessage): void {
        const capture = this.captures.get(spaceUserId);
        if (capture?.trackId === message.trackId && this.meeting) {
            this.sendCaptureStart(capture, this.meeting.captureFolder);
        }
    }

    public microphonePublished(user: SpaceUser, message: MicrophoneTrackPublishedMessage): void {
        if (!this.enabled || !this.egress) {
            return;
        }
        this.microphones.set(user.spaceUserId, {
            user,
            trackSid: message.trackSid,
            language: message.language,
            noiseSuppression: message.noiseSuppression,
        });
        this.record(user.spaceUserId);
    }

    public userLeft(spaceUserId: string): void {
        this.microphones.delete(spaceUserId);
        this.stop(spaceUserId);
        this.stopCapture(spaceUserId);
    }

    public sessionChanged(session: OpenedSession | undefined): void {
        this.session = session;
        if (session) {
            this.open(session);
        } else {
            this.close();
        }
    }

    private open(session: OpenedSession): void {
        if (!this.enabled || !RECORDED_KINDS.has(session.kind)) {
            return;
        }
        const date = new Date(session.openedAtMs).toISOString().slice(0, 10);
        const path = [segment(this.space.world), roomSegment(session.roomId), date, session.eventId];
        this.meeting = {
            session,
            folder: [FOLDER, ...path].join("/"),
            recordings: [],
            captureFolder: [this.egress ? BROWSER_FOLDER_IN_BOTH : FOLDER, ...path].join("/"),
            captures: [],
        };
        for (const spaceUserId of this.microphones.keys()) {
            this.record(spaceUserId);
        }
        // The members the space announced (handleUserAdded), the same set userJoined sees.
        for (const user of this.space.getUsersInFilter()) {
            this.startCapture(user);
        }
    }

    private close(): void {
        const meeting = this.meeting;
        if (!meeting) {
            return;
        }
        for (const spaceUserId of [...this.recordings.keys()]) {
            this.stop(spaceUserId);
        }
        for (const spaceUserId of [...this.captures.keys()]) {
            this.stopCapture(spaceUserId);
        }
        this.meeting = undefined;
        const endedAtMs = this.nowMs();
        const later = (delayMs: number, write: () => Promise<void>, folder: string) =>
            setTimeout(() => {
                write().catch((error) => {
                    console.error(`Could not write the manifest of meeting ${folder}:`, error);
                    Sentry.captureException(error);
                });
            }, delayMs);
        if (meeting.recordings.length > 0) {
            later(this.manifestDelayMs, () => this.writeManifestOf(meeting, endedAtMs), meeting.folder);
        }
        const capture = this.capture;
        if (capture && meeting.captures.length > 0) {
            later(
                this.captureManifestDelayMs,
                () => this.writeCaptureManifestOf(meeting, endedAtMs, capture),
                meeting.captureFolder,
            );
        }
    }

    private record(spaceUserId: string): void {
        const meeting = this.meeting;
        const microphone = this.microphones.get(spaceUserId);
        if (!meeting || !microphone || this.recordings.get(spaceUserId)?.trackSid === microphone.trackSid) {
            return;
        }
        // A new publication (a reconnection): the egress of the previous one ended with its track.
        this.stop(spaceUserId);
        const state = this.currentState();
        if (!isAutoRecordable(state)) {
            return;
        }
        const requestedAtMs = this.nowMs();
        const speaker = microphone.user.uuid;
        const recording: EgressRecording = {
            file: `${meeting.folder}/${segment(speaker)}-${requestedAtMs}.ogg`,
            speaker,
            trackSid: microphone.trackSid,
            language: microphone.language,
            noiseSuppression: microphone.noiseSuppression,
            requestedAtMs,
            state,
        };
        meeting.recordings.push(recording);
        this.recordings.set(spaceUserId, recording);
        state.startTrackEgress(spaceUserId, microphone.trackSid, recording.file, bucketUpload()).then(
            (egressId) => {
                recording.egressId = egressId;
                if (recording.stoppedAtMs !== undefined) {
                    // Stopped while it was starting: now it has an id to stop.
                    this.stopEgress(recording);
                }
            },
            (error) => {
                // Best effort: the meeting goes on, unrecorded for this microphone.
                console.warn(
                    `Could not record the microphone of ${spaceUserId} in ${this.space.getSpaceName()}:`,
                    error,
                );
                if (this.recordings.get(spaceUserId) === recording) {
                    this.recordings.delete(spaceUserId);
                }
            },
        );
    }

    private stop(spaceUserId: string): void {
        const recording = this.recordings.get(spaceUserId);
        if (!recording) {
            return;
        }
        this.recordings.delete(spaceUserId);
        recording.stoppedAtMs = this.nowMs();
        this.stopEgress(recording);
    }

    private stopEgress(recording: EgressRecording): void {
        if (!recording.egressId) {
            return;
        }
        // Often already over: the egress ends by itself with its track, and the room with the meeting.
        recording.state.stopEgress(recording.egressId).catch((error) => {
            console.debug(`Egress ${recording.egressId} was not stopped (it may have ended already):`, error);
        });
    }

    /** Every member is captured, P2P or not, microphone on or off. */
    private startCapture({ spaceUserId, uuid }: SpaceUser): void {
        const meeting = this.meeting;
        if (!this.capture || !meeting || this.captures.has(spaceUserId)) {
            return;
        }
        const capture: BrowserRecording = {
            trackId: crypto.randomUUID(),
            spaceUserId,
            speaker: uuid,
            requestedAtMs: this.nowMs(),
        };
        meeting.captures.push(capture);
        this.captures.set(spaceUserId, capture);
        autoRecordingMetrics.captureExpected.inc();
        this.sendCaptureStart(capture, meeting.captureFolder);
    }

    private stopCapture(spaceUserId: string): void {
        const capture = this.captures.get(spaceUserId);
        if (!capture) {
            return;
        }
        this.captures.delete(spaceUserId);
        this.dispatch(spaceUserId, {
            $case: "audioCaptureStopMessage",
            audioCaptureStopMessage: { trackId: capture.trackId },
        });
    }

    private sendCaptureStart(recording: BrowserRecording, folder: string): void {
        const capture = this.capture;
        if (!capture) {
            return;
        }
        capture
            .sign({ speaker: captureSpeaker(recording.speaker), trackId: recording.trackId, folder })
            .then((token) => {
                if (this.captures.get(recording.spaceUserId) !== recording) {
                    return; // Stopped while signing.
                }
                this.dispatch(recording.spaceUserId, {
                    $case: "audioCaptureStartMessage",
                    audioCaptureStartMessage: {
                        gatewayUrl: capture.gatewayUrl,
                        trackId: recording.trackId,
                        token,
                        vad: capture.vad,
                    },
                });
            })
            .catch((error) => {
                console.error(`Could not sign the audio capture token of ${recording.spaceUserId}:`, error);
                Sentry.captureException(error);
            });
    }

    /** A message from the server itself to one member: the sender is the receiver. */
    private dispatch(spaceUserId: string, event: NonNullable<NonNullable<PrivateEvent["spaceEvent"]>["event"]>): void {
        try {
            this.space.dispatchPrivateEvent({
                spaceName: this.space.getSpaceName(),
                receiverUserId: spaceUserId,
                senderUserId: spaceUserId,
                spaceEvent: { event },
            });
        } catch (error) {
            console.warn(`Could not send ${event.$case} to ${spaceUserId}:`, error);
        }
    }

    private async writeManifestOf(meeting: Meeting, endedAtMs: number): Promise<void> {
        const recorded = meeting.recordings.filter(
            (recording): recording is EgressRecording & { egressId: string } => recording.egressId !== undefined,
        );
        if (recorded.length === 0) {
            return;
        }
        const files = await Promise.all(
            recorded.map((recording) =>
                recording.state.getEgressFile(recording.egressId).catch((error): EgressFile | undefined => {
                    console.warn(`Could not read the file of egress ${recording.egressId}:`, error);
                    return undefined;
                }),
            ),
        );
        const iso = (ms: number) => new Date(ms).toISOString();
        await this.writeManifest(`${meeting.folder}/manifest.json`, {
            meetingId: meeting.session.eventId,
            world: this.space.world,
            room: meeting.session.roomId,
            kind: meeting.session.kind,
            startedAt: iso(meeting.session.openedAtMs),
            endedAt: iso(endedAtMs),
            tracks: recorded.map((recording, index) => {
                const file = files[index];
                // The egress's own start when it reported it: the first packet comes a second or two after the
                // request, and the speakers are only aligned on what each file really holds.
                const startedAtMs = file?.startedAtMs ?? recording.requestedAtMs;
                return {
                    file: recording.file,
                    speaker: recording.speaker,
                    egressId: recording.egressId,
                    trackSid: recording.trackSid,
                    codec: "opus",
                    language: recording.language,
                    noiseSuppression: recording.noiseSuppression,
                    startedAt: iso(startedAtMs),
                    offsetSeconds: (startedAtMs - meeting.session.openedAtMs) / 1000,
                    durationSeconds: file ? file.durationMs / 1000 : null,
                    timesFromEgress: file !== undefined,
                };
            }),
        });
        autoRecordingMetrics.manifestsWritten.inc({ mode: "egress" });
    }

    /**
     * The egress manifest's keys (`captureId` for `egressId`, `timesFromCapture` for `timesFromEgress`), from the
     * `.json` the audio recorder leaves next to each track, plus how each browser encoded. Every member asked to
     * capture is listed: one that never sent a file has no `file` and, if its browser could not capture at all,
     * `encoder: "none"`. A track resumed after the recorder had finalized it has several files, each with its entry.
     */
    private async writeCaptureManifestOf(
        meeting: Meeting,
        endedAtMs: number,
        capture: BrowserAudioCapture,
    ): Promise<void> {
        const tracks = (await capture.readTracks(meeting.captureFolder)).sort(
            (a, b) => capturedStartMs(a) - capturedStartMs(b),
        );
        const filesOf = (trackId: string): (CapturedTrack | undefined)[] => {
            const files = tracks.filter((track) => track.trackId === trackId);
            return files.length > 0 ? files : [undefined];
        };
        const iso = (ms: number) => new Date(ms).toISOString();
        await this.writeManifest(`${meeting.captureFolder}/manifest.json`, {
            meetingId: meeting.session.eventId,
            world: this.space.world,
            room: meeting.session.roomId,
            kind: meeting.session.kind,
            startedAt: iso(meeting.session.openedAtMs),
            endedAt: iso(endedAtMs),
            tracks: meeting.captures.flatMap((recording) =>
                filesOf(recording.trackId).map((track) => {
                    const startedAtMs = track ? capturedStartMs(track) : recording.requestedAtMs;
                    return {
                        file: track?.file ?? null,
                        speaker: recording.speaker,
                        captureId: recording.trackId,
                        trackSid: null,
                        codec: "opus",
                        language: recording.started?.language ?? "",
                        noiseSuppression: recording.started?.noiseSuppression ?? "",
                        startedAt: iso(startedAtMs),
                        offsetSeconds: (startedAtMs - meeting.session.openedAtMs) / 1000,
                        durationSeconds: track ? track.sampleCount / track.sampleRate : null,
                        timesFromCapture: track !== undefined,
                        encoder: track?.encoder ?? (recording.started?.encoder || "none"),
                        browser: recording.started?.browser || null,
                        stats: track?.stats ?? null,
                    };
                }),
            ),
        });
        autoRecordingMetrics.manifestsWritten.inc({ mode: "browser" });
    }
}
