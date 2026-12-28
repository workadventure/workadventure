// @vitest-environment node
import { bench, describe } from "vitest";
import { AvailabilityStatus, PusherToFrontWebSocketMessage, type SubMessage } from "@workadventure/messages";
import { EncodedBatchEntry, encodeBatchFrame } from "../../src/pusher/services/BatchFrame";

/**
 * Benchmarks zone batch fan-out encoding: baseline generated `PusherToFrontWebSocketMessage.encode` per watching
 * socket vs. `new EncodedBatchEntry` once per shared event + `encodeBatchFrame` per watching socket.
 *
 * Every `BatchFrame` iteration includes the `new EncodedBatchEntry` cost for all events in that tick so cache creation
 * is paid on every sample rather than amortized away.
 *
 * Run with `cd play && npx vitest bench --run tests/pusher/BatchFrame.bench.ts`.
 *
 * Measured on Node v26.10.0 (`@vitest-environment node`, 2026-12-07):
 * - 50 moves x 10 watchers:                 2,077 -> 12,952 ops/s (0.48 -> 0.08 ms,  6.2x)
 * - 50 moves x 200 watchers:                  167 ->  2,062 ops/s (5.98 -> 0.49 ms, 12.3x)
 * - 300-bot tick (125m + 55g) x 300w:        19.2 ->    439 ops/s (52.0 -> 2.28 ms, 22.8x)
 * - 20 joins (textures + vars) x 200w:       34.0 ->    646 ops/s (29.4 -> 1.55 ms, 19.0x)
 * - worst case: 50 moves x 1 watcher:      20,732 -> 20,922 ops/s (0.05 -> 0.05 ms,  1.0x)
 */

function makeMove(index: number): SubMessage {
    return {
        message: {
            $case: "userMovedMessage",
            userMovedMessage: {
                userId: 1000 + index,
                position: {
                    x: 1200 + (index % 500),
                    y: 800 + (index % 300),
                    direction: index % 4,
                    moving: true,
                },
            },
        },
    };
}

function makeGroupUpdate(index: number): SubMessage {
    return {
        message: {
            $case: "groupUpdateMessage",
            groupUpdateMessage: {
                groupId: 500 + index,
                groupSize: 3,
                position: { x: 1000 + index * 2, y: 600 + index },
                locked: false,
                userIds: [1000 + index, 1001 + index, 1002 + index],
            },
        },
    };
}

function makeJoin(index: number): SubMessage {
    return {
        message: {
            $case: "userJoinedMessage",
            userJoinedMessage: {
                userId: 1000 + index,
                name: `Participant ${index}`,
                characterTextures: [
                    {
                        id: "body_1",
                        url: "https://play.workadventure.localhost/resources/characters/pipoya/Male_01.png",
                    },
                    {
                        id: "eyes_1",
                        url: "https://play.workadventure.localhost/resources/characters/pipoya/Eyes_01.png",
                    },
                    {
                        id: "hair_1",
                        url: "https://play.workadventure.localhost/resources/characters/pipoya/Hair_01.png",
                    },
                ],
                position: { x: 1200 + index, y: 800 + index, direction: 1, moving: false },
                availabilityStatus: AvailabilityStatus.ONLINE,
                visitCardUrl: "",
                companionTexture: undefined,
                userUuid: `00000000-0000-4000-8000-${String(index).padStart(12, "0")}`,
                outlineColor: 0,
                hasOutline: false,
                variables: { team: "engineering", role: "member" },
                chatID: `@user${index}:matrix.workadventure.localhost`,
                sayMessage: undefined,
            },
        },
    };
}

function encodeBaselineFrame(nonce: number, payload: SubMessage[]): Uint8Array {
    return PusherToFrontWebSocketMessage.encode({
        nonce,
        message: {
            message: {
                $case: "batchMessage",
                batchMessage: { event: "", payload },
            },
        },
    }).finish();
}

function runBaselineTick(watchers: number, buildBatch: () => SubMessage[]): number {
    const batch = buildBatch();
    let totalBytes = 0;
    for (let socket = 1; socket <= watchers; socket += 1) {
        totalBytes += encodeBaselineFrame(socket, batch).byteLength;
    }
    return totalBytes;
}

function runBatchFrameTick(watchers: number, buildBatch: () => SubMessage[]): number {
    const entries = buildBatch().map((subMessage) => new EncodedBatchEntry(subMessage));
    let totalBytes = 0;
    for (let socket = 1; socket <= watchers; socket += 1) {
        totalBytes += encodeBatchFrame(socket, entries).byteLength;
    }
    return totalBytes;
}

const build50Moves = () => Array.from({ length: 50 }, (_, index) => makeMove(index));
const build300BotTick = () => [
    ...Array.from({ length: 125 }, (_, index) => makeMove(index)),
    ...Array.from({ length: 55 }, (_, index) => makeGroupUpdate(index)),
];
const build20Joins = () => Array.from({ length: 20 }, (_, index) => makeJoin(index));

describe("BatchFrame fan-out encoding", () => {
    bench("50 moves x 10 watchers — baseline", () => {
        runBaselineTick(10, build50Moves);
    });

    bench("50 moves x 10 watchers — BatchFrame", () => {
        runBatchFrameTick(10, build50Moves);
    });

    bench("50 moves x 200 watchers — baseline", () => {
        runBaselineTick(200, build50Moves);
    });

    bench("50 moves x 200 watchers — BatchFrame", () => {
        runBatchFrameTick(200, build50Moves);
    });

    bench("300-bot 100ms tick (125 moves + 55 groups) x 300 watchers — baseline", () => {
        runBaselineTick(300, build300BotTick);
    });

    bench("300-bot 100ms tick (125 moves + 55 groups) x 300 watchers — BatchFrame", () => {
        runBatchFrameTick(300, build300BotTick);
    });

    bench("20 joins (textures + vars) x 200 watchers — baseline", () => {
        runBaselineTick(200, build20Joins);
    });

    bench("20 joins (textures + vars) x 200 watchers — BatchFrame", () => {
        runBatchFrameTick(200, build20Joins);
    });

    bench("worst case: 50 moves x 1 watcher — baseline", () => {
        runBaselineTick(1, build50Moves);
    });

    bench("worst case: 50 moves x 1 watcher — BatchFrame", () => {
        runBatchFrameTick(1, build50Moves);
    });
});
