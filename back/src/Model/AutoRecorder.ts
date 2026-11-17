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
import {
    LIVEKIT_RECORDING_S3_ACCESS_KEY,
    LIVEKIT_RECORDING_S3_BUCKET,
    LIVEKIT_RECORDING_S3_ENDPOINT,
    LIVEKIT_RECORDING_S3_REGION,
    LIVEKIT_RECORDING_S3_SECRET_KEY,
} from "../Enum/EnvironmentVariable";
import type { ICommunicationSpace } from "./Interfaces/ICommunicationSpace";
import {
    type BrowserAudioCapture,
    browserAudioCaptureFromEnv,
    capturedStartMs,
    recordingsS3,
} from "./BrowserAudioCapture";
import type { EgressFile, IAutoRecordableState, ICommunicationState } from "./Interfaces/ICommunicationState";
import type { ICommunicationStrategy } from "./Interfaces/ICommunicationStrategy";
import type { OpenedSession } from "./SessionAnalytics";

/** Where the automatic recordings go in the LiveKit recordings bucket, apart from the recordings users start. */
const FOLDER = "auto-recordings";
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

const writeManifestToBucket =
    (bucket: string | undefined): ManifestWriter =>
    async (key, manifest) => {
        await recordingsS3().send(
            new PutObjectCommand({
                Bucket: bucket,
                Key: key,
                Body: JSON.stringify(manifest, null, 2),
                ContentType: "application/json",
            }),
        );
    };

/** A path segment any bucket takes. */
const segment = (value: string): string => value.replace(/[^A-Za-z0-9._-]+/g, "_").slice(0, 100) || "_";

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

type TrackRecording = EgressRecording | BrowserRecording;

/** A microphone copied by a LiveKit track egress. */
type EgressRecording = {
    via: "egress";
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
    via: "browser";
    trackId: string;
    spaceUserId: string;
    speaker: string;
    language: string;
    noiseSuppression: string;
    requestedAtMs: number;
    stoppedAtMs?: number;
};

type Meeting = { session: OpenedSession; folder: string; recordings: TrackRecording[] };

export type AutoRecorderDependencies = {
    /** The LiveKit recordings bucket is set: whether this back can record at all. */
    backRecords?: boolean;
    writeManifest?: ManifestWriter;
    nowMs?: () => number;
    /** How long after a meeting the manifest is written: the egresses need that long to report their files. */
    manifestDelayMs?: number;
    /** Capture in the browsers rather than with LiveKit egresses. Defaults to the environment's (AUDIO_CAPTURE_*). */
    capture?: BrowserAudioCapture | null;
};

/**
 * Records every microphone of a meeting, each to its own file, when the world's LiveKit settings say so (see
 * `decide`). Independent of the recording a user starts (RecordingManager): neither starts nor stops the other.
 *
 * A meeting is a session as the analytics count it — a bubble or a meeting area with at least two people — so its
 * files go under the id of its meeting.ended row. Each client tells which publication is its microphone; one track
 * egress per publication copies the Opus packets to `auto-recordings/<world>/<room>/<date>/<meeting>/<user uuid>-<ms>.ogg`, and a
 * muted microphone becomes silence, so every file keeps the meeting's timeline. When the meeting ends, a
 * `manifest.json` next to the files says who spoke when, in which language and through which noise suppression.
 */
export class AutoRecorder {
    private enabled = false;
    private readonly microphones = new Map<string, Microphone>();
    private meeting: Meeting | undefined;
    /** The space's open session, recorded or not: it may open before the world has answered (see `decide`). */
    private session: OpenedSession | undefined;
    /** What each member's microphone is being recorded to, now. */
    private readonly recordings = new Map<string, TrackRecording>();
    /** The LiveKit recordings bucket is set: only such a back asks whether a space is recorded, there is nowhere to write otherwise. */
    public readonly backRecords: boolean;
    private readonly writeManifest: ManifestWriter;
    private readonly nowMs: () => number;
    private readonly manifestDelayMs: number;
    private readonly capture: BrowserAudioCapture | undefined;

    constructor(
        private readonly space: Pick<ICommunicationSpace, "world" | "getSpaceName" | "dispatchPrivateEvent">,
        private readonly currentState: () => ICommunicationState<ICommunicationStrategy>,
        dependencies: AutoRecorderDependencies = {},
    ) {
        this.capture =
            dependencies.capture === undefined ? browserAudioCaptureFromEnv() : (dependencies.capture ?? undefined);
        this.backRecords = dependencies.backRecords ?? (!!this.capture || !!LIVEKIT_RECORDING_S3_BUCKET);
        this.writeManifest =
            dependencies.writeManifest ?? writeManifestToBucket(this.capture?.bucket ?? LIVEKIT_RECORDING_S3_BUCKET);
        this.nowMs = dependencies.nowMs ?? Date.now;
        // The browsers send their last batches once told to stop, and the recorder needs up to 30 s more to finish.
        this.manifestDelayMs = dependencies.manifestDelayMs ?? (this.capture ? 90_000 : 30_000);
    }

    /**
     * Read by the transition policy: a space recorded by LiveKit egresses stays on LiveKit. A space captured in the
     * browsers does not care about the transport.
     */
    public get isEnabled(): boolean {
        return this.enabled && !this.capture;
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
        if (!this.capture) {
            return;
        }
        this.microphones.set(user.spaceUserId, { user, trackSid: "", language: "", noiseSuppression: "" });
        this.record(user.spaceUserId);
    }

    /** The member's browser started the capture the back asked for. */
    public audioCaptureStarted(spaceUserId: string, message: AudioCaptureStartedMessage): void {
        const recording = this.recordings.get(spaceUserId);
        if (recording?.via === "browser" && recording.trackId === message.trackId) {
            recording.language = message.language;
            recording.noiseSuppression = message.noiseSuppression;
        }
    }

    /** The member's browser lost the gateway and needs a fresh token to reconnect. */
    public audioCaptureTokenRequested(spaceUserId: string, message: AudioCaptureTokenRequestMessage): void {
        const recording = this.recordings.get(spaceUserId);
        if (recording?.via === "browser" && recording.trackId === message.trackId && this.meeting) {
            this.sendCaptureStart(recording, this.meeting.folder);
        }
    }

    public microphonePublished(user: SpaceUser, message: MicrophoneTrackPublishedMessage): void {
        if (!this.enabled || this.capture) {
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
        this.meeting = {
            session,
            folder: [FOLDER, segment(this.space.world), roomSegment(session.roomId), date, session.eventId].join("/"),
            recordings: [],
        };
        for (const spaceUserId of this.microphones.keys()) {
            this.record(spaceUserId);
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
        this.meeting = undefined;
        const endedAtMs = this.nowMs();
        setTimeout(() => {
            this.writeManifestOf(meeting, endedAtMs).catch((error) => {
                console.error(`Could not write the manifest of meeting ${meeting.folder}:`, error);
                Sentry.captureException(error);
            });
        }, this.manifestDelayMs);
    }

    private record(spaceUserId: string): void {
        const meeting = this.meeting;
        const microphone = this.microphones.get(spaceUserId);
        if (!meeting || !microphone) {
            return;
        }
        if (this.capture) {
            if (this.recordings.has(spaceUserId)) {
                return;
            }
            const recording: BrowserRecording = {
                via: "browser",
                trackId: crypto.randomUUID(),
                spaceUserId,
                speaker: microphone.user.uuid,
                language: "",
                noiseSuppression: "",
                requestedAtMs: this.nowMs(),
            };
            meeting.recordings.push(recording);
            this.recordings.set(spaceUserId, recording);
            this.sendCaptureStart(recording, meeting.folder);
            return;
        }
        const current = this.recordings.get(spaceUserId);
        if (current?.via === "egress" && current.trackSid === microphone.trackSid) {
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
            via: "egress",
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
        if (recording.via === "browser") {
            this.dispatch(spaceUserId, {
                $case: "audioCaptureStopMessage",
                audioCaptureStopMessage: { trackId: recording.trackId },
            });
            return;
        }
        this.stopEgress(recording);
    }

    private sendCaptureStart(recording: BrowserRecording, folder: string): void {
        const capture = this.capture;
        if (!capture) {
            return;
        }
        capture
            .sign({ speaker: segment(recording.speaker), trackId: recording.trackId, folder })
            .then((token) => {
                if (this.recordings.get(recording.spaceUserId) !== recording) {
                    return; // Stopped while signing.
                }
                this.dispatch(recording.spaceUserId, {
                    $case: "audioCaptureStartMessage",
                    audioCaptureStartMessage: { gatewayUrl: capture.gatewayUrl, trackId: recording.trackId, token },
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

    private stopEgress(recording: EgressRecording): void {
        if (!recording.egressId) {
            return;
        }
        // Often already over: the egress ends by itself with its track, and the room with the meeting.
        recording.state.stopEgress(recording.egressId).catch((error) => {
            console.debug(`Egress ${recording.egressId} was not stopped (it may have ended already):`, error);
        });
    }

    private async writeManifestOf(meeting: Meeting, endedAtMs: number): Promise<void> {
        if (this.capture) {
            return this.writeCapturedManifestOf(meeting, endedAtMs, this.capture);
        }
        const recorded = meeting.recordings.filter(
            (recording): recording is EgressRecording & { egressId: string } =>
                recording.via === "egress" && recording.egressId !== undefined,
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
    }

    /** Same manifest as with the egresses, from the tracks the audio recorder wrote (their .json sidecars). */
    private async writeCapturedManifestOf(
        meeting: Meeting,
        endedAtMs: number,
        capture: BrowserAudioCapture,
    ): Promise<void> {
        const requested = new Map(
            meeting.recordings.flatMap((recording) =>
                recording.via === "browser" ? [[recording.trackId, recording]] : [],
            ),
        );
        const tracks = (await capture.readTracks(meeting.folder)).filter((track) => requested.has(track.trackId));
        if (tracks.length === 0) {
            return;
        }
        const iso = (ms: number) => new Date(ms).toISOString();
        await this.writeManifest(`${meeting.folder}/manifest.json`, {
            meetingId: meeting.session.eventId,
            world: this.space.world,
            room: meeting.session.roomId,
            kind: meeting.session.kind,
            startedAt: iso(meeting.session.openedAtMs),
            endedAt: iso(endedAtMs),
            capture: "browser",
            tracks: tracks.map((track) => {
                const recording = requested.get(track.trackId);
                const startedAtMs = capturedStartMs(track);
                return {
                    file: track.file,
                    speaker: recording?.speaker ?? track.speaker,
                    trackId: track.trackId,
                    codec: "opus",
                    language: recording?.language ?? "",
                    noiseSuppression: recording?.noiseSuppression ?? "",
                    startedAt: iso(startedAtMs),
                    offsetSeconds: (startedAtMs - meeting.session.openedAtMs) / 1000,
                    durationSeconds: track.sampleCount / track.sampleRate,
                    lostSeconds: track.lostSamples.reduce((sum, [from, to]) => sum + to - from, 0) / track.sampleRate,
                    clockUncertaintyMs: track.clock?.uncertaintyMs ?? null,
                    timesFromEgress: false,
                };
            }),
        });
    }
}
