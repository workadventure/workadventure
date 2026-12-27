import type { Entity } from "../Phaser/ECS/Entity";
import type { GameScene } from "../Phaser/Game/GameScene";

/**
 * The objects placed on the map that show in the view, at least in part.
 * ponytail: the canvas, not what the user sees of it. An object under the panel of the map editor counts.
 */
export function objectsInView(scene: GameScene): Entity[] {
    const view = scene.cameras.main.worldView;
    return [...scene.getGameMapFrontWrapper().getEntitiesManager().getEntities().values()].filter((entity) => {
        const box = entity.getBounds();
        return box.right > view.x && box.x < view.right && box.bottom > view.y && box.y < view.bottom;
    });
}
