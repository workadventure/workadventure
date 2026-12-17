import { afterEach, describe, expect, it, vi } from "vitest";
import { BatchMessage, PusherToFrontWebSocketMessage, SubMessage } from "@workadventure/messages";
import { encodeBatchEntry, encodeBatchFrame, type BatchEntry } from "../../src/pusher/services/BatchFrame";

/** What the generated codec writes for a whole batch frame: the bytes encodeBatchFrame has to equal. */
function generatedFrame(nonce: number, payload: SubMessage[]): Uint8Array {
    return PusherToFrontWebSocketMessage.encode({
        nonce,
        message: { message: { $case: "batchMessage", batchMessage: { event: "", payload } } },
    }).finish();
}

function expectSameBytes(actual: Uint8Array, expected: Uint8Array): void {
    expect(
        Buffer.from(actual).equals(Buffer.from(expected)),
        `${actual.length} bytes, expected ${expected.length}`,
    ).toBe(true);
}

function error(message: string): SubMessage {
    return { message: { $case: "errorMessage", errorMessage: { message } } };
}

function userLeft(userId: number): SubMessage {
    return { message: { $case: "userLeftMessage", userLeftMessage: { userId } } };
}

/** The length of the BatchMessage that holds one error whose text is `textLength` characters long. */
function batchLengthOfError(textLength: number): number {
    return BatchMessage.encode({ event: "", payload: [error("x".repeat(textLength))] }).finish().length;
}

describe("encodeBatchFrame", () => {
    afterEach(() => vi.restoreAllMocks());

    it("writes the bytes of the generated codec for sub-messages that were encoded once", () => {
        const raw = [userLeft(1), error("a fault"), userLeft(300)];
        const payload = raw.map((subMessage) => encodeBatchEntry(subMessage));

        expectSameBytes(encodeBatchFrame(1, payload), generatedFrame(1, raw));
    });

    it("writes the bytes of the generated codec for sub-messages that were not encoded once", () => {
        const payload = [userLeft(1), error("a fault"), userLeft(300)];

        expectSameBytes(encodeBatchFrame(1, payload), generatedFrame(1, payload));
    });

    it("keeps the order of a batch that mixes both, in every arrangement of three sub-messages", () => {
        for (let arrangement = 0; arrangement < 8; arrangement += 1) {
            const raw = [userLeft(1), error("a fault"), userLeft(300)];
            const payload: BatchEntry[] = raw.map((subMessage, index) =>
                Math.floor(arrangement / 2 ** index) % 2 === 1 ? encodeBatchEntry(subMessage) : subMessage,
            );

            expectSameBytes(encodeBatchFrame(9, payload), generatedFrame(9, raw));
        }
    });

    it("writes a sub-message that holds nothing as an entry of length 0", () => {
        const raw = [{ message: undefined }, { message: undefined }];
        const payload: BatchEntry[] = [encodeBatchEntry(raw[0]), raw[1]];

        expectSameBytes(encodeBatchFrame(1, payload), generatedFrame(1, raw));
    });

    it("writes a batch without a sub-message as the generated codec does", () => {
        expectSameBytes(encodeBatchFrame(1, []), generatedFrame(1, []));
    });

    it.each([1, 127, 128, 16_383, 16_384, 2_097_151, 2_097_152, 268_435_455, 268_435_456, 4_294_967_295])(
        "writes the nonce %i as the generated codec does",
        (nonce) => {
            const payload = [userLeft(1)];

            expectSameBytes(encodeBatchFrame(nonce, payload), generatedFrame(nonce, payload));
        },
    );

    it("refuses a nonce that is not a uint32, as the generated codec does, instead of wrapping it", () => {
        const payload = [userLeft(1)];

        for (const nonce of [-1, 1.5, 4_294_967_296, Number.NaN, Number.POSITIVE_INFINITY]) {
            expect(() => encodeBatchFrame(nonce, payload), `nonce ${nonce}`).toThrow();
            expect(() => generatedFrame(nonce, payload), `codec, nonce ${nonce}`).toThrow();
        }
    });

    it("leaves the nonce out when it is 0, as the generated codec does", () => {
        const payload = [userLeft(1)];

        expectSameBytes(encodeBatchFrame(0, payload), generatedFrame(0, payload));
    });

    // The two wrappers hold the length of the batch as a varint, which gains a byte at 128, 16384 and 2^21 bytes.
    it.each([128, 16_384, 2_097_152])("writes a batch whose length goes from below to above %i bytes", (boundary) => {
        let textLength = boundary - 15;
        while (batchLengthOfError(textLength) < boundary) {
            textLength += 1;
        }
        const around = [textLength - 2, textLength - 1, textLength, textLength + 1];
        const lengths = around.map(batchLengthOfError);
        expect(lengths.some((length) => length < boundary)).toBe(true);
        expect(lengths.some((length) => length >= boundary)).toBe(true);

        for (const length of around) {
            const notShared = [error("x".repeat(length))];

            expectSameBytes(encodeBatchFrame(5, notShared), generatedFrame(5, notShared));
            const shared = notShared.map((subMessage) => encodeBatchEntry(subMessage));
            expectSameBytes(encodeBatchFrame(5, shared), generatedFrame(5, notShared));
        }
    });

    it("does not encode a sub-message that was encoded once again, whatever the number of frames it goes into", () => {
        const subMessage = encodeBatchEntry(userLeft(42));
        const encode = vi.spyOn(SubMessage, "encode");

        for (let socket = 0; socket < 50; socket += 1) {
            encodeBatchFrame(socket + 1, [subMessage]);
        }

        expect(encode).not.toHaveBeenCalled();
    });

    it("encodes only unshared sub-messages for each frame without re-encoding pre-encoded entries", () => {
        const notShared = [userLeft(1), userLeft(2)];
        const shared = encodeBatchEntry(userLeft(3));
        const encodeSubMessage = vi.spyOn(SubMessage, "encode");

        encodeBatchFrame(1, [...notShared, shared]);
        encodeBatchFrame(2, [...notShared, shared]);

        expect(encodeSubMessage).toHaveBeenCalledTimes(4);
    });

    it("writes the bytes of the generated codec for large batches of shared and unshared sub-messages", () => {
        // Deterministic pseudo-random sizes and arrangements, so a failure can be replayed.
        let seed = 7153;
        const random = (max: number): number => {
            seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648;
            return seed % max;
        };
        for (let frame = 0; frame < 50; frame += 1) {
            const raw = Array.from({ length: random(400) }, () =>
                random(3) === 0 ? error("x".repeat(random(3_000))) : userLeft(random(1_000_000)),
            );
            const payload: BatchEntry[] = raw.map((subMessage) =>
                random(4) === 0 ? subMessage : encodeBatchEntry(subMessage),
            );
            const nonce = random(2_147_483_647);

            expectSameBytes(encodeBatchFrame(nonce, payload), generatedFrame(nonce, raw));
        }
    });

    it("returns a frame that owns a buffer of exactly its size", () => {
        const frame = encodeBatchFrame(3, [encodeBatchEntry(userLeft(1)), userLeft(2)]);

        expect(frame.byteOffset).toBe(0);
        expect(frame.buffer.byteLength).toBe(frame.byteLength);
    });

    it("builds a frame that the frames built after it do not change", () => {
        const subMessage = encodeBatchEntry(userLeft(42));
        const first = encodeBatchFrame(1, [subMessage]);
        const copy = Uint8Array.from(first);

        encodeBatchFrame(2, [subMessage]);

        expectSameBytes(first, copy);
    });
});
