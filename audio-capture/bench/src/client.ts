import { performance } from "node:perf_hooks";
import WebSocket from "ws";
import { stop_ReasonToJSON } from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import { decodeServer, encodeClient, mintToken, record, SAMPLES_PER_PACKET } from "./lib";
import type { Fixture, Histogram, ServerPayload } from "./lib";

export type Action = "audio" | "mute" | "gap";

/** A batch as the recorder must reproduce it. */
export interface SentBatch {
    first: number;
    count: number;
    silence: boolean;
    fixtureStart?: number;
}

interface Pending {
    bytes: Uint8Array;
    sentAt?: number;
}

export interface TrackClientOptions {
    urls: string[];
    sub: string;
    trk: string;
    fld: string;
    fixture: Fixture;
    histogram: Histogram;
    encoder: "webcodecs" | "wasm";
    batchPackets?: number;
    firstSampleIndex?: number;
    plan?: (seq: number) => Action;
}

/**
 * A simulated browser capturing one track. Batches are produced on a clock whether or not the socket is up
 * (like the AudioWorklet), kept until acknowledged, and replayed after every reconnection.
 */
export class TrackClient {
    readonly urls: string[];
    readonly sub: string;
    readonly trk: string;
    readonly fld: string;
    readonly fixture: Fixture;
    readonly encoder: "webcodecs" | "wasm";
    nextSeq = 1;
    readonly batches: SentBatch[] = [];
    readonly stats = { reconnects: 0, stops: {} as Record<string, number>, errors: 0, sent: 0 };
    /** Batches sent again after a reconnection, reported in End.stats. */
    resent = 0;
    expectClock = false;
    /** Files the recorder must write: one more per outage longer than its idle timeout. */
    files = 1;
    ws: WebSocket | undefined;

    private readonly histogram: Histogram;
    private readonly batchPackets: number;
    private readonly plan: (seq: number) => Action;
    private sampleIndex: number;
    private fixturePos = 0;
    /** The last ping and the sample counter at that instant, for the SyncPoint its Pong brings. */
    private pinged = { atMs: -1, sampleIndex: 0 };
    private readonly unacked = new Map<number, Pending>();
    private urlIndex = 0;
    private ready = false;
    private ended = false;
    private finished = false;
    private offline = false;
    private onStop: ((reason: string) => void) | undefined;

    constructor(options: TrackClientOptions) {
        this.urls = options.urls;
        this.sub = options.sub;
        this.trk = options.trk;
        this.fld = options.fld;
        this.fixture = options.fixture;
        this.histogram = options.histogram;
        this.encoder = options.encoder;
        this.batchPackets = options.batchPackets ?? 5;
        this.sampleIndex = options.firstSampleIndex ?? 0;
        this.plan = options.plan ?? (() => "audio");
    }

    start(): void {
        this.connect();
    }

    private connect(): void {
        if (this.finished || this.offline) return;
        const url = this.urls[this.urlIndex % this.urls.length] ?? "";
        const ws = new WebSocket(url);
        ws.binaryType = "nodebuffer";
        this.ws = ws;
        this.ready = false;
        ws.on("open", () => {
            mintToken({ sub: this.sub, trk: this.trk, fld: this.fld })
                .then((token) => {
                    ws.send(
                        encodeClient({
                            $case: "hello",
                            hello: {
                                token,
                                trackId: this.trk,
                                sampleRate: 48000,
                                preSkip: this.fixture.preSkip,
                                encoder: this.encoder,
                            },
                        }),
                    );
                })
                .catch(() => this.stats.errors++);
        });
        ws.on("message", (data: Buffer) => this.handle(ws, decodeServer(data)));
        ws.on("error", () => this.stats.errors++);
        ws.on("close", () => {
            if (this.ws !== ws || this.finished) return;
            this.ready = false;
            this.stats.reconnects++;
            this.urlIndex++;
            setTimeout(() => this.connect(), 200);
        });
    }

    private handle(ws: WebSocket, message: ServerPayload): void {
        if (message?.$case === "ack") {
            const seq = message.ack.seq;
            const now = performance.now();
            for (const [s, batch] of this.unacked) {
                if (s > seq) break;
                if (batch.sentAt !== undefined) record(this.histogram, now - batch.sentAt);
                this.unacked.delete(s);
            }
            if (!this.ready) {
                this.ready = true;
                for (const [, batch] of this.unacked) {
                    if (batch.sentAt !== undefined) this.resent++;
                    this.send(batch);
                }
                if (this.ended) ws.send(this.endMessage());
            }
        } else if (message?.$case === "pong") {
            const now = performance.now();
            const { clientPerfNowMs, serverTimeMs } = message.pong;
            if (clientPerfNowMs !== this.pinged.atMs) return;
            const rttMs = now - clientPerfNowMs;
            ws.send(
                encodeClient({
                    $case: "sync",
                    sync: {
                        sampleIndex: this.pinged.sampleIndex,
                        clientPerfNowMs,
                        serverOffsetMs: serverTimeMs - (clientPerfNowMs + rttMs / 2),
                        rttMs,
                    },
                }),
            );
        } else if (message?.$case === "stop") {
            const reason = stop_ReasonToJSON(message.stop.reason);
            this.stats.stops[reason] = (this.stats.stops[reason] ?? 0) + 1;
            this.finished = true;
            ws.close();
            this.onStop?.(reason);
        }
    }

    private send(batch: Pending): void {
        if (!this.ready || this.ws?.readyState !== WebSocket.OPEN) return;
        batch.sentAt = performance.now();
        this.ws.send(batch.bytes);
        this.stats.sent++;
    }

    private endMessage(): Uint8Array {
        const stats = {
            encodeMsPerSecondP50: 1,
            encodeMsPerSecondP95: 2,
            resentBatches: this.resent,
            droppedSamples: 0,
            vad: false,
            heardSamples: 0,
            voicedSamples: 0,
            vadMsPerSecond: 0,
        };
        return encodeClient({ $case: "end", end: { lastSeq: this.nextSeq - 1, stats } });
    }

    /** Produces the next batch (called every batchPackets × 20 ms by the scheduler). */
    tick(): void {
        if (this.ended) return;
        const action = this.plan(this.nextSeq);
        if (action === "gap") this.sampleIndex += 10 * SAMPLES_PER_PACKET; // 200 ms never sent
        const seq = this.nextSeq++;
        const first = this.sampleIndex;
        const count = this.batchPackets;
        let bytes: Uint8Array;
        if (action === "mute") {
            const sampleCount = count * SAMPLES_PER_PACKET;
            bytes = encodeClient({
                $case: "frames",
                frames: { seq, firstSampleIndex: first, opus: [], silence: true, sampleCount },
            });
            this.batches.push({ first, count, silence: true });
        } else {
            const opus: Buffer[] = [];
            for (let i = 0; i < count; i++) {
                const packet = this.fixture.packets[(this.fixturePos + i) % this.fixture.packets.length];
                if (packet) opus.push(packet);
            }
            bytes = encodeClient({
                $case: "frames",
                frames: { seq, firstSampleIndex: first, opus, silence: false, sampleCount: 0 },
            });
            this.batches.push({ first, count, silence: false, fixtureStart: this.fixturePos });
            this.fixturePos += count;
        }
        this.sampleIndex += count * SAMPLES_PER_PACKET;
        const batch: Pending = { bytes };
        this.unacked.set(seq, batch);
        this.send(batch);
    }

    /**
     * `dueMs`: when the tick that just ran was due. The samples follow the wall clock, not the timer: when it fires
     * late, the counter has moved on by as much, as the browser's `getOutputTimestamp()` would tell.
     */
    ping(dueMs: number): void {
        if (!this.ready) return;
        const atMs = performance.now();
        this.pinged = { atMs, sampleIndex: this.sampleIndex + Math.round((atMs - dueMs) * 48) };
        this.ws?.send(encodeClient({ $case: "ping", ping: { clientPerfNowMs: atMs } }));
    }

    /** Simulates a network cut: the socket dies without a close handshake. */
    cut(): void {
        this.ws?.terminate();
    }

    /** A network outage: the browser keeps recording, and reconnects when it is over. */
    outage(ms: number): void {
        this.offline = true;
        this.cut();
        setTimeout(() => {
            this.offline = false;
            this.connect();
        }, ms);
    }

    /** Stops producing, waits for every batch to be acked, sends End, resolves with the Stop reason. */
    end(timeoutMs = 60_000): Promise<string> {
        this.ended = true;
        return new Promise((resolve) => {
            const timer = setTimeout(() => resolve("TIMEOUT"), timeoutMs);
            this.onStop = (reason) => {
                clearTimeout(timer);
                resolve(reason);
            };
            if (this.ready) this.ws?.send(this.endMessage());
        });
    }
}
