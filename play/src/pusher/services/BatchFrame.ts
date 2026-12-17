import { BatchMessage, type SubMessage } from "@workadventure/messages";

/*
 * A batch frame is a PusherToFrontWebSocketMessage { nonce = 1; message = 2 } wrapping a
 * ServerToClientMessage { batchMessage = 1 } wrapping a BatchMessage { event = 1; payload = 2, repeated }.
 *
 * In protobuf wire format, a repeated field is the concatenation of its length-delimited entries, so each shared
 * sub-message can be encoded once as a BatchMessage entry and copied verbatim into every watcher's frame. The frame is
 * written straight into one buffer of its final size: BinaryWriter's fork()/join() would copy the whole batch once per
 * wrapper and once more in finish().
 */
const NONCE_TAG = 0x08; // PusherToFrontWebSocketMessage.nonce: field 1, varint
const MESSAGE_TAG = 0x12; // PusherToFrontWebSocketMessage.message: field 2, length-delimited
const BATCH_MESSAGE_TAG = 0x0a; // ServerToClientMessage.batchMessage: field 1, length-delimited
const UINT32_MAX = 0xffffffff;

function varintLength(value: number): number {
    return value < 0x80 ? 1 : value < 0x4000 ? 2 : value < 0x200000 ? 3 : value < 0x10000000 ? 4 : 5;
}

function writeVarint(buffer: Uint8Array, offset: number, value: number): number {
    while (value > 0x7f) {
        buffer[offset++] = (value & 0x7f) | 0x80;
        value = value >>> 7;
    }
    buffer[offset++] = value;
    return offset;
}

/**
 * Nominal wrapper around pre-encoded BatchMessage payload entry bytes so batch entries stay structurally distinct
 * from raw SubMessage objects. Callers must not mutate `bytes`.
 */
export class EncodedBatchEntry {
    public readonly bytes: Uint8Array;

    private constructor(bytes: Uint8Array) {
        this.bytes = bytes;
    }

    public static fromSubMessage(subMessage: SubMessage): EncodedBatchEntry {
        return new EncodedBatchEntry(BatchMessage.encode({ event: "", payload: [subMessage] }).finish());
    }
}

export type BatchEntry = SubMessage | EncodedBatchEntry;

/**
 * Encodes a sub-message shared across multiple sockets once as a BatchMessage entry.
 * Serialization happens eagerly so later mutations to `subMessage` do not affect the returned entry; callers must not
 * mutate `entry.bytes`.
 */
export function encodeBatchEntry(subMessage: SubMessage): EncodedBatchEntry {
    return EncodedBatchEntry.fromSubMessage(subMessage);
}

/**
 * Assembles one socket's batch frame by writing its per-socket nonce envelope and copying any pre-encoded
 * EncodedBatchEntry bytes directly, while encoding unshared SubMessage entries inline.
 * Writes the same bytes as PusherToFrontWebSocketMessage.encode() would for the whole frame.
 */
export function encodeBatchFrame(nonce: number, entries: readonly BatchEntry[]): Uint8Array<ArrayBuffer> {
    // Same check as the protobuf runtime's uint32(): refuse rather than wrap.
    if (!Number.isInteger(nonce) || nonce < 0 || nonce > UINT32_MAX) {
        throw new Error("invalid uint32: " + nonce);
    }

    const parts = new Array<Uint8Array>(entries.length);
    let batchLength = 0;
    for (let i = 0; i < entries.length; i++) {
        const entry = entries[i];
        const bytes =
            entry instanceof EncodedBatchEntry
                ? entry.bytes
                : BatchMessage.encode({ event: "", payload: [entry] }).finish();
        parts[i] = bytes;
        batchLength += bytes.length;
    }
    const messageLength = 1 + varintLength(batchLength) + batchLength;
    const nonceLength = nonce === 0 ? 0 : 1 + varintLength(nonce);

    const frame = new Uint8Array(nonceLength + 1 + varintLength(messageLength) + messageLength);
    let offset = 0;
    if (nonce !== 0) {
        frame[offset++] = NONCE_TAG;
        offset = writeVarint(frame, offset, nonce);
    }
    frame[offset++] = MESSAGE_TAG;
    offset = writeVarint(frame, offset, messageLength);
    frame[offset++] = BATCH_MESSAGE_TAG;
    offset = writeVarint(frame, offset, batchLength);
    for (const bytes of parts) {
        frame.set(bytes, offset);
        offset += bytes.length;
    }
    return frame;
}
