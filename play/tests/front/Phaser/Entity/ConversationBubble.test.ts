// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { type Avatar, ConversationBubble } from "../../../../src/front/Phaser/Entity/ConversationBubble";
import { MINIMUM_DISTANCE } from "../../../../src/front/Enum/EnvironmentVariable";
import type { GameScene } from "../../../../src/front/Phaser/Game/GameScene";

// The real module pulls in the whole media stack; the bubble only uses it for instanceof.
vi.mock("../../../../src/front/Phaser/Entity/RemotePlayer", () => ({ RemotePlayer: class {} }));

// No renderer: the bubble computes its shape but draws nothing.
const scene = { markDirty: () => {} } as unknown as GameScene;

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

/** The target radii as the bubble used to compute them, with atan2, cos and Math.pow per sample and avatar. */
function referenceTargets(avatars: Avatar[]): number[] {
    const [R0, lambda, amp, segments] = [MINIMUM_DISTANCE, 40, 20, 64];
    const inside = avatars.filter((av) => av.inside);
    const cx = inside.reduce((sum, av) => sum + av.x, 0) / inside.length;
    const cy = inside.reduce((sum, av) => sum + av.y, 0) / inside.length;
    return Array.from({ length: segments }, (_, s) => {
        const θ = (s / segments) * Math.PI * 2;
        let target = R0;
        for (const av of avatars) {
            const [dx, dy] = [av.x - cx, av.y - cy];
            const weight =
                (((av.inside ? amp : -amp) * Math.exp(-Math.abs(Math.hypot(dx, dy) - R0) / lambda)) / avatars.length) *
                2;
            const c = Math.cos(θ - Math.atan2(dy, dx));
            target += weight * (c <= 0 ? 0 : Math.pow(c, av.inside ? 2 : 20));
        }
        return target;
    });
}

describe("ConversationBubble", () => {
    it("computes the same shape as the atan2 / cos / pow formula", () => {
        let seed = 1;
        const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
        const layouts: Avatar[][] = [[{ x: 5, y: -3, inside: true }]]; // a lone avatar sits on the center
        for (let i = 0; i < 50; i++) {
            layouts.push(
                Array.from({ length: 1 + Math.floor(random() * 8) }, (_, n) => ({
                    x: (random() - 0.5) * 200,
                    y: (random() - 0.5) * 200,
                    inside: n === 0 || random() < 0.5,
                })),
            );
        }

        for (const avatars of layouts) {
            const bubble = new ConversationBubble(scene, 0, 0, false, [1]);
            bubble.step(avatars, Infinity); // an infinite delta jumps straight to the target shape
            const radii = (bubble as unknown as { radii: number[] }).radii;
            const expected = referenceTargets(avatars);
            const maxDifference = Math.max(...radii.map((r, s) => Math.abs(r - expected[s])));
            expect(maxDifference).toBeLessThan(1e-9);
        }
    });

    it("settles after the same time whatever the frame rate", () => {
        const at60Fps = settleTimeMs(1000 / 60);
        const at9Fps = settleTimeMs(1000 / 9);

        expect(at60Fps).toBeLessThan(1000);
        // Within one slow frame: easing per frame instead took 7 times longer at 9 fps.
        expect(Math.abs(at9Fps - at60Fps)).toBeLessThan(1000 / 9);
    });

    it("reports its center through moved$ when it moves, and only then", () => {
        // GameScene indexes the bubbles in a SpatialMap: a missed move would leave a bubble in the wrong cell.
        const bubble = new ConversationBubble(scene, 0, 0, false, [1, 2]);
        const moves: { x: number; y: number }[] = [];
        const subscription = bubble.moved$.subscribe((position) => moves.push(position));
        const members: Avatar[] = [
            { x: 10, y: 0, inside: true },
            { x: 30, y: 20, inside: true },
        ];

        bubble.step([...members, { x: 500, y: 500, inside: false }], 16); // only members place the center
        bubble.step(members, 16); // same center: no event

        expect(moves).toEqual([{ x: 20, y: 10 }]);
        expect(bubble.getPosition()).toEqual({ x: 20, y: 10 });
        subscription.unsubscribe();
    });
});
