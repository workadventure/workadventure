import { BatchMessage, PusherToFrontWebSocketMessage, type SubMessage } from "@workadventure/messages";

/*
 * A batch frame is a PusherToFrontWebSocketMessage { nonce = 1; message = 2 } wrapping a
 * ServerToClientMessage { batchMessage = 1 } wrapping a BatchMessage { event = 1; payload = 2, repeated }.
 *
 * In protobuf wire format, a repeated field is the concatenation of its length-delimited entries, so each shared
 * sub-message can be encoded once as a BatchMessage entry and copied verbatim into every watcher's frame via
 * BinaryWriter.raw(). Using PusherToFrontWebSocketMessage.encode and BinaryWriter keeps uint32 nonce validation and
 * varint framing inside the protobuf runtime.
 */
const MESSAGE_TAG = 0x12; // PusherToFrontWebSocketMessage.message: field 2, length-delimited
const BATCH_MESSAGE_TAG = 0x0a; // ServerToClientMessage.batchMessage: field 1, length-delimited

/**
 * Nominal wrapper around pre-encoded BatchMessage payload entry bytes so batch entries stay structurally distinct
 * from raw SubMessage objects.
 */
export class EncodedBatchEntry {
    public readonly bytes: Uint8Array;

    public constructor(bytes: Uint8Array) {
        this.bytes = bytes;
    }
}

export type BatchEntry = SubMessage | EncodedBatchEntry;

/**
 * Encodes a sub-message shared across multiple sockets once as a BatchMessage entry.
 * The sub-message must not be modified afterwards.
 */
export function encodeBatchEntry(subMessage: SubMessage): EncodedBatchEntry {
    return new EncodedBatchEntry(BatchMessage.encode({ event: "", payload: [subMessage] }).finish());
}

/**
 * Assembles one socket's batch frame by writing its per-socket nonce envelope and copying any pre-encoded
 * EncodedBatchEntry bytes directly, while encoding unshared SubMessage entries inline.
 */
export function encodeBatchFrame(nonce: number, entries: readonly BatchEntry[]): Uint8Array<ArrayBuffer> {
    const writer = PusherToFrontWebSocketMessage.encode({ nonce, message: undefined });
    writer.uint32(MESSAGE_TAG).fork();
    writer.uint32(BATCH_MESSAGE_TAG).fork();
    for (const entry of entries) {
        if (entry instanceof EncodedBatchEntry) {
            writer.raw(entry.bytes);
        } else {
            BatchMessage.encode({ event: "", payload: [entry] }, writer);
        }
    }
    return writer.join().join().finish();
}
