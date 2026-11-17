import { AudioIngest } from "@workadventure/messages";

/** The part of a WebSocket the uplink uses, so tests can drive it. */
export interface UplinkSocket {
    readonly readyState: number;
    binaryType: BinaryType;
    send(data: Uint8Array): void;
    close(): void;
    onopen: ((event: Event) => void) | null;
    onmessage: ((event: MessageEvent) => void) | null;
    onclose: ((event: CloseEvent) => void) | null;
}

export type UplinkOptions = {
    gatewayUrl: string;
    trackId: string;
    preSkip: number;
    /** A fresh token is needed to reconnect: the back answers through `setToken`. */
    requestToken: () => void;
    openSocket?: (url: string) => UplinkSocket;
    /** Batches kept for a reconnection before giving up (10 per second). */
    maxUnacked?: number;
    /** A clock fit point: performance.now() and the context sample counter at the same instant. */
    clockNow?: () => { perfNowMs: number; sampleIndex: number };
    onStopped?: (reason: string) => void;
};

const OPEN = 1;
const PING_EVERY_MS = 10_000;
const RECONNECT_DELAY_MS = 2_000;

/**
 * The browser side of audio-capture/CONTRACT.md for one track: numbers the batches, keeps them until acknowledged,
 * replays them after a reconnection, pings for the clock, and ends with End once everything is durable.
 * No timer drives the sending (background tabs throttle them): batches go out as the worklet produces them.
 */
export class AudioCaptureUplink {
    private socket: UplinkSocket | undefined;
    private ready = false;
    private nextSeq = 1;
    private readonly unacked = new Map<number, Uint8Array>();
    private token: string | undefined;
    private ending = false;
    private stopped = false;
    private lastPingMs = -Infinity;
    private reconnectTimer: ReturnType<typeof setTimeout> | undefined;

    constructor(private readonly options: UplinkOptions) {}

    /** Connects with this token, or reconnects with a fresh one after a cut. */
    public setToken(token: string): void {
        this.token = token;
        if (!this.socket && !this.stopped) {
            this.connect();
        }
    }

    public sendFrames(firstSampleIndex: number, opus: Uint8Array[]): void {
        if (this.stopped || this.ending) {
            return;
        }
        const seq = this.nextSeq++;
        const bytes = AudioIngest.AudioClientMessage.encode({
            message: {
                $case: "frames",
                frames: { seq, firstSampleIndex, opus, silence: false, sampleCount: 0 },
            },
        }).finish();
        this.unacked.set(seq, bytes);
        if (this.unacked.size > (this.options.maxUnacked ?? 6000)) {
            // Ten minutes without the gateway: the gap could not be filled anyway.
            this.stop("buffer-full");
            return;
        }
        if (this.ready) {
            this.socket?.send(bytes);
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
        const socket = this.socket;
        this.socket = undefined;
        socket?.close();
        this.options.onStopped?.(reason);
    }

    public get pendingBatches(): number {
        return this.unacked.size;
    }

    private connect(): void {
        const token = this.token;
        if (!token) {
            return;
        }
        this.token = undefined; // One Hello per token: a reconnection asks for a new one.
        const socket = (this.options.openSocket ?? ((url) => new WebSocket(url)))(this.options.gatewayUrl);
        socket.binaryType = "arraybuffer";
        this.socket = socket;
        this.ready = false;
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
            this.reconnectTimer = setTimeout(() => this.options.requestToken(), RECONNECT_DELAY_MS);
        };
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
                    this.ready = true;
                    for (const bytes of this.unacked.values()) {
                        this.socket?.send(bytes);
                    }
                }
                this.sendEndIfDone();
                break;
            }
            case "pong": {
                const clock = this.options.clockNow?.();
                if (!clock) break;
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
        if (this.ending && this.ready && this.unacked.size === 0) {
            this.send({ $case: "end", end: { lastSeq: this.nextSeq - 1 } });
        }
    }

    private send(message: AudioIngest.AudioClientMessage["message"]): void {
        if (this.socket?.readyState === OPEN) {
            this.socket.send(AudioIngest.AudioClientMessage.encode({ message }).finish());
        }
    }
}
