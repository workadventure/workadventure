// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { Subject } from "rxjs";
import { GameMapFrontWrapper } from "../../../../src/front/Phaser/Game/GameMap/GameMapFrontWrapper";

// A 3x1 map: a personal desk area over the first tile, a meeting area over the second one, a colliding tile last.
function makeWrapper(): GameMapFrontWrapper {
    const layer = {
        visible: true,
        layerIndex: 0,
        layer: {
            name: "collisions",
            properties: [],
            data: [
                [
                    { index: -1, properties: {} },
                    { index: -1, properties: {} },
                    { index: 1, properties: { collides: true } },
                ],
            ],
        },
    };
    const areas = new Map([
        [
            "desk",
            {
                id: "desk",
                name: "Desk",
                x: 0,
                y: 0,
                width: 32,
                height: 32,
                visible: true,
                properties: [{ id: "desk-property", type: "personalAreaPropertyData" }],
            },
        ],
        [
            "meeting",
            {
                id: "meeting",
                name: "Meeting",
                x: 32,
                y: 0,
                width: 32,
                height: 32,
                visible: true,
                properties: [{ id: "meeting-property", type: "jitsiRoomProperty" }],
            },
        ],
    ]);
    // Skip the Phaser-heavy constructor: set only what the entity placement reads.
    const wrapper: GameMapFrontWrapper = Object.assign(
        Object.create(GameMapFrontWrapper.prototype) as GameMapFrontWrapper,
        {
            gameMap: {
                getMap: () => ({ width: 3, height: 1, tilewidth: 32, tileheight: 32 }),
                getTileDimensions: () => ({ width: 32, height: 32 }),
                getWamFile: () => ({ getGameMapAreas: () => ({ getAreas: () => areas }) }),
            },
            scene: {
                getGameMapFrontWrapper: () => wrapper,
                getEntityPermissions: () => ({ canEdit: () => true }),
                getRemotePlayersRepository: () => ({ getPlayers: () => new Map() }),
                CurrentPlayer: { getPosition: () => ({ x: 1000, y: 1000 }) },
            },
            phaserLayers: [layer],
            perLayerCollisionGridCache: new Map(),
            dirtyLayerIndices: new Set(),
            scriptHiddenLayers: new Set(),
            collisionGridDirty: true,
            areasCollisionLayerDirty: false,
            mapChangedSubject: new Subject(),
        },
    );
    return wrapper;
}

describe("entity placement over an area", () => {
    it("lets a colliding entity be placed over a personal desk or a meeting area", () => {
        const wrapper = makeWrapper();

        expect(wrapper.canEntityBePlacedOnMap({ x: 0, y: 0 }, 32, 32, [[1]])).toBe(true);
        expect(wrapper.canEntityBePlacedOnMap({ x: 32, y: 0 }, 32, 32, [[1]])).toBe(true);
    });

    it("still refuses a colliding entity over a colliding tile", () => {
        expect(makeWrapper().canEntityBePlacedOnMap({ x: 64, y: 0 }, 32, 32, [[1]])).toBe(false);
    });
});
