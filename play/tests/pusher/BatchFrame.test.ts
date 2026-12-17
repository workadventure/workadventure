import { describe, expect, it } from "vitest";
import { PusherToFrontWebSocketMessage, type SubMessage } from "@workadventure/messages";
import { EncodedBatchEntry, encodeBatchFrame, type BatchEntry } from "../../src/pusher/services/BatchFrame";

/** What the generated codec writes for a whole batch frame: the bytes encodeBatchFrame has to equal. */
function generatedFrame(nonce: number, payload: SubMessage[]): Uint8Array {
    return PusherToFrontWebSocketMessage.encode({
        nonce,
        message: { message: { $case: "batchMessage", batchMessage: { event: "", payload } } },
    }).finish();
}

describe("encodeBatchFrame", () => {
    it("writes the bytes of the generated codec, in every mix of encoded and plain sub-messages", () => {
        const raw: SubMessage[] = [
            { message: { $case: "userLeftMessage", userLeftMessage: { userId: 1 } } },
            // Long enough for the batch length to take more than one varint byte.
            { message: { $case: "errorMessage", errorMessage: { message: "x".repeat(200) } } },
            { message: { $case: "userLeftMessage", userLeftMessage: { userId: 300 } } },
        ];

        for (let arrangement = 0; arrangement < 2 ** raw.length; arrangement += 1) {
            const payload: BatchEntry[] = raw.map((subMessage, index) =>
                (arrangement >> index) & 1 ? new EncodedBatchEntry(subMessage) : subMessage,
            );

            expect(Buffer.from(encodeBatchFrame(9, payload)).toString("hex"), `arrangement ${arrangement}`).toBe(
                Buffer.from(generatedFrame(9, raw)).toString("hex"),
            );
        }
    });
});
