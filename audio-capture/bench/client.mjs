import { performance } from "node:perf_hooks";
import WebSocket from "ws";
import { decodeServer, encodeClient, mintToken, record, SAMPLES_PER_PACKET } from "./lib.mjs";

/**
 * A simulated browser capturing one track. Batches are produced on a clock whether or not the socket is up
 * (like the AudioWorklet), kept until acknowledged, and replayed after every reconnection.
 */
export class TrackClient {
    constructor({ urls, sub, trk, fld, fixture, histogram, batchPackets = 5, firstSampleIndex = 0, plan = () => "audio" }) {
        Object.assign(this, { urls, sub, trk, fld, fixture, histogram, batchPackets, plan });
        this.nextSeq = 1;
        this.sampleIndex = firstSampleIndex;
        this.fixturePos = 0;
        this.unacked = new Map(); // seq -> { bytes, sentAt }
        this.acked = 0;
        this.batches = []; // what the recorder must reproduce: { first, count, silence, fixtureStart }
        this.urlIndex = 0;
        this.ready = false;
        this.ended = false;
        this.stats = { reconnects: 0, stops: {}, errors: 0, sent: 0 };
        this.onStop = null;
    }

    start() {
        this.connect();
    }

    connect() {
        if (this.ended && this.unacked.size === 0 && this.endSent) return;
        const url = this.urls[this.urlIndex % this.urls.length];
        const ws = new WebSocket(url);
        ws.binaryType = "nodebuffer";
        this.ws = ws;
        this.ready = false;
        ws.on("open", async () => {
            const token = await mintToken({ sub: this.sub, trk: this.trk, fld: this.fld });
            ws.send(
                encodeClient({
                    hello: { token, trackId: this.trk, sampleRate: 48000, preSkip: this.fixture.preSkip },
                }),
            );
        });
        ws.on("message", (data) => this.handle(ws, decodeServer(data)));
        ws.on("error", () => this.stats.errors++);
        ws.on("close", () => {
            if (this.ws !== ws || this.finished) return;
            this.ready = false;
            this.stats.reconnects++;
            this.urlIndex++;
            setTimeout(() => this.connect(), 200);
        });
    }

    handle(ws, message) {
        if (message.ack) {
            const seq = message.ack.seq ?? 0;
            const now = performance.now();
            for (const [s, batch] of this.unacked) {
                if (s > seq) break;
                if (batch.sentAt !== undefined) record(this.histogram, now - batch.sentAt);
                this.unacked.delete(s);
            }
            this.acked = Math.max(this.acked, seq);
            if (!this.ready) {
                this.ready = true;
                for (const [, batch] of this.unacked) this.send(batch);
                if (this.endSent) ws.send(encodeClient({ end: { lastSeq: this.nextSeq - 1 } }));
            }
        } else if (message.pong) {
            const now = performance.now();
            const rttMs = now - message.pong.clientPerfNowMs;
            const serverOffsetMs = message.pong.serverTimeMs - (message.pong.clientPerfNowMs + rttMs / 2);
            const elapsedMs = now - message.pong.clientPerfNowMs;
            ws.send(
                encodeClient({
                    sync: {
                        sampleIndex: this.sampleIndex - Math.round((elapsedMs * 48000) / 1000),
                        clientPerfNowMs: message.pong.clientPerfNowMs,
                        serverOffsetMs,
                        rttMs,
                    },
                }),
            );
        } else if (message.stop) {
            const reason = message.stop.reason ?? "UNSPECIFIED";
            this.stats.stops[reason] = (this.stats.stops[reason] ?? 0) + 1;
            this.finished = true;
            ws.close();
            this.onStop?.(reason);
        }
    }

    send(batch) {
        if (!this.ready || this.ws.readyState !== WebSocket.OPEN) return;
        batch.sentAt = performance.now();
        this.ws.send(batch.bytes);
        this.stats.sent++;
    }

    /** Produces the next batch (called every batchPackets × 20 ms by the scheduler). */
    tick() {
        if (this.ended) return;
        const action = this.plan(this.nextSeq);
        if (action === "gap") this.sampleIndex += 10 * SAMPLES_PER_PACKET; // 200 ms never sent
        const seq = this.nextSeq++;
        const first = this.sampleIndex;
        const count = this.batchPackets;
        let message;
        if (action === "mute") {
            message = { frames: { seq, firstSampleIndex: first, silence: true, sampleCount: count * SAMPLES_PER_PACKET } };
            this.batches.push({ first, count, silence: true });
        } else {
            const opus = [];
            for (let i = 0; i < count; i++) opus.push(this.fixture.packets[(this.fixturePos + i) % this.fixture.packets.length]);
            message = { frames: { seq, firstSampleIndex: first, opus } };
            this.batches.push({ first, count, silence: false, fixtureStart: this.fixturePos });
            this.fixturePos += count;
        }
        this.sampleIndex += count * SAMPLES_PER_PACKET;
        const batch = { bytes: encodeClient(message) };
        this.unacked.set(seq, batch);
        this.send(batch);
    }

    ping() {
        if (this.ready) this.ws.send(encodeClient({ ping: { clientPerfNowMs: performance.now() } }));
    }

    /** Simulates a network cut: the socket dies without a close handshake. */
    cut() {
        this.ws?.terminate();
    }

    /** Stops producing, waits for every batch to be acked, sends End, resolves on Stop. */
    end(timeoutMs = 60_000) {
        this.ended = true;
        this.endSent = true;
        return new Promise((resolve) => {
            const timer = setTimeout(() => resolve("TIMEOUT"), timeoutMs);
            this.onStop = (reason) => {
                clearTimeout(timer);
                resolve(reason);
            };
            if (this.ready) this.ws.send(encodeClient({ end: { lastSeq: this.nextSeq - 1 } }));
        });
    }
}
