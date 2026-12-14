import type { ITiledMap, ITiledMapLayer } from "@workadventure/tiled-map-type-guard";

/**
 * Flatten the grouped layers
 */
export function flattenGroupLayersMap(map: ITiledMap) {
    const flatLayers: ITiledMapLayer[] = [];
    flattenGroupLayers(map.layers, "", flatLayers, true, 1);
    return flatLayers;
}

function flattenGroupLayers(
    layers: ITiledMapLayer[],
    prefix: string,
    flatLayers: ITiledMapLayer[],
    visible: boolean,
    opacity: number,
) {
    for (const layer of layers.map((layer) => ({ ...layer }))) {
        if (layer.type === "group") {
            flattenGroupLayers(
                layer.layers,
                prefix + layer.name + "/",
                flatLayers,
                visible && layer.visible,
                opacity * layer.opacity,
            );
        } else {
            layer.name = prefix + layer.name;
            // As in Tiled, a hidden group hides the layers inside it, and a group's opacity fades them.
            layer.visible = visible && layer.visible;
            layer.opacity = opacity * layer.opacity;
            flatLayers.push(layer);
        }
    }
}
