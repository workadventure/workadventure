import { describe, expect, it, vi } from "vitest";
import type * as Phaser from "phaser";
import type { RenderableTilemapLayer } from "../../../../../src/front/Phaser/Game/GameMap/TileAnimations";
import { TileAnimations } from "../../../../../src/front/Phaser/Game/GameMap/TileAnimations";

// 100x100 tiles of 32 px: 10x10 zones of 10x10 tiles.
const map = { tileWidth: 32, tileHeight: 32, width: 100, height: 100 } as Phaser.Tilemaps.Tilemap;

// gid 7 is animated, gid 6 is not.
function createTileset(tileSize = 32) {
    return {
        firstgid: 5,
        tileWidth: tileSize,
        tileHeight: tileSize,
        tileOffset: { x: 0, y: 0 },
        tileData: { 2: { animation: [{ duration: 200 }, { duration: 100 }] } },
    };
}

function createLayer(
    tiles: Array<[number, number, number]>,
    options: { x?: number; scrollFactorX?: number; tileSize?: number } = {},
) {
    const data = Array.from({ length: 100 }, () => Array.from({ length: 100 }, () => ({ index: -1 })));
    for (const [x, y, index] of tiles) {
        data[y][x] = { index };
    }
    return {
        x: options.x ?? 0,
        y: 0,
        scrollFactorX: options.scrollFactorX ?? 1,
        scrollFactorY: 1,
        tileset: [createTileset(options.tileSize)],
        layer: { data },
        setTimerPaused: vi.fn(),
    } as unknown as RenderableTilemapLayer;
}

const topLeftView = { x: 0, y: 0, width: 600, height: 600 };

describe("TileAnimations", () => {
    it("is in view only when a zone holding an animated tile is on screen", () => {
        const animations = new TileAnimations(
            [
                createLayer([
                    [3, 3, 6],
                    [50, 50, 7],
                ]),
            ],
            map,
        );

        expect(animations.isAnimatedTileInView(topLeftView)).toBe(false);
        expect(animations.isAnimatedTileInView({ x: 1400, y: 1400, width: 600, height: 600 })).toBe(true);
        expect(animations.getRefreshDelay()).toBe(100);
    });

    it("counts an oversized animated tile that reaches into the view from the zone before", () => {
        // Tile x=9 starts at 288 px, in zone 0, and is drawn 64 px wide, up to 352 px.
        const view = { x: 330, y: 0, width: 300, height: 300 };
        expect(new TileAnimations([createLayer([[9, 0, 7]])], map).isAnimatedTileInView(view)).toBe(false);
        expect(new TileAnimations([createLayer([[9, 0, 7]], { tileSize: 64 })], map).isAnimatedTileInView(view)).toBe(
            true,
        );
    });

    it("takes the layer offset into account, even when negative", () => {
        // Tile x=50 of a layer moved 1600 px left is drawn at 0 px.
        const animations = new TileAnimations([createLayer([[50, 0, 7]], { x: -1600 })], map);

        expect(animations.isAnimatedTileInView(topLeftView)).toBe(true);
        expect(animations.isAnimatedTileInView({ x: 1400, y: 0, width: 600, height: 600 })).toBe(false);
    });

    it("flags the zone of an animated tile put after the zones were built", () => {
        const layer = createLayer([]);
        const animations = new TileAnimations([layer], map);
        expect(animations.isAnimatedTileInView(topLeftView)).toBe(false);

        layer.layer.data[2][2] = { index: 7 } as Phaser.Tilemaps.Tile;
        animations.onTilePut(layer, 2, 2, 7);

        expect(animations.isAnimatedTileInView(topLeftView)).toBe(true);
    });

    it("is always in view when an animated tile sits on a parallax layer", () => {
        const animations = new TileAnimations([createLayer([[90, 90, 7]], { scrollFactorX: 0.5 })], map);

        expect(animations.isAnimatedTileInView(topLeftView)).toBe(true);
    });
});
