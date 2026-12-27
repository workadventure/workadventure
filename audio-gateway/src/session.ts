// One WebSocket connection = one Session: the protocol state machine of CONTRACT.md §3, with no I/O of its own.
// Storage goes through AudioSink, the socket through Transport, so tests can drive it with fakes.
import { innerMessage, isWithinLimits, MAX_PRE_SKIP } from "@workadventure/audio-capture-shared";
import {
    AudioClientMessage,
    AudioFrames,
    AudioServerMessage,
    Stop_Reason,
    SyncPoint,
    type CaptureStats,
    type Hello,
} from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import type { Claims } from "./jwt";
import { ackLatency, batches, rejections, samples, sinkErrors, tracksOpened } from "./metrics";

/** Every Opus packet is 20 ms at 48 kHz (CONTRACT.md §3). */
const PACKET_SAMPLES = 960;

/** Where durable audio goes (Redis in production). Calls for one track must be applied in call order. */
export interface AudioSink {
    /** Records the track's metadata and returns the highest durable seq (0 if none). */
    hello(claims: Claims, preSkip: number, encoder: Encoder): Promise<number>;
    /**
     * Stores the batch if seq = last + 1. Returns the highest durable seq after the call, or -1 for a hole.
     * `frames` is the AudioFrames message as received (likewise the SyncPoint for sync).
     */
    append(trackId: string, seq: number, frames: Uint8Array): Promise<number>;
    /** Stores a SyncPoint with the track. */
    sync(trackId: string, syncPoint: Uint8Array): Promise<void>;
    /** Marks the track ended if every batch <= lastSeq is durable, keeping the client's stats. Returns false otherwise. */
    end(trackId: string, lastSeq: number, stats: CaptureStats | undefined): Promise<boolean>;
}

export interface Transport {
    send(message: Uint8Array): void;
    close(): void;
}

export interface SessionDeps {
    sink: AudioSink;
    transport: Transport;
    verify(token: string, trackId: string): Promise<Claims | null>;
    /** Called once the Hello is accepted; the registry stops any older session for the same track. */
    register(trackId: string, session: Session): void;
    unregister(trackId: string, session: Session): void;
    now?: () => number;
}

export type SinkOp = "hello" | "append" | "sync" | "end";

/** Hello.encoder, reduced to the known values: it ends up in a metric label. */
export type Encoder = "webcodecs" | "wasm" | "unknown";
function toEncoder(value: string): Encoder {
    return value === "webcodecs" || value === "wasm" ? value : "unknown";
}

/**
 * The bytes to store for a message, checked the way the recorder will read them. The decoder is more lenient than the
 * wire format (it stops at a tag 0, and a nested message may read past its own end), so a message it accepted can still
 * throw here.
 */
function storedBytes(raw: Uint8Array, message: AudioClientMessage["message"]): Uint8Array {
    if (message?.$case === "frames") {
        const frames = innerMessage(raw, 2);
        if (!isWithinLimits(AudioFrames.decode(frames))) throw new Error("frames out of the limits");
        return frames;
    }
    if (message?.$case === "sync") {
        const syncPoint = innerMessage(raw, 4);
        SyncPoint.decode(syncPoint);
        return syncPoint;
    }
    return new Uint8Array(); // Nothing else is stored as received.
}

export const MAX_MESSAGE_BYTES = 16 * 1024;
const BUCKET_RATE = 12_500; // bytes per second
/** Everything a browser keeps through a long outage (3000 batches, 5 minutes), sent at once when it is back. */
const BUCKET_BURST = 2 * 1024 * 1024;
const HELLO_TIMEOUT_MS = 5_000;

type State = "awaitingHello" | "opening" | "open" | "ending" | "closed";

export class Session {
    private state: State = "awaitingHello";
    private trackId = "";
    private acked = 0;
    private tokens = BUCKET_BURST;
    private refilledAt: number;
    /** Messages received while the Hello is checked against Redis, replayed in order once open. */
    private pending: {
        stored: Uint8Array;
        message: AudioClientMessage;
        at: number;
    }[] = [];
    private readonly helloTimer: NodeJS.Timeout;
    private readonly now: () => number;
    /** In-flight sink calls, awaited on graceful shutdown. */
    readonly inflight = new Set<Promise<unknown>>();

    constructor(private readonly deps: SessionDeps) {
        this.now = deps.now ?? (() => performance.now());
        this.refilledAt = this.now();
        this.helloTimer = setTimeout(() => {
            if (this.state === "awaitingHello") this.close();
        }, HELLO_TIMEOUT_MS);
    }

    onMessage(raw: Uint8Array): void {
        if (this.state === "closed") return;
        const at = this.now();
        if (raw.byteLength > MAX_MESSAGE_BYTES) return this.stop(Stop_Reason.PROTOCOL_ERROR);
        this.tokens =
            Math.min(BUCKET_BURST, this.tokens + ((at - this.refilledAt) * BUCKET_RATE) / 1000) - raw.byteLength;
        this.refilledAt = at;
        if (this.tokens < 0) return this.stop(Stop_Reason.RATE_LIMITED);

        let message: AudioClientMessage;
        let stored: Uint8Array;
        try {
            message = AudioClientMessage.decode(raw);
            stored = storedBytes(raw, message.message);
        } catch {
            return this.stop(Stop_Reason.PROTOCOL_ERROR);
        }
        const kind = message.message?.$case;
        if (kind === undefined) return this.stop(Stop_Reason.PROTOCOL_ERROR);
        if (this.state === "awaitingHello") {
            if (message.message?.$case !== "hello") return this.stop(Stop_Reason.PROTOCOL_ERROR);
            return this.hello(message.message.hello);
        }
        if (kind === "hello") return this.stop(Stop_Reason.PROTOCOL_ERROR);
        if (kind === "ping") return this.pong(message);
        if (this.state === "opening") {
            this.pending.push({ stored, message, at });
            return;
        }
        this.dispatch(stored, message, at);
    }

    /** The socket closed under us (client gone, network cut). */
    onClose(): void {
        if (this.state === "closed") return;
        this.state = "closed";
        clearTimeout(this.helloTimer);
        if (this.trackId) this.deps.unregister(this.trackId, this);
    }

    /** A newer connection took over this track. */
    replaced(): void {
        this.stop(Stop_Reason.REPLACED);
    }

    /** Graceful shutdown: close without Stop, the client reconnects elsewhere. */
    close(): void {
        if (this.state === "closed") return;
        this.onClose();
        this.deps.transport.close();
    }

    private hello(hello: Hello): void {
        clearTimeout(this.helloTimer);
        if (hello.preSkip > MAX_PRE_SKIP) return this.stop(Stop_Reason.PROTOCOL_ERROR);
        // Messages that arrive while the token and Redis are checked wait in `pending`.
        this.state = "opening";
        this.deps.verify(hello.token, hello.trackId).then(
            (claims) => this.open(hello, claims),
            () => this.stop(Stop_Reason.TOKEN_INVALID),
        );
    }

    private open(hello: Hello, claims: Claims | null): void {
        if (this.state !== "opening") return;
        if (!claims) return this.stop(Stop_Reason.TOKEN_INVALID);
        this.trackId = claims.trk;
        this.deps.register(this.trackId, this);
        const encoder = toEncoder(hello.encoder);
        tracksOpened.inc({ encoder });
        this.track(this.deps.sink.hello(claims, hello.preSkip, encoder)).then(
            (last) => {
                if (this.state !== "opening") return;
                this.state = "open";
                this.acked = last;
                this.send({ message: { $case: "ack", ack: { seq: last } } });
                const pending = this.pending;
                this.pending = [];
                for (const p of pending) if (this.state === "open") this.dispatch(p.stored, p.message, p.at);
            },
            () => this.sinkFailed("hello"),
        );
    }

    private sinkFailed(op: SinkOp): void {
        sinkErrors.inc({ op });
        this.close();
    }

    private dispatch(stored: Uint8Array, message: AudioClientMessage, receivedAt: number): void {
        if (this.state !== "open") return; // after End, the client has nothing more to say
        const m = message.message;
        if (m?.$case === "frames") {
            this.track(this.deps.sink.append(this.trackId, m.frames.seq, stored)).then(
                (last) => {
                    if (last < 0) return this.stop(Stop_Reason.PROTOCOL_ERROR);
                    if (last === m.frames.seq) {
                        batches.inc();
                        const { silence, sampleCount, opus } = m.frames;
                        samples.inc(
                            silence ? { kind: "silence" } : { kind: "audio" },
                            silence ? sampleCount : opus.length * PACKET_SAMPLES,
                        );
                    }
                    this.acked = Math.max(this.acked, last);
                    this.send({ message: { $case: "ack", ack: { seq: this.acked } } });
                    ackLatency.observe((this.now() - receivedAt) / 1000);
                },
                () => this.sinkFailed("append"),
            );
        } else if (m?.$case === "sync") {
            this.track(this.deps.sink.sync(this.trackId, stored)).catch(() => this.sinkFailed("sync"));
        } else if (m?.$case === "end") {
            this.state = "ending";
            const lastSeq = m.end.lastSeq;
            // The sink applies calls in order: this resolves after every append sent before it.
            this.track(this.deps.sink.end(this.trackId, lastSeq, m.end.stats)).then(
                (ok) => {
                    if (!ok) return this.stop(Stop_Reason.PROTOCOL_ERROR);
                    this.send({ message: { $case: "ack", ack: { seq: lastSeq } } });
                    this.stop(Stop_Reason.ENDED);
                },
                () => this.sinkFailed("end"),
            );
        }
    }

    private pong(message: AudioClientMessage): void {
        if (message.message?.$case !== "ping") return;
        this.send({
            message: {
                $case: "pong",
                pong: {
                    clientPerfNowMs: message.message.ping.clientPerfNowMs,
                    serverTimeMs: Date.now(),
                },
            },
        });
    }

    private stop(reason: Stop_Reason): void {
        if (this.state === "closed") return;
        this.send({ message: { $case: "stop", stop: { reason } } });
        rejections.inc({ reason: Stop_Reason[reason].toLowerCase() });
        this.close();
    }

    private send(message: AudioServerMessage): void {
        if (this.state !== "closed") this.deps.transport.send(AudioServerMessage.encode(message).finish());
    }

    private track<T>(promise: Promise<T>): Promise<T> {
        this.inflight.add(promise);
        const forget = () => this.inflight.delete(promise);
        promise.then(forget, forget);
        return promise;
    }
}
