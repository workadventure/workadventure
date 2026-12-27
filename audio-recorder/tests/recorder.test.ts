import assert from "node:assert/strict";
import { test } from "vitest";
import { AudioFrames, SyncPoint } from "@workadventure/messages/src/ts-proto-generated/audio_ingest";
import { fitClock } from "../src/clock";
import { oggCrc, writeOggOpus } from "../src/ogg";
import { buildTrack, realign, decodeSegment, encodeSegment, SILENCE_PACKET } from "../src/track";

/** Minimal Ogg reader for the assertions: pages with their packets, CRC checked. */
function readOgg(buf: Buffer) {
    const pages: {
        flags: number;
        granule: bigint;
        seq: number;
        packets: Buffer[];
    }[] = [];
    let pending: Buffer[] = [];
    for (let o = 0; o < buf.length; ) {
        assert.equal(buf.toString("latin1", o, o + 4), "OggS");
        const n = buf[o + 26]!;
        const lacing = [...buf.subarray(o + 27, o + 27 + n)];
        const size = 27 + n + lacing.reduce((a, b) => a + b, 0);
        const copy = Buffer.from(buf.subarray(o, o + size));
        const crc = copy.readUInt32LE(22);
        copy.writeUInt32LE(0, 22);
        assert.equal(oggCrc(copy), crc, "page CRC");
        const packets: Buffer[] = [];
        let body = o + 27 + n;
        for (const l of lacing) {
            pending.push(buf.subarray(body, body + l));
            body += l;
            if (l < 255) {
                packets.push(Buffer.concat(pending));
                pending = [];
            }
        }
        pages.push({
            flags: buf[o + 5]!,
            granule: buf.readBigInt64LE(o + 6),
            seq: buf.readUInt32LE(o + 18),
            packets,
        });
        o += size;
    }
    return pages;
}

test("Ogg CRC matches the reference value", () => {
    // CRC-32/OGG ("MPEG-2" poly, no reflection, init 0, no xor) of "123456789".
    assert.equal(oggCrc(Buffer.from("123456789")), 0x89a1897f);
});

test("Ogg writer: headers, granules, EOS, packets > 255 bytes", () => {
    const packets = Array.from({ length: 120 }, (_, i) => Buffer.alloc(i === 7 ? 600 : 80, i));
    const pages = readOgg(writeOggOpus(packets, 312));
    const head = pages[0]!.packets[0]!;
    assert.equal(head.toString("latin1", 0, 8), "OpusHead");
    assert.deepEqual([head[8], head[9], head.readUInt16LE(10), head.readUInt32LE(12), head[18]], [1, 1, 312, 48000, 0]);
    assert.equal(pages[0]!.flags, 0x02);
    assert.equal(pages[1]!.packets[0]!.toString("latin1", 0, 8), "OpusTags");
    const audio = pages.slice(2).flatMap((p) => p.packets);
    assert.deepEqual(audio, packets);
    assert.deepEqual(
        pages.map((p) => p.seq),
        pages.map((_, i) => i),
    );
    let samples = 0;
    for (const p of pages.slice(2)) {
        samples += p.packets.length * 960;
        assert.equal(p.granule, BigInt(312 + samples));
    }
    assert.equal(pages.at(-1)!.flags, 0x04);
    assert.equal(pages.slice(0, -1).filter((p) => p.flags & 0x04).length, 0);
});

test("Ogg writer: an empty track still ends with an EOS page", () => {
    const pages = readOgg(writeOggOpus([], 0));
    assert.equal(pages.length, 3);
    assert.equal(pages[2]!.flags, 0x04);
    assert.equal(pages[2]!.granule, 0n);
});

const frames = (seq: number, first: number, opus: Uint8Array[]) =>
    ({
        type: "frames",
        msg: AudioFrames.encode({
            seq,
            firstSampleIndex: first,
            opus,
            silence: false,
            sampleCount: 0,
        }).finish(),
    }) as const;
const mute = (seq: number, first: number, count: number) =>
    ({
        type: "frames",
        msg: AudioFrames.encode({
            seq,
            firstSampleIndex: first,
            opus: [],
            silence: true,
            sampleCount: count,
        }).finish(),
    }) as const;
const sync = (sampleIndex: number, clientPerfNowMs: number, serverOffsetMs: number, rttMs: number) =>
    ({
        type: "sync",
        msg: SyncPoint.encode({
            sampleIndex,
            clientPerfNowMs,
            serverOffsetMs,
            rttMs,
        }).finish(),
    }) as const;

test("track: mute, lost audio and the timeline", () => {
    const p = (b: number) => new Uint8Array([b]);
    const messages = [
        frames(1, 96000, [p(1), p(2)]),
        mute(2, 96000 + 1920, 1920),
        sync(98000, 1000, 1_700_000_000_000, 10),
        frames(3, 96000 + 3840 + 2880, [p(3)]), // 3 packets never received
    ];
    const roundTrip = decodeSegment(encodeSegment(messages.slice(0, 2))).concat(messages.slice(2));
    const { ogg, json, seconds, lostSeconds, clockSlope } = buildTrack(
        {
            trackId: "trk-12345678",
            speaker: "spk",
            startMs: 1_700_000_000_000,
            endMs: 1_700_000_000_300,
            preSkip: 312,
            encoder: "wasm",
            stats: { resentBatches: 1 },
        },
        roundTrip,
    );
    const audio = readOgg(ogg)
        .slice(2)
        .flatMap((x) => x.packets);
    const S = Buffer.from(SILENCE_PACKET);
    assert.deepEqual(
        audio,
        [p(1), p(2), S, S, S, S, S, p(3)].map((x) => Buffer.from(x)),
    );
    const sidecar = JSON.parse(json) as Record<string, unknown>;
    assert.equal(sidecar.firstSampleIndex, 96000);
    assert.equal(sidecar.sampleCount, 8 * 960);
    assert.deepEqual(sidecar.lostSamples, [[3840, 6720]]);
    assert.equal(sidecar.clock, null); // a single SyncPoint
    assert.equal(sidecar.encoder, "wasm");
    assert.deepEqual(sidecar.stats, { resentBatches: 1 });
    assert.equal(seconds, (8 * 960) / 48000);
    assert.equal(lostSeconds, (6720 - 3840) / 48000);
    assert.equal(clockSlope, null);
});

test("clock fit: recovers drift and offset, favours low-RTT points", () => {
    const a = 1.00004;
    const b = 1_763_390_000_123.4;
    const points = Array.from({ length: 20 }, (_, i) => {
        const sampleIndex = 48000 * 5 * i + 336000;
        const server = a * (sampleIndex / 48) + b;
        const clientPerfNowMs = 1000 + i * 5000;
        return {
            sampleIndex,
            clientPerfNowMs,
            serverOffsetMs: server - clientPerfNowMs,
            rttMs: 20,
        };
    });
    // An outlier with a huge RTT barely moves the fit.
    points.push({
        ...points[10]!,
        serverOffsetMs: points[10]!.serverOffsetMs + 400,
        rttMs: 800,
    });
    const clock = fitClock(points)!;
    assert.ok(Math.abs(clock.a - a) < 1e-6, `a = ${clock.a}`);
    assert.ok(Math.abs(clock.b - b) < 1, `b = ${clock.b}`);
    assert.ok(clock.uncertaintyMs >= 10 && clock.uncertaintyMs < 15, `uncertainty ${clock.uncertaintyMs}`);
    assert.equal(fitClock(points.slice(0, 1)), null);
    const same = fitClock([points[0]!, points[0]!])!;
    assert.equal(same.a, 1);
});

test("track: batches out of the limits are skipped, the rest is still written", () => {
    const { ogg, json } = buildTrack(
        {
            trackId: "trk-12345678",
            speaker: "spk",
            startMs: 42,
            endMs: 82,
            preSkip: 70_000,
            encoder: "wasm",
            stats: null,
        },
        [
            frames(1, 960, [new Uint8Array([1])]),
            frames(2, 2 ** 52, [new Uint8Array([2])]),
            mute(3, 1920, 2 ** 32 - 1),
            frames(4, 0, [new Uint8Array([4])]), // before the first batch
            frames(5, 1920, [new Uint8Array([5])]),
        ],
    );
    const audio = readOgg(ogg)
        .slice(2)
        .flatMap((x) => x.packets);
    assert.deepEqual(
        audio,
        [1, 5].map((x) => Buffer.from([x])),
    );
    assert.equal((JSON.parse(json) as Record<string, unknown>).sampleCount, 2 * 960);
});

test("realign: time the browser did not capture comes back as reported silence", () => {
    const p = (b: number) => new Uint8Array([b]);
    const packets = Array.from({ length: 10 }, (_, i) => p(i));
    const lost: [number, number][] = [[7 * 960, 8 * 960]];
    const at = (sampleIndex: number, wallMs: number) => ({
        sampleIndex,
        clientPerfNowMs: wallMs,
        serverOffsetMs: 1_700_000_000_000,
        rttMs: 10,
    });
    // 100 ms of audio while 300 ms passed: 200 ms (10 packets) go back in before slot 5.
    // 100 ms of audio in 130 ms: within the RTT tolerance, left alone.
    realign(packets, lost, [at(96000, 0), at(96000 + 4800, 300), at(96000 + 9600, 430)], 96000, Infinity);
    assert.equal(packets.length, 20);
    assert.deepEqual(packets.slice(4, 16), [p(4), ...new Array<Uint8Array>(10).fill(SILENCE_PACKET), p(5)]);
    assert.deepEqual(lost, [
        [5 * 960, 15 * 960],
        [17 * 960, 18 * 960],
    ]);
});

test("realign: a slow drift adds up; a point off alone and a fast context do not", () => {
    // Sync points a second apart (50 packets), as the capture sends them; `ahead` is how far the wall clock is ahead.
    const run = (ahead: number[]) => {
        const packets = Array.from({ length: 50 * (ahead.length - 1) }, () => new Uint8Array([1]));
        const lost: [number, number][] = [];
        const syncs = ahead.map((aheadMs, second) => ({
            sampleIndex: second * 48000,
            clientPerfNowMs: second * 1000 + aheadMs,
            serverOffsetMs: 1_700_000_000_000,
            rttMs: 10,
        }));
        realign(packets, lost, syncs, 0, Infinity);
        return lost.map(([from, to]) => [from / 960, (to - from) / 960]);
    };
    // 40 ms lost each second, under the tolerance each time: 80 ms (4 packets) go back at seconds 2 and 4.
    assert.deepEqual(run([0, 40, 80, 120, 160, 200]), [
        [100, 4],
        [204, 4],
    ]);
    // One late timer or RTT spike, up or down (seen in the bench: +95 ms): nothing.
    assert.deepEqual(run([0, 2, 95, -3, 0, 1]), []);
    assert.deepEqual(run([0, 2, -95, -3, 0, 1]), []);
    // A real jump that stays (audio lost for 300 ms) goes back where it happened.
    assert.deepEqual(run([0, 0, 300, 300, 300]), [[100, 15]]);
    // 500 ms fast, then 200 ms lost: the 200 ms come back but for the 60 ms of tolerance.
    assert.deepEqual(run([0, -250, -500, -500, -300, -300]), [[200, 7]]);
});

test("track: sync points no honest browser sends cannot blow the file up", () => {
    const START = 1_700_000_000_000;
    const packet = new Uint8Array([1]);
    // 10 s of audio over `wallMs` of real time, one sync point a second, `offsets` ms off.
    const build = (wallMs: number, offsets: number[], rttMs = 10) =>
        buildTrack(
            {
                trackId: "trk-12345678",
                speaker: "spk",
                startMs: START,
                endMs: START + wallMs,
                preSkip: 312,
                encoder: "webcodecs",
                stats: null,
            },
            offsets.flatMap((offset, s) => [
                frames(s + 1, s * 48000, new Array<Uint8Array>(50).fill(packet)),
                sync(s * 48000, s * 1000, START + offset, rttMs),
            ]),
        );
    const after = (offset: number) => [0, 0, 0, 0, 0, offset, offset, offset, offset, offset];

    // Out of the time the server saw, or not a number: ignored, for the timeline and for the clock.
    for (const offset of [1e12, 1e300, Infinity, -Infinity, NaN]) {
        const { seconds, lostSeconds, clockSlope } = build(10_000, after(offset));
        assert.equal(seconds, 10);
        assert.equal(lostSeconds, 0);
        assert.ok(Math.abs(clockSlope! - 1) < 1e-9, `offset ${offset}: slope ${clockSlope}`);
    }
    assert.equal(build(10_000, after(0), NaN).clockSlope, null);
    // Up and down within that time: each climb would insert 50 s, all of them together add 10 s + 60 s at most.
    const zigzag = build(10_000, [0, 0, 50_000, 50_000, 0, 0, 50_000, 50_000, 0, 0]);
    assert.equal(zigzag.seconds, 80);
    // A real gap still comes back whole, even a long one (1 h = 180 000 packets).
    assert.equal(build(3_610_000, after(3_600_000)).lostSeconds, 3600);
});

test("track: time lost after a long outage still comes back", () => {
    const START = 1_700_000_000_000;
    const second = (s: number) => frames(s + 1, s * 48000, new Array<Uint8Array>(50).fill(new Uint8Array([1])));
    // The browser kept 5 minutes of audio: they open the new file, all at once. Then 10 s live, with 1 s lost halfway.
    const kept = Array.from({ length: 300 }, (_, s) => second(s));
    const live = Array.from({ length: 10 }, (_, s) => [
        second(300 + s),
        sync((300 + s) * 48000, (s < 5 ? s : s + 1) * 1000, START, 10),
    ]);
    const { seconds, lostSeconds, json } = buildTrack(
        {
            trackId: "trk-12345678",
            speaker: "spk",
            startMs: START,
            endMs: START + 11_000,
            preSkip: 312,
            encoder: "webcodecs",
            stats: null,
        },
        [...kept, ...live.flat()],
    );
    assert.equal(seconds, 311);
    assert.equal(lostSeconds, 1);
    assert.deepEqual((JSON.parse(json) as Record<string, unknown>).lostSamples, [[305 * 48000, 306 * 48000]]);
});

test("track: a suspended audio context is filled once, by its index jump", () => {
    const START = 1_700_000_000_000;
    // 5 s, then 30 s suspended (no batch and no sync point), then 5 s: the index has jumped by as much as the clock.
    const entries = [0, 1, 2, 3, 4, 35, 36, 37, 38, 39].flatMap((s, i) => [
        frames(i + 1, s * 48000, new Array<Uint8Array>(50).fill(new Uint8Array([1]))),
        sync(s * 48000, s * 1000, START, 10),
    ]);
    const { seconds, clockSlope, json } = buildTrack(
        {
            trackId: "trk-12345678",
            speaker: "spk",
            startMs: START,
            endMs: START + 40_000,
            preSkip: 312,
            encoder: "webcodecs",
            stats: null,
        },
        entries,
    );
    assert.equal(seconds, 40);
    assert.deepEqual((JSON.parse(json) as Record<string, unknown>).lostSamples, [[5 * 48000, 35 * 48000]]);
    assert.ok(Math.abs(clockSlope! - 1) < 1e-9);
});
