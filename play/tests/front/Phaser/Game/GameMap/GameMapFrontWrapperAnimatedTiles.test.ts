// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import type Phaser from "phaser";
import { GameMapFrontWrapper } from "../../../../../src/front/Phaser/Game/GameMap/GameMapFrontWrapper";

const animationFrames = [
    { tileid: 2, duration: 660 },
    { tileid: 3, duration: 220 },
];

function createTileset(override?: Partial<{ getAnimatedTileId: (gid: number, ms: number) => number | null }>) {
    return {
        firstgid: 5,
        tileData: { 2: { animation: animationFrames } },
        getAnimatedTileId(gid: number, elapsedMs: number): number | null {
            if (gid !== 7) {
                return gid;
            }
            let elapsed = elapsedMs % 880;
            for (const frame of animationFrames) {
                if (elapsed < frame.duration) {
                    return 5 + frame.tileid;
                }
                elapsed -= frame.duration;
            }
            return gid;
        },
        ...override,
    };
}

function createLayer(cells: Array<[number, number, number]>, extra: Record<string, unknown> = {}) {
    const data = Array.from({ length: 20 }, () => Array.from({ length: 30 }, () => ({ index: -1 })));
    for (const [x, y, index] of cells) {
        data[y][x] = { index };
    }
    const tileset = createTileset();
    return {
        visible: true,
        alpha: 1,
        x: 0,
        y: 0,
        scaleX: 1,
        scaleY: 1,
        scrollFactorX: 1,
        scrollFactorY: 1,
        timeElapsed: 0,
        tileset: [tileset],
        gidMap: { 6: tileset, 7: tileset },
        layer: { data },
        setTimerPaused: vi.fn(),
        ...extra,
    };
}

function createWrapper(layers: unknown[]): GameMapFrontWrapper {
    const wrapper = Object.create(GameMapFrontWrapper.prototype) as GameMapFrontWrapper;
    const raw = wrapper as unknown as Record<string, unknown>;
    raw.phaserLayers = layers;
    raw.phaserMap = { tileWidth: 32, tileHeight: 32 };
    raw.animatedTileCells = undefined;
    raw.hasUnsupportedAnimatedLayer = false;
    raw.shownAnimatedFrameByLayer = new WeakMap();
    return wrapper;
}

const view = { x: 0, y: 0, width: 320, height: 192 } as Phaser.Geom.Rectangle;

describe("GameMapFrontWrapper.shouldRedrawTileAnimations", () => {
    it("returns false for off-viewport animated tiles and O(1) false for empty index", () => {
        const emptyWrapper = createWrapper([createLayer([[4, 3, 6]])]);
        expect(emptyWrapper.shouldRedrawTileAnimations(view)).toBe(false);

        const offscreenWrapper = createWrapper([createLayer([[25, 15, 7]])]);
        expect(offscreenWrapper.shouldRedrawTileAnimations(view)).toBe(false);
    });

    it("returns true only when an on-viewport animated tile changes frame", () => {
        const layer = createLayer([[4, 3, 7]]);
        const wrapper = createWrapper([layer]);

        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(true);
        layer.timeElapsed = 300;
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(false);
        layer.timeElapsed = 700;
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(true);
    });

    it("respects layer scaleX and scaleY offsets", () => {
        // Tile at (12, 6) at scale 1 is at x=384 (outside view 0..320+32=352).
        // With scaleX=0.5, x=192, which is inside the viewport.
        const scaledLayer = createLayer([[12, 6, 7]], { scaleX: 0.5, scaleY: 0.5 });
        const wrapper = createWrapper([scaledLayer]);
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(true);
    });

    it("skips zero-scale layers and falls back to true on negative scales", () => {
        const zeroScale = createWrapper([createLayer([[4, 3, 7]], { scaleX: 0 })]);
        expect(zeroScale.shouldRedrawTileAnimations(view)).toBe(false);

        const negativeScale = createWrapper([createLayer([[25, 15, 7]], { scaleX: -1 })]);
        expect(negativeScale.shouldRedrawTileAnimations(view)).toBe(true);
    });

    it("invalidates the index when setTileAnimationsPaused is called", () => {
        const layer = createLayer([[4, 3, 7]]);
        const wrapper = createWrapper([layer]);
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(true);
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(false);

        wrapper.setTileAnimationsPaused(false);
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(true);
    });

    it("skips null returns from getAnimatedTileId without throwing", () => {
        const nullTileset = createTileset({ getAnimatedTileId: () => null });
        const layer = createLayer([[4, 3, 7]], { tileset: [nullTileset], gidMap: { 7: nullTileset } });
        const wrapper = createWrapper([layer]);
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(false);
    });

    it("resets shown frames on invalidateAnimatedTiles and picks up setTiles mutations", () => {
        const layer = createLayer([]);
        const wrapper = createWrapper([layer]);
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(false);

        layer.layer.data[2][2] = { index: 7 };
        wrapper.invalidateAnimatedTiles();
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(true);

        // Calling invalidateAnimatedTiles (as setTileAnimationsPaused does) forces a fresh redraw.
        wrapper.invalidateAnimatedTiles();
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(true);
    });

    it("supports TilemapGPULayer single-tileset path", () => {
        const gpuTileset = createTileset();
        const gpuLayer = createLayer([[4, 3, 7]], {
            tileset: gpuTileset,
            gidMap: [],
            generateLayerDataTexture: vi.fn(),
        });
        const wrapper = createWrapper([gpuLayer]);
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(true);
        gpuLayer.timeElapsed = 300;
        expect(wrapper.shouldRedrawTileAnimations(view)).toBe(false);
    });

    it("falls back to true when worldView is missing or a parallax layer has animated tiles", () => {
        const wrapper = createWrapper([createLayer([[4, 3, 7]])]);
        expect(wrapper.shouldRedrawTileAnimations(undefined)).toBe(true);

        const parallaxWrapper = createWrapper([createLayer([[25, 15, 7]], { scrollFactorX: 0.5 })]);
        expect(parallaxWrapper.shouldRedrawTileAnimations(view)).toBe(true);
    });
});
