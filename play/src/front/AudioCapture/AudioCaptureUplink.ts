import { AudioIngest } from "@workadventure/messages";

/** The part of a WebSocket the uplink uses, so tests can drive it. */
export type UplinkSocket = Pick<
    WebSocket,
    "readyState" | "bufferedAmount" | "binaryType" | "send" | "close" | "onopen" | "onmessage" | "onclose"
>;

export type UplinkOptions = {
    gatewayUrl: string;
    trackId: string;
    preSkip: number;
    /** "webcodecs" or "wasm": told to the gateway in Hello. */
    encoder: string;
    /** A fresh token is needed to reconnect: the back answers through `setToken`. */
    requestToken: () => void;
    openSocket?: (url: string) => UplinkSocket;
    /** Batches kept unacknowledged (10 per second); past it, new audio is dropped and declared as a gap. */
    maxUnacked?: number;
    /**
     * A clock fit point: performance.now() and the track's sample counter at the same instant, or undefined while the
     * counter stands still.
     */
    clockNow: () => { perfNowMs: number; sampleIndex: number } | undefined;
    /** The capture's own figures (encoder, voice activity detection), sent in End. */
    encodeStats?: () => Partial<AudioIngest.CaptureStats>;
    /** Called once when no gateway acknowledged the track `unreachableAfterMs` after the first connection. */
    onUnreachable: () => void;
    unreachableAfterMs?: number;
    onStopped: (reason: string) => void;
};

const OPEN = 1;
const PING_EVERY_MS = 10_000;
const RECONNECT_DELAY_MS = 2_000;
/** Without an answer to a token request for this long, ask again: the pusher connection may have been down too. */
const TOKEN_RETRY_MS = 10_000;
/** Stop handing batches to the socket above this, until it drained below the low mark (LiveKit's 1 MiB / 64 KiB). */
const HIGH_WATER_BYTES = 1024 * 1024;
const LOW_WATER_BYTES = 64 * 1024;
/**
 * Five minutes of batches. The gateway's Redis stream keeps about 4000 entries per track (audio-capture/CONTRACT.md,
 * section 5): a longer catch-up would push out audio the recorder has not copied yet.
 */
const DEFAULT_MAX_UNACKED = 3000;
const PACKET_SAMPLES = 960;

/**
 * The browser side of audio-capture/CONTRACT.md for one track: numbers the batches, keeps them until acknowledged,
 * replays them after a reconnection, pings for the clock, and ends with End once everything is durable.
 * No timer drives the sending (background tabs throttle them): batches go out as the worklet produces them, as long
 * as the socket keeps up (`bufferedAmount`). When the buffer is full, new audio is dropped rather than numbered: the
 * next batch comes with a later `firstSampleIndex`, which the recorder writes as a gap.
 */
export class AudioCaptureUplink {
    private socket: UplinkSocket | undefined;
    private ready = false;
    private nextSeq = 1;
    private readonly unacked = new Map<number, Uint8Array>();
    /** Highest seq handed to the current socket. */
    private sentUpTo = 0;
    /** Highest seq ever handed to a socket: sending one at or below it again is a resend. */
    private everSentUpTo = 0;
    private congested = false;
    private resentBatches = 0;
    private droppedSamples = 0;
    private token: string | undefined;
    private ending = false;
    private endSent = false;
    private stopped = false;
    private lastPingMs = -Infinity;
    private reconnectTimer: ReturnType<typeof setTimeout> | undefined;
    private unreachableTimer: ReturnType<typeof setTimeout> | undefined;

    constructor(private readonly options: UplinkOptions) {}

    /** Connects with this token, or reconnects with a fresh one after a cut. */
    public setToken(token: string): void {
        this.token = token;
        clearTimeout(this.reconnectTimer);
        if (!this.socket && !this.stopped) {
            this.connect();
        }
    }

    public sendFrames(firstSampleIndex: number, opus: Uint8Array[]): void {
        this.queue({ firstSampleIndex, opus, silence: false, sampleCount: 0 }, opus.length * PACKET_SAMPLES);
    }

    /** `sampleCount` samples of silence, without a packet: the recorder writes Opus silence in their place. */
    public sendSilence(firstSampleIndex: number, sampleCount: number): void {
        this.queue({ firstSampleIndex, opus: [], silence: true, sampleCount }, sampleCount);
    }

    private queue(frames: Omit<AudioIngest.AudioFrames, "seq">, samples: number): void {
        if (this.stopped || this.ending) {
            return;
        }
        if (this.unacked.size >= (this.options.maxUnacked ?? DEFAULT_MAX_UNACKED)) {
            // The gateway has been gone too long: keep what is buffered, give up this audio.
            this.droppedSamples += samples;
            return;
        }
        const seq = this.nextSeq++;
        this.unacked.set(
            seq,
            AudioIngest.AudioClientMessage.encode({
                message: { $case: "frames", frames: { seq, ...frames } },
            }).finish(),
        );
        this.flush();
        if (this.ready) {
            this.pingIfDue();
        }
    }

    /** No batch will follow: sends End once the gateway has everything, then waits for its Stop. */
    public end(): void {
        if (this.stopped) {
            return;
        }
        this.ending = true;
        this.sendEndIfDone();
    }

    /** Leaves now, whatever is unacknowledged. */
    public stop(reason: string): void {
        if (this.stopped) {
            return;
        }
        this.stopped = true;
        clearTimeout(this.reconnectTimer);
        clearTimeout(this.unreachableTimer);
        const socket = this.socket;
        this.socket = undefined;
        socket?.close();
        this.options.onStopped(reason);
    }

    public get pendingBatches(): number {
        return this.unacked.size;
    }

    public get stats(): AudioIngest.CaptureStats {
        return {
            encodeMsPerSecondP50: 0,
            encodeMsPerSecondP95: 0,
            vad: false,
            heardSamples: 0,
            voicedSamples: 0,
            vadMsPerSecond: 0,
            ...this.options.encodeStats?.(),
            resentBatches: this.resentBatches,
            droppedSamples: this.droppedSamples,
        };
    }

    /** Hands the socket the unacknowledged batches it has not had yet, while it keeps up. */
    private flush(): void {
        const socket = this.socket;
        if (!this.ready || !socket) {
            return;
        }
        if (this.congested && socket.bufferedAmount > LOW_WATER_BYTES) {
            return;
        }
        this.congested = false;
        for (const [seq, bytes] of this.unacked) {
            if (seq <= this.sentUpTo) {
                continue;
            }
            if (socket.bufferedAmount > HIGH_WATER_BYTES) {
                this.congested = true;
                return;
            }
            socket.send(bytes);
            this.sentUpTo = seq;
            if (seq <= this.everSentUpTo) {
                this.resentBatches++;
            } else {
                this.everSentUpTo = seq;
            }
        }
    }

    private connect(): void {
        const token = this.token;
        if (!token) {
            return;
        }
        this.token = undefined; // One Hello per token: a reconnection asks for a new one.
        if (this.everSentUpTo === 0 && !this.unreachableTimer) {
            this.unreachableTimer = setTimeout(() => {
                if (!this.ready && !this.stopped) {
                    this.options.onUnreachable();
                }
            }, this.options.unreachableAfterMs ?? 30_000);
        }
        const socket = (this.options.openSocket ?? ((url) => new WebSocket(url)))(this.options.gatewayUrl);
        socket.binaryType = "arraybuffer";
        this.socket = socket;
        this.ready = false;
        this.endSent = false;
        socket.onopen = () => {
            socket.send(
                AudioIngest.AudioClientMessage.encode({
                    message: {
                        $case: "hello",
                        hello: {
                            token,
                            trackId: this.options.trackId,
                            sampleRate: 48000,
                            preSkip: this.options.preSkip,
                            encoder: this.options.encoder,
                        },
                    },
                }).finish(),
            );
        };
        socket.onmessage = (event) => {
            if (event.data instanceof ArrayBuffer) {
                this.handle(AudioIngest.AudioServerMessage.decode(new Uint8Array(event.data)));
            }
        };
        socket.onclose = () => {
            if (this.socket !== socket || this.stopped) {
                return;
            }
            this.socket = undefined;
            this.ready = false;
            this.reconnectTimer = setTimeout(() => this.askToken(), RECONNECT_DELAY_MS);
        };
    }

    /** Until `setToken` or `stop`: neither the request nor its answer is sent again by the pusher connection. */
    private askToken(): void {
        this.reconnectTimer = setTimeout(() => this.askToken(), TOKEN_RETRY_MS);
        this.options.requestToken();
    }

    private handle(message: AudioIngest.AudioServerMessage): void {
        const content = message.message;
        switch (content?.$case) {
            case "ack": {
                for (const seq of [...this.unacked.keys()]) {
                    if (seq > content.ack.seq) break;
                    this.unacked.delete(seq);
                }
                if (!this.ready) {
                    // The first ack of a connection: resend from what the gateway has.
                    clearTimeout(this.unreachableTimer);
                    this.ready = true;
                    this.congested = false;
                    this.sentUpTo = content.ack.seq;
                }
                this.flush();
                this.sendEndIfDone();
                break;
            }
            case "pong": {
                const clock = this.options.clockNow();
                if (!clock) {
                    break;
                }
                const rttMs = performance.now() - content.pong.clientPerfNowMs;
                const serverOffsetMs = content.pong.serverTimeMs - (content.pong.clientPerfNowMs + rttMs / 2);
                this.send({
                    $case: "sync",
                    sync: { sampleIndex: clock.sampleIndex, clientPerfNowMs: clock.perfNowMs, serverOffsetMs, rttMs },
                });
                break;
            }
            case "stop": {
                this.stop(AudioIngest.stop_ReasonToJSON(content.stop.reason));
                break;
            }
        }
    }

    private pingIfDue(): void {
        const now = performance.now();
        if (now - this.lastPingMs >= PING_EVERY_MS) {
            this.lastPingMs = now;
            this.send({ $case: "ping", ping: { clientPerfNowMs: now } });
        }
    }

    private sendEndIfDone(): void {
        if (this.ending && !this.endSent && this.ready && this.unacked.size === 0) {
            this.endSent = true;
            this.send({ $case: "end", end: { lastSeq: this.nextSeq - 1, stats: this.stats } });
        }
    }

    private send(message: AudioIngest.AudioClientMessage["message"]): void {
        if (this.socket?.readyState === OPEN) {
            this.socket.send(AudioIngest.AudioClientMessage.encode({ message }).finish());
        }
    }
}
