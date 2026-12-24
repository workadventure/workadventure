---

sidebar_position: 50

---

# Entity collections file format

Entity collections are JSON files that describe a collection of entities that can be placed on a map using the inline
map editor.

Each WAM file (the WorkAdventure map file format) can refer to one or more entity collections.

Typical extensions for entity collections are `.json` (though we might come up with a better extension name in the future).

There is currently no inline editor for entity collections (though this will come in the future). For now, you have to write the JSON file by hand.

The JSON Schema of the format is in [`docs/schema/entity-collection/2.0/entity-collection.json`](../../schema/entity-collection/2.0/entity-collection.json).

## Example

```json
{
    "version": "2.0",
    "id": "my-furniture",
    "name": "My furniture",
    "author": "Jane Doe",
    "license": "CC BY 4.0",
    "items": [
        {
            "name": "Basic Chair",
            "category": "seating",
            "tags": ["wood", "basic"],
            "variants": [
                { "id": "chair-grey-down", "direction": "Down", "color": "grey", "imagePath": "chair/grey-down.png" },
                { "id": "chair-grey-up", "direction": "Up", "color": "grey", "imagePath": "chair/grey-up.png" },
                { "id": "chair-blue-down", "direction": "Down", "color": "blue", "imagePath": "chair/blue-down.png" }
            ]
        },
        {
            "name": "Basic Wood Table",
            "category": "tables",
            "tags": ["wood", "basic"],
            "variants": [
                {
                    "id": "table-orange-down",
                    "direction": "Down",
                    "color": "orange",
                    "imagePath": "table/orange.png",
                    "collisionGrid": [
                        [0, 0],
                        [1, 1],
                        [1, 1]
                    ],
                    "depthOffset": -64
                }
            ]
        }
    ]
}
```

A collection is a list of items. An item is an object users pick in the Map Editor, and its variants are the images of
this object, by color and direction.

:::caution

Maps refer to an entity by the `id` of the collection and the `id` of the variant. Never change them once your
collection is used on a map: the entities already placed would disappear. You can change anything else.

:::

## Collection properties

- `version`: the version of the format: `"2.0"`.
- `id`: the identifier of the collection. It must be different from the one of the other collections of the map.
- `name`: the name of the collection.
- `items`: the list of items.
- `description`, `author`, `license` (a text or a URL) and `thumbnail` (the path to an image) are optional.

## Item properties

- `name`: the name displayed in the Map Editor.
- `category`: the section of the Map Editor where the item is. See the list below. Without it, the item is in "Other".
- `tags`: a list of words that also find the item in the search of the Map Editor. It can be empty.
- `variants`: the list of variants. The first one is displayed in the list of items.
- `properties`: optional. What the item does when a user interacts with it. See [Interactive items](#interactive-items).

### Categories

| `category`    | Section           | Examples                                              |
|---------------|-------------------|-------------------------------------------------------|
| `seating`     | Seating           | Chairs, sofas, benches, stools                        |
| `tables`      | Tables & desks    | Desks, meeting tables, coffee tables                  |
| `storage`     | Storage           | Shelves, cabinets, wardrobes, boxes                   |
| `decoration`  | Decoration        | Paintings, carpets, vases, statues                    |
| `small-items` | Small items       | Books, documents, bins, clothes                       |
| `plants`      | Plants & garden   | Potted plants, trees, hedges, garden tools            |
| `electronics` | Electronics       | Computers, printers, phones, speakers                 |
| `boards`      | Boards & screens  | Whiteboards, TVs, projector screens, signs            |
| `food`        | Food & drinks     | Food, kitchen appliances, coffee and vending machines |
| `bathroom`    | Bathroom          | Toilets, sinks, bathtubs                              |
| `games`       | Games & leisure   | Game tables, music instruments, toys, sports          |
| `lighting`    | Lighting          | Lamps, spotlights, street lights                      |
| `structures`  | Structures        | Windows, partitions, fences, stages                   |
| `street`      | Street & vehicles | Cars, trains, traffic signs                           |
| `other`       | Other             | Anything else                                         |

## Variant properties

- `id`: the identifier of the variant. It must be unique in the collection.
- `direction`: the direction the object faces: `Up`, `Down`, `Left` or `Right`.
- `color`: the color of the object, displayed in the color picker of the Map Editor. It must be a valid
  [CSS color name](https://www.w3.org/wiki/CSS/Properties/color/keywords) (like `red`, `blue`, `green`, `yellow`,
  `orange`, `purple`, `pink`, `grey`, `black`, `white`), or a valid CSS color code (like `#ff0000`).
- `imagePath`: the path to the image file (absolute URL, or relative to the entity collection file).
- `collisionGrid`: optional. A 2D array of numbers that describes where the entity blocks the way. See the section below for more details.
- `depthOffset`: optional. Alters the order in which entities are displayed. See the section below for more details.

In an item, each pair of `color` and `direction` can be used only once.

## Interactive items

An item can come with properties, like a sound or a link. They are copied into the entity when it is placed on a map,
so nobody has to set them up again. For instance, this gong rings for the users around it:

```json
{
    "name": "Gong",
    "category": "decoration",
    "tags": ["sound"],
    "properties": [
        {
            "type": "playAudio",
            "audioLink": "sounds/gong.mp3",
            "volume": 0.8,
            "playForAllUsers": true,
            "audibleRadius": 640
        }
    ],
    "variants": [{ "id": "gong", "direction": "Down", "color": "gold", "imagePath": "gong.png" }]
}
```

The `type` of a property is one of:

| `type`                        | What it does            | Main fields                                                |
|-------------------------------|-------------------------|------------------------------------------------------------|
| `playAudio`                   | Plays a sound           | `audioLink`, `volume`, `playForAllUsers`, `audibleRadius`  |
| `openWebsite`                 | Opens a web page        | `link`, `newTab`                                           |
| `livekitRoomProperty`         | Joins a meeting room    | `roomName`                                                 |
| `jitsiRoomProperty`           | Joins a Jitsi room      | `roomName`, `jitsiRoomConfig` (required, it can be `{}`)   |
| `entityDescriptionProperties` | Describes the object    | `description`, `searchable`                                |

The JSON Schema has all the fields. They work as in the Map Editor, with a few rules:

- `audioLink`, `link` and `poster` can be relative to the entity collection file.
- To open a file you ship with the collection, like a PDF, use `openWebsite` with a relative `link`.
- With an empty `roomName`, each entity has its own meeting room. With a name, all the entities share the room.
- When an item has several properties, users choose from a menu. Set the `buttonLabel` of each property: this is the
  text of its button.

Once an entity is placed, its properties belong to the map. Users can change them in the Map Editor, and changing the
collection does not change the entities already placed.

## Entity size

The size of the image loaded for an entity is not constrained. You do not have to stick to 32x32.
However, if your entity is "collidable" (i.e. if it has a collision grid), then the width and height should be multiples of 32.

## Collision grid

The collision grid is defined as a 2D array of zeros and ones. Each number represents a 32x32 pixel square in the entity image.

For instance, with the collision grid:

```json
"collisionGrid": [
    [ 0, 0 ],
    [ 1, 1 ],
    [ 1, 1 ]
],
```

the top third of the entity is not collidable, and the bottom two thirds are collidable (they cannot be traversed).

## Depth offset

The depth offset is used to alter the order in which entities are displayed.

Out of the box, the z-index of a sprite is set relative to the bottom y coordinate of the sprite.

![The Woka is in front](../images/editor/woka-in-front-plant.png) ![The Woka is behind](../images/editor/woka-behind-plant.png)

This works well with mostly "vertical" objects like trees. When the feet of your Woka are "lower" than the trunk of the
tree, your Woka appears on top of the tree. Otherwise, the Woka is hidden behind the tree.

However, this does not work well with "horizontal" objects like tables.
For those, you will want to define a depth offset. The depth offset is a number that is added to the z-index of the sprite.

![The Woka is in front](../images/editor/woka-in-front-table.png) ![The Woka is behind](../images/editor/woka-behind-table.png)

For “flat” objects, you often want to set the z-index to the y coordinate of the bottom of the rear feet.
In the example above, the table is 96 pixels high, a depth offset of -64 is a good value. It allows the Woka to be
behind the table when its feet are above the rear feet of the table. The Woka is in front of the table when its feet
are below the rear feet of the table.

## Referencing an entity collection in a WAM file

In order to be able to use your entity collection, you need to register it.

As of now, entity collections are registered in your map file (the `wam` file).

```json
{
  // ...
  "entityCollections": [
    {
        "url": "https://my-domain.com/collections/my-collection.json",
        "type": "file"
    }
  ]
}
```

The "entityCollections" property is an array of objects. Each object has two properties:

- `url`: the URL of the entity collection file. This can be an absolute URL, or a relative URL to the map file.
- `type`: the type of the entity collection. The only supported type so far is `file`.

## Collections in an older format

WorkAdventure still reads the collections written before version 2.0 of the format, which have a `collectionName` and a
`collection` list instead of `id` and `items`. Entities with the same name become the variants of one item, and the
category comes from the tags: for instance, an entity with the tag `chair` is in "Seating".

These files may have no `id`. The `id` of an entity is then `collectionName:name:color:direction`, for instance
`basic furniture:Basic Chair:grey:Down`. If you convert such a file to version 2.0, use these values as the `id` of the
variants, and the `collectionName` as the `id` of the collection, so that existing maps keep their entities.
