// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { ConversationBubble } from "../../../../src/front/Phaser/Entity/ConversationBubble";
import type { GameScene } from "../../../../src/front/Phaser/Game/GameScene";

// The real module pulls in the whole media stack; the bubble only uses it for instanceof.
vi.mock("../../../../src/front/Phaser/Entity/RemotePlayer", () => ({ RemotePlayer: class {} }));

// No renderer: the bubble computes its shape but draws nothing.
const scene = {
    sys: { queueDepthSort: () => {} },
    add: { existing: () => {} },
    markDirty: () => {},
} as unknown as GameScene;

/** Steps a bubble at a fixed frame duration until its jelly settles. */
function settleTimeMs(frameMs: number): number {
    const bubble = new ConversationBubble(scene, 0, 0, false, [1]);
    let elapsed = 0;
    do {
        bubble.step([{ x: 0, y: 0, inside: true }], frameMs);
        elapsed += frameMs;
    } while (bubble.isAnimating && elapsed < 10_000);
    return elapsed;
}

describe("ConversationBubble", () => {
    it("settles after the same time whatever the frame rate", () => {
        const at60Fps = settleTimeMs(1000 / 60);
        const at9Fps = settleTimeMs(1000 / 9);

        expect(at60Fps).toBeLessThan(1000);
        // Within one slow frame: easing per frame instead took 7 times longer at 9 fps.
        expect(Math.abs(at9Fps - at60Fps)).toBeLessThan(1000 / 9);
    });
});
