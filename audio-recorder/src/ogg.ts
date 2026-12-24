// Ogg Opus writer (RFC 3533 framing, RFC 7845 headers) for a single mono stream.

const CRC_TABLE = (() => {
    const table = new Uint32Array(256);
    for (let i = 0; i < 256; i++) {
        let r = i << 24;
        for (let j = 0; j < 8; j++) r = r & 0x80000000 ? (r << 1) ^ 0x04c11db7 : r << 1;
        table[i] = r >>> 0;
    }
    return table;
})();

export function oggCrc(bytes: Uint8Array): number {
    let crc = 0;
    for (const byte of bytes) crc = ((crc << 8) ^ CRC_TABLE[((crc >>> 24) ^ byte) & 0xff]!) >>> 0;
    return crc;
}

const SERIAL = 0x5741_4143; // any constant: one logical stream per file
const MAX_PACKETS_PER_PAGE = 50; // one second of 20 ms packets

function page(packets: Uint8Array[], granule: bigint, sequence: number, flags: number): Buffer {
    const lacing: number[] = [];
    for (const p of packets) {
        for (let left = p.length; ; left -= 255) {
            lacing.push(Math.min(left, 255));
            if (left < 255) break;
        }
    }
    if (lacing.length > 255) throw new Error("Ogg page overflow");
    const header = Buffer.alloc(27 + lacing.length);
    header.write("OggS", 0, "latin1");
    header[5] = flags;
    header.writeBigInt64LE(granule, 6);
    header.writeUInt32LE(SERIAL, 14);
    header.writeUInt32LE(sequence, 18);
    header[26] = lacing.length;
    Buffer.from(lacing).copy(header, 27);
    const out = Buffer.concat([header, ...packets]);
    out.writeUInt32LE(oggCrc(out), 22);
    return out;
}

export function opusHead(preSkip: number): Buffer {
    const head = Buffer.alloc(19);
    head.write("OpusHead", 0, "latin1");
    head[8] = 1; // version
    head[9] = 1; // channels
    head.writeUInt16LE(preSkip, 10);
    head.writeUInt32LE(48000, 12);
    head.writeInt16LE(0, 16); // output gain
    head[18] = 0; // mapping family
    return head;
}

function opusTags(): Buffer {
    const vendor = Buffer.from("workadventure-audio-capture", "utf8");
    const tags = Buffer.alloc(8 + 4 + vendor.length + 4);
    tags.write("OpusTags", 0, "latin1");
    tags.writeUInt32LE(vendor.length, 8);
    vendor.copy(tags, 12);
    return tags;
}

/** Every packet is 20 ms (960 samples). Returns the whole file. */
export function writeOggOpus(packets: Uint8Array[], preSkip: number): Buffer {
    const pages = [page([opusHead(preSkip)], 0n, 0, 0x02), page([opusTags()], 0n, 1, 0)];
    let samples = 0;
    let chunk: Uint8Array[] = [];
    let lacing = 0;
    const flush = (eos: boolean) => {
        samples += chunk.length * 960;
        pages.push(page(chunk, BigInt(preSkip + samples), pages.length, eos ? 0x04 : 0));
        chunk = [];
        lacing = 0;
    };
    for (const packet of packets) {
        const needed = Math.floor(packet.length / 255) + 1;
        if (chunk.length === MAX_PACKETS_PER_PAGE || lacing + needed > 255) flush(false);
        chunk.push(packet);
        lacing += needed;
    }
    flush(true);
    return Buffer.concat(pages);
}
