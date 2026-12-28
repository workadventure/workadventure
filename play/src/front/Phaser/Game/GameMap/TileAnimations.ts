import type * as Phaser from "phaser";

export type RenderableTilemapLayer = Phaser.Tilemaps.TilemapLayer | Phaser.Tilemaps.TilemapGPULayer;
type TileAnimationData = {
    animation?: Array<{ duration?: number }>;
};
type ViewRectangle = { x: number; y: number; width: number; height: number };

const TILE_ANIMATION_REFRESH_FALLBACK_MS = 100;
const ZONE_SIZE_IN_TILES = 10;

/**
 * The tile animations of a map: how often they need a repaint, and where they are.
 *
 * The map is split in zones of 10x10 tiles, each flagged when it holds an animated tile, so that an animation
 * tick only repaints the scene when one of the flagged zones is on screen.
 * The flags are conservative: hidden layers count, and a removed animated tile leaves its zone flagged.
 */
export class TileAnimations {
    private zones: Uint8Array | undefined;
    private zoneColumns = 0;
    private zoneRows = 0;
    private animatedGids = new Set<number>();
    // An animated tile drawn bigger than the grid, or offset, overhangs its zone: the view is padded by this much.
    private margin = 0;
    // A parallax layer is not drawn where its tiles are: an animated tile on one means "always in view".
    private animatedTileOnParallaxLayer = false;

    constructor(
        private readonly layers: readonly RenderableTilemapLayer[],
        private readonly map: Phaser.Tilemaps.Tilemap,
    ) {}

    public getRefreshDelay(): number | undefined {
        let refreshDelay: number | undefined;
        for (const tileset of this.getTilesets()) {
            const tilesetDelay = this.getTilesetRefreshDelay(tileset);
            if (tilesetDelay === undefined) {
                continue;
            }
            refreshDelay = refreshDelay === undefined ? tilesetDelay : Math.min(refreshDelay, tilesetDelay);
        }
        return refreshDelay;
    }

    public setPaused(paused: boolean): void {
        for (const layer of this.layers) {
            layer.setTimerPaused(paused);
        }
    }

    public onTilePut(layer: RenderableTilemapLayer, tileX: number, tileY: number, gid: number): void {
        // Before the first build there is nothing to update: the build will see the tile.
        if (this.zones && this.animatedGids.has(gid)) {
            this.markTile(this.zones, layer, tileX, tileY);
        }
    }

    public isAnimatedTileInView(view: ViewRectangle): boolean {
        const zones = this.zones ?? this.buildZones();
        if (this.animatedTileOnParallaxLayer) {
            return true;
        }
        const zoneWidth = ZONE_SIZE_IN_TILES * this.map.tileWidth;
        const zoneHeight = ZONE_SIZE_IN_TILES * this.map.tileHeight;
        const firstColumn = this.clamp(Math.floor((view.x - this.margin) / zoneWidth), this.zoneColumns);
        const lastColumn = this.clamp(Math.floor((view.x + view.width + this.margin) / zoneWidth), this.zoneColumns);
        const firstRow = this.clamp(Math.floor((view.y - this.margin) / zoneHeight), this.zoneRows);
        const lastRow = this.clamp(Math.floor((view.y + view.height + this.margin) / zoneHeight), this.zoneRows);
        for (let row = firstRow; row <= lastRow; row++) {
            for (let column = firstColumn; column <= lastColumn; column++) {
                if (zones[row * this.zoneColumns + column]) {
                    return true;
                }
            }
        }
        return false;
    }

    private buildZones(): Uint8Array {
        this.animatedGids = new Set<number>();
        this.margin = 0;
        for (const tileset of this.getTilesets()) {
            const tileData = tileset.tileData as Record<string, TileAnimationData | undefined>;
            for (const [localId, tileDatum] of Object.entries(tileData)) {
                if (!tileDatum?.animation?.length) {
                    continue;
                }
                this.animatedGids.add(tileset.firstgid + Number(localId));
                this.margin = Math.max(
                    this.margin,
                    tileset.tileWidth - this.map.tileWidth + Math.abs(tileset.tileOffset.x),
                    tileset.tileHeight - this.map.tileHeight + Math.abs(tileset.tileOffset.y),
                );
            }
        }

        this.zoneColumns = Math.max(1, Math.ceil(this.map.width / ZONE_SIZE_IN_TILES));
        this.zoneRows = Math.max(1, Math.ceil(this.map.height / ZONE_SIZE_IN_TILES));
        const zones = new Uint8Array(this.zoneColumns * this.zoneRows);
        this.zones = zones;
        this.animatedTileOnParallaxLayer = false;
        if (this.animatedGids.size === 0) {
            return zones;
        }

        for (const layer of this.layers) {
            const rows = layer.layer.data;
            for (let tileY = 0; tileY < rows.length; tileY++) {
                const row = rows[tileY];
                for (let tileX = 0; tileX < row.length; tileX++) {
                    const tile = row[tileX];
                    if (tile && this.animatedGids.has(tile.index)) {
                        this.markTile(zones, layer, tileX, tileY);
                    }
                }
            }
        }
        return zones;
    }

    private markTile(zones: Uint8Array, layer: RenderableTilemapLayer, tileX: number, tileY: number): void {
        if (layer.scrollFactorX !== 1 || layer.scrollFactorY !== 1) {
            this.animatedTileOnParallaxLayer = true;
            return;
        }
        // Tiles outside the map (layer offsets) are folded into the border zones.
        const mapTileX = tileX + Math.floor(layer.x / this.map.tileWidth);
        const mapTileY = tileY + Math.floor(layer.y / this.map.tileHeight);
        const column = this.clamp(Math.floor(mapTileX / ZONE_SIZE_IN_TILES), this.zoneColumns);
        const row = this.clamp(Math.floor(mapTileY / ZONE_SIZE_IN_TILES), this.zoneRows);
        zones[row * this.zoneColumns + column] = 1;
    }

    private clamp(index: number, count: number): number {
        return Math.min(Math.max(index, 0), count - 1);
    }

    private getTilesets(): Set<Phaser.Tilemaps.Tileset> {
        return new Set(
            this.layers.flatMap((layer) => (Array.isArray(layer.tileset) ? layer.tileset : [layer.tileset])),
        );
    }

    private getTilesetRefreshDelay(tileset: Phaser.Tilemaps.Tileset): number | undefined {
        const tileData = tileset.tileData as Record<string, TileAnimationData | undefined>;
        let refreshDelay: number | undefined;

        for (const tileDatum of Object.values(tileData)) {
            if (!tileDatum?.animation) {
                continue;
            }
            const animationDelay =
                tileDatum.animation.reduce<number | undefined>((minimumDelay, frame) => {
                    if (!frame.duration || frame.duration <= 0) {
                        return minimumDelay;
                    }
                    return minimumDelay === undefined ? frame.duration : Math.min(minimumDelay, frame.duration);
                }, undefined) ?? TILE_ANIMATION_REFRESH_FALLBACK_MS;
            const clampedAnimationDelay = Math.max(16, animationDelay);

            refreshDelay =
                refreshDelay === undefined ? clampedAnimationDelay : Math.min(refreshDelay, clampedAnimationDelay);
        }

        return refreshDelay;
    }
}
