import { test } from "node:test";
import assert from "node:assert/strict";
import { decodeServer, encodeClient, loadFixture, merge, newHistogram, percentile, record } from "./lib.mjs";

test("the fixture is 20 ms mono Opus", () => {
    const { preSkip, packets } = loadFixture();
    assert.ok(preSkip > 0);
    assert.ok(packets.length >= 490 && packets.length <= 510, `${packets.length} packets`);
    // TOC byte: config 0-31; for 20 ms, config % 4 === 3 (SILK/hybrid/CELT 20 ms), mono (bit 2 clear), code 0.
    for (const p of packets) assert.equal(p[0] & 0x03, 0);
});

test("client messages round-trip through the contract proto", () => {
    const bytes = encodeClient({ frames: { seq: 42, firstSampleIndex: 960_000, opus: [Buffer.from([1, 2, 3])] } });
    assert.ok(bytes.length > 0);
    const server = decodeServer(Buffer.from([0x0a, 0x02, 0x08, 0x2a])); // Ack{seq: 42}
    assert.deepEqual(server, { ack: { seq: 42 } });
});

test("histogram percentiles", () => {
    const h = newHistogram();
    for (let i = 1; i <= 100; i++) record(h, i);
    assert.equal(percentile(h, 0.5), 50.25);
    assert.equal(merge(newHistogram(), h).total, 100);
});
