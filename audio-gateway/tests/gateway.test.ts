import assert from "node:assert/strict";
import { generateKeyPairSync, sign } from "node:crypto";
import { test, vi } from "vitest";
import {
    AudioClientMessage,
    type AudioFrames,
    AudioServerMessage,
    Stop_Reason,
    type CaptureStats,
} from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import { verifyToken, type Claims } from "../src/jwt";
import { samples as samplesMetric, sinkErrors as sinkErrorsMetric } from "../src/metrics";
import { Session, type AudioSink, type Encoder } from "../src/session";

// ---------- JWT ----------

const { privateKey, publicKey } = generateKeyPairSync("ec", {
    namedCurve: "P-256",
});
const b64 = (o: unknown) => Buffer.from(JSON.stringify(o)).toString("base64url");
function jwt(claims: Record<string, unknown>, alg = "ES256") {
    const signing = `${b64({ alg, typ: "JWT" })}.${b64(claims)}`;
    return `${signing}.${sign("sha256", Buffer.from(signing), { key: privateKey, dsaEncoding: "ieee-p1363" }).toString("base64url")}`;
}
const now = 1_763_390_000;
const good = {
    sub: "spk1",
    trk: "trk-12345678",
    fld: "auto-recordings/w/r/d/m",
    iat: now,
    exp: now + 120,
};

test("JWT: valid token and every rejection", async () => {
    assert.deepEqual(await verifyToken(jwt(good), "trk-12345678", publicKey, now), {
        sub: "spk1",
        trk: "trk-12345678",
        fld: good.fld,
    });
    assert.ok(await verifyToken(jwt(good), "trk-12345678", publicKey, now + 124)); // within the 5 s skew
    assert.equal(await verifyToken(jwt(good), "trk-12345678", publicKey, now + 126), null); // expired
    assert.equal(await verifyToken(jwt(good), "trk-other123", publicKey, now), null); // trk mismatch
    assert.equal(await verifyToken(jwt(good, "ES384"), "trk-12345678", publicKey, now), null);
    assert.equal(await verifyToken(jwt(good).slice(0, -4) + "AAAA", "trk-12345678", publicKey, now), null);
    const badFolders = ["/a/b", "a/b/", "a/../b", "a//b", ""];
    const verdicts = await Promise.all(
        badFolders.map((fld) => verifyToken(jwt({ ...good, fld }), "trk-12345678", publicKey, now)),
    );
    assert.deepEqual(
        verdicts,
        badFolders.map(() => null),
    );
    assert.equal(await verifyToken(jwt({ ...good, sub: "a b" }), "trk-12345678", publicKey, now), null);
    assert.equal(await verifyToken("garbage", "trk-12345678", publicKey, now), null);
    assert.equal(await verifyToken(jwt({ ...good, iat: now + 60 }), "trk-12345678", publicKey, now), null); // from the future
    assert.equal(await verifyToken(jwt({ ...good, exp: undefined }), "trk-12345678", publicKey, now), null);
    assert.equal(await verifyToken(jwt({ ...good, exp: String(good.exp) }), "trk-12345678", publicKey, now), null);
});

// ---------- Session ----------

/** In-memory sink applying calls in order, each resolving on the next microtask (like a pipelined Redis). */
class FakeSink implements AudioSink {
    last = 0;
    stored: number[] = [];
    ended = false;
    encoder = "";
    stats: CaptureStats | undefined;
    hello(_claims: Claims, _preSkip: number, encoder: Encoder) {
        this.encoder = encoder;
        return Promise.resolve(this.last);
    }
    append(_trk: string, seq: number) {
        if (seq <= this.last) return Promise.resolve(this.last);
        if (seq > this.last + 1) return Promise.resolve(-1);
        this.stored.push(seq);
        return Promise.resolve((this.last = seq));
    }
    sync() {
        return Promise.resolve();
    }
    end(_trk: string, lastSeq: number, stats: CaptureStats | undefined) {
        this.stats = stats;
        return Promise.resolve((this.ended = this.last >= lastSeq));
    }
}

function harness(sink = new FakeSink(), registry = new Map<string, Session>()) {
    const out: AudioServerMessage["message"][] = [];
    sinkErrorsMetric.reset();
    let closed = false;
    let t = 0;
    const session = new Session({
        sink,
        transport: {
            send: (b) => out.push(AudioServerMessage.decode(b).message),
            close: () => (closed = true),
        },
        verify: (token, trackId) => Promise.resolve(token === "ok" ? { sub: "s", trk: trackId, fld: "f" } : null),
        register: (trk, s) => {
            registry.get(trk)?.replaced();
            registry.set(trk, s);
        },
        unregister: () => {},
        now: () => t,
    });
    const send = (message: AudioClientMessage["message"]) =>
        session.onMessage(AudioClientMessage.encode({ message }).finish());
    const hello = (token = "ok", encoder = "webcodecs", preSkip = 312) =>
        send({
            $case: "hello",
            hello: {
                token,
                trackId: "trk-12345678",
                sampleRate: 48000,
                preSkip,
                encoder,
            },
        });
    const frames = (seq: number) =>
        send({
            $case: "frames",
            frames: {
                seq,
                firstSampleIndex: seq * 4800,
                opus: [new Uint8Array(80)],
                silence: false,
                sampleCount: 0,
            },
        });
    const batch = (fields: Partial<AudioFrames>) =>
        send({
            $case: "frames",
            frames: { seq: 1, firstSampleIndex: 0, opus: [], silence: false, sampleCount: 0, ...fields },
        });
    const acks = () => out.filter((m) => m?.$case === "ack").map((m) => (m?.$case === "ack" ? m.ack.seq : -1));
    const stops = () => out.flatMap((m) => (m?.$case === "stop" ? [m.stop.reason] : []));
    const sinkErrors = async () =>
        (await sinkErrorsMetric.get()).values.filter((v) => v.value > 0).map((v) => String(v.labels.op));
    return {
        session,
        sink,
        out,
        stops,
        sinkErrors,
        send,
        hello,
        frames,
        batch,
        acks,
        closed: () => closed,
        advance: (ms: number) => (t += ms),
    };
}
const flush = () =>
    new Promise((r) => {
        setImmediate(r);
    });

test("session: Hello, frames buffered while opening, cumulative acks, End", async () => {
    const h = harness();
    h.hello();
    h.frames(1); // arrives before the Hello's Ack: buffered
    h.send({ $case: "ping", ping: { clientPerfNowMs: 12 } });
    assert.equal(h.out[0]?.$case, "pong"); // Pong does not wait for Redis
    await flush();
    h.frames(2);
    h.frames(2); // replay of a durable batch: ignored but acked
    await flush();
    assert.deepEqual(h.acks(), [0, 1, 2, 2]);
    assert.deepEqual(h.sink.stored, [1, 2]);
    h.send({ $case: "end", end: { lastSeq: 2, stats: undefined } });
    await flush();
    assert.deepEqual(h.out.slice(-2), [
        { $case: "ack", ack: { seq: 2 } },
        { $case: "stop", stop: { reason: Stop_Reason.ENDED } },
    ]);
    assert.ok(h.closed());
});

test("session: counts the samples made durable, audio and silence apart", async () => {
    const count = async (kind: string) =>
        (await samplesMetric.get()).values.find((v) => v.labels.kind === kind)?.value ?? 0;
    const [audio, silence] = [await count("audio"), await count("silence")];
    const h = harness();
    h.hello();
    await flush();
    h.frames(1); // One packet: 960 samples.
    h.send({
        $case: "frames",
        frames: { seq: 2, firstSampleIndex: 5760, opus: [], silence: true, sampleCount: 4800 },
    });
    h.frames(1); // A replay: not counted again.
    await flush();
    assert.equal((await count("audio")) - audio, 960);
    assert.equal((await count("silence")) - silence, 4800);
});

test("session: resumes at the durable seq after a reconnection", async () => {
    const sink = new FakeSink();
    sink.last = 7;
    const h = harness(sink);
    h.hello();
    await flush();
    assert.deepEqual(h.acks(), [7]);
});

const FIFTY_ONE_PACKETS = Array.from({ length: 51 }, () => new Uint8Array(1));
const FRAMES_1 = AudioClientMessage.encode({
    message: {
        $case: "frames",
        frames: { seq: 1, firstSampleIndex: 0, opus: [new Uint8Array(80)], silence: false, sampleCount: 0 },
    },
}).finish();

test("session: protocol errors", async () => {
    const cases: [string, (h: ReturnType<typeof harness>) => void][] = [
        ["frames before Hello", (h) => h.frames(1)],
        ["Hello twice", (h) => (h.hello(), h.hello())],
        ["hole", (h) => (h.hello(), h.frames(2))],
        ["malformed", (h) => (h.hello(), h.session.onMessage(new Uint8Array([0xff, 0xff, 0xff])))],
        ["empty message", (h) => (h.hello(), h.session.onMessage(new Uint8Array()))],
        // The decoder accepts these three, the bytes to store do not: they used to throw out of the socket callback.
        ["frames then a tag 0", (h) => (h.hello(), h.session.onMessage(new Uint8Array([...FRAMES_1, 0])))],
        ["sync then a tag 0", (h) => (h.hello(), h.session.onMessage(new Uint8Array([0x22, 0, 0])))],
        // frames (field 2) of 2 bytes, whose opus packet (field 3) announces 2 bytes: they lie past the end of frames.
        [
            "packet past the end of frames",
            (h) => (h.hello(), h.session.onMessage(new Uint8Array([0x12, 2, 0x1a, 2, 0x38, 1]))),
        ],
        ["a jump of days", (h) => (h.hello(), h.batch({ firstSampleIndex: 2 ** 52 }))],
        ["hours of silence in one batch", (h) => (h.hello(), h.batch({ silence: true, sampleCount: 2 ** 32 - 1 }))],
        ["empty packets", (h) => (h.hello(), h.batch({ opus: [new Uint8Array()] }))],
        ["more than a second of packets", (h) => (h.hello(), h.batch({ opus: FIFTY_ONE_PACKETS }))],
        ["pre-skip over 16 bits", (h) => h.hello("ok", "wasm", 65_536)],
        ["over 16 KiB", (h) => (h.hello(), h.session.onMessage(new Uint8Array(16 * 1024 + 1)))],
        [
            "End with missing batches",
            (h) => (h.hello(), h.send({ $case: "end", end: { lastSeq: 3, stats: undefined } })),
        ],
    ];
    for (const [name, run] of cases) {
        const h = harness();
        run(h);
        // eslint-disable-next-line no-await-in-loop
        await flush();
        // eslint-disable-next-line no-await-in-loop
        await flush();
        assert.deepEqual(h.stops(), [Stop_Reason.PROTOCOL_ERROR], name);
        assert.ok(h.closed(), name);
    }
});

test("session: bad token", async () => {
    const h = harness();
    h.hello("bad");
    await flush();
    assert.deepEqual(h.stops(), [Stop_Reason.TOKEN_INVALID]);
    assert.ok(h.closed());
});

test("session: rate limit allows the burst, then 12.5 KB/s", async () => {
    const h = harness();
    h.hello();
    await flush();
    const big = {
        $case: "frames" as const,
        frames: {
            seq: 0,
            firstSampleIndex: 0,
            opus: [new Uint8Array(12_000)],
            silence: false,
            sampleCount: 0,
        },
    };
    // 3000 batches of 5 packets at 32 kbps: what a browser keeps through 5 minutes of outage, sent at once.
    for (let i = 0; i < 3000; i++) h.batch({ opus: Array.from({ length: 5 }, () => new Uint8Array(80)) });
    assert.deepEqual(h.stops(), []);
    h.advance(3_600_000); // the bucket is full again
    for (let i = 0; i < 174; i++) h.send(big); // ~2 MiB
    assert.deepEqual(h.stops(), []);
    h.advance(1000); // +12.5 KB
    h.send(big);
    assert.deepEqual(h.stops(), []);
    h.send(big);
    assert.deepEqual(h.stops(), [Stop_Reason.RATE_LIMITED]);
});

test("session: a newer Hello replaces the older connection", async () => {
    const registry = new Map<string, Session>();
    const sink = new FakeSink();
    const older = harness(sink, registry);
    older.hello();
    await flush();
    const newer = harness(sink, registry);
    newer.hello();
    await flush();
    assert.deepEqual(older.stops(), [Stop_Reason.REPLACED]);
    assert.ok(older.closed());
    assert.deepEqual(newer.stops(), []);
});

test("session: no Hello within 5 s closes", () => {
    vi.useFakeTimers();
    try {
        const h = harness();
        vi.advanceTimersByTime(4_999);
        assert.ok(!h.closed());
        vi.advanceTimersByTime(2);
        assert.ok(h.closed());
    } finally {
        vi.useRealTimers();
    }
});

test("session: the encoder reaches the sink, unknown values are folded", async () => {
    const h = harness();
    h.hello("ok", "wasm");
    await flush();
    assert.equal(h.sink.encoder, "wasm");
    const other = harness();
    other.hello("ok", "<script>");
    await flush();
    assert.equal(other.sink.encoder, "unknown");
});

test("session: End hands the client's stats to the sink", async () => {
    const h = harness();
    h.hello();
    await flush();
    h.frames(1);
    await flush();
    const stats = {
        encodeMsPerSecondP50: 3,
        encodeMsPerSecondP95: 9,
        resentBatches: 2,
        droppedSamples: 0,
        vad: true,
        heardSamples: 96000,
        voicedSamples: 24000,
        vadMsPerSecond: 0.1,
    };
    h.send({ $case: "end", end: { lastSeq: 1, stats } });
    await flush();
    assert.deepEqual(h.sink.stats, stats);
    assert.deepEqual(h.stops(), [Stop_Reason.ENDED]);
});

test("innerMessage: the inner bytes exactly as received, last occurrence wins", async () => {
    const { innerMessage } = await import("@workadventure/audio-capture-shared");
    const frames = {
        seq: 3,
        firstSampleIndex: 9600,
        opus: [new Uint8Array([1, 2, 3])],
        silence: false,
        sampleCount: 0,
    };
    const raw = AudioClientMessage.encode({
        message: { $case: "frames", frames },
    }).finish();
    const { AudioFrames } = await import("@workadventure/messages/src/ts-proto-generated/audio_ingest");
    assert.deepEqual(innerMessage(raw, 2), AudioFrames.encode(frames).finish());
    // An unknown field first, then two frames fields: the decoder keeps the last one, so must we.
    const other = AudioClientMessage.encode({
        message: { $case: "frames", frames: { ...frames, seq: 4 } },
    }).finish();
    const tricky = new Uint8Array([0x38, 0x01, ...raw, ...other]); // field 7 varint 1
    assert.equal(AudioFrames.decode(innerMessage(tricky, 2)).seq, 4);
    assert.throws(() => innerMessage(raw, 4));
});

test("session: a failed Redis write is counted and closes without Stop, so the client resends elsewhere", async () => {
    const sink = new FakeSink();
    sink.append = () => Promise.reject(new Error("READONLY"));
    const h = harness(sink);
    h.hello();
    await flush();
    h.frames(1);
    await flush();
    assert.deepEqual(await h.sinkErrors(), ["append"]);
    assert.deepEqual(h.stops(), []);
    assert.ok(h.closed());

    const failing = new FakeSink();
    failing.hello = () => Promise.reject(new Error("down"));
    const h2 = harness(failing);
    h2.hello();
    await flush();
    assert.deepEqual(await h2.sinkErrors(), ["hello"]);
});
