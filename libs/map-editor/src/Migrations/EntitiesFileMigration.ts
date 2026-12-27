import type { EntityCategory, EntityCollectionRaw, EntityRawPrefab } from "../types";
import { ENTITY_CATEGORIES, EntityCollection } from "../types";

/** An entity in version 1.0. A file can already have categories: WorkAdventure ignored them before version 2.0. */
type EntityV1 = EntityRawPrefab & { category?: unknown };
type EntityCollectionV1 = Omit<EntityCollectionRaw, "collection"> & { creator?: string; collection: EntityV1[] };

/** The tags that tell the category of an entity in the files that have none (before version 2.0). */
const TAGS_BY_CATEGORY: Record<EntityCategory, string[]> = {
    seating: ["seat", "chair", "sofa", "couch", "armchair", "bench", "stool"],
    tables: ["table", "desk", "counter"],
    storage: ["storage", "shelf", "bookshelf", "cabinet", "wardrobe", "box"],
    decoration: ["decoration", "mural", "painting", "frame", "poster", "mirror", "clock", "rug"],
    "small-items": ["book", "document", "folder", "bin", "basket", "clutter"],
    plants: ["plants", "plant", "natural", "tree", "flower"],
    electronics: ["electronics", "electronic", "computer", "laptop", "monitor", "printer", "phone", "speaker"],
    boards: ["board", "whiteboard", "sign", "screen", "tv", "projector"],
    food: ["kitchen", "coffee", "food", "drink", "fridge", "vending"],
    bathroom: ["bathroom", "toilet", "sink", "shower"],
    games: ["activities", "game", "music", "instrument", "sport", "recreation"],
    lighting: ["lighting", "lamp", "light"],
    structures: ["window", "door", "partition", "divider", "wall", "fence", "stage", "building"],
    street: ["street", "vehicle", "car", "traffic"],
    other: [],
};

/**
 * Eslint rules are disabled here, because we don't want to type for all possible version of the file.
 * Only the last version has his own type
 */
/* eslint-disable @typescript-eslint/no-explicit-any,@typescript-eslint/no-unsafe-return,@typescript-eslint/no-unsafe-assignment,@typescript-eslint/no-unsafe-call, @typescript-eslint/no-unsafe-member-access */
export interface Migrations {
    [migrationVersionKey: string]: (fileContent: any) => any;
}
function getCategory(categories: unknown[], tags: string[]): EntityCategory {
    const category = ENTITY_CATEGORIES.find((category) => categories.includes(category));
    if (category) {
        return category;
    }
    const lowerCaseTags = tags.map((tag) => tag.toLowerCase());
    return (
        ENTITY_CATEGORIES.find((category) => TAGS_BY_CATEGORY[category].some((tag) => lowerCaseTags.includes(tag))) ??
        "other"
    );
}

/**
 * This class takes a representation of any entity collection file (whatever the version of the file)
 * and will return a version of that file updated to the latest version.
 */
class EntitiesFileMigration {
    private readonly migrations: Migrations;

    constructor() {
        this.migrations = {
            "0.0": (fileContent: any) => this.migrate_v0_to_v1(fileContent),
            "1.0": (fileContent: EntityCollectionV1) => this.migrate_v1_to_v2(fileContent),
            "2.0": (fileContent) => fileContent,
        };
    }

    public migrate(entitiesFileContent: any): EntityCollection {
        for (const [version, migrationFunction] of Object.entries(this.migrations)) {
            const fileVersion = entitiesFileContent.version ?? "0.0";
            if (fileVersion === version) {
                try {
                    entitiesFileContent = migrationFunction(entitiesFileContent);
                } catch (error) {
                    // Remove this when tsconfig target is ES2022 (only supported on ES2022)
                    // eslint-disable-next-line @typescript-eslint/ban-ts-comment
                    //@ts-ignore
                    throw new Error(
                        `Unable to parse entity file content in EntityCollectionRaw format migration version : ${version}`,
                        // eslint-disable-next-line @typescript-eslint/ban-ts-comment
                        //@ts-ignore
                        {
                            cause: error,
                        },
                    );
                }
            }
        }

        return EntityCollection.parse(entitiesFileContent);
    }

    private migrate_v0_to_v1(fileContent: any): any {
        return {
            ...fileContent,
            version: "1.0",
            collection: fileContent.collection.map((entity: any) => ({
                ...entity,
                id: `${fileContent.collectionName}:${entity.name}:${entity.color}:${entity.direction}`,
            })),
        };
    }

    private migrate_v1_to_v2(fileContent: EntityCollectionV1): any {
        // When several entities have the same id, the last one wins.
        const entities = new Map(fileContent.collection.map((entity) => [entity.id, entity]));

        // Entities with the same name are the variants of one item. The picker selects a variant by color and
        // direction: an entity whose color and direction are taken would be unreachable, so it starts another item.
        const variantGroups: EntityV1[][] = [];
        const variantGroupsByName = new Map<string, EntityV1[][]>();
        for (const entity of entities.values()) {
            const sameName = variantGroupsByName.get(entity.name) ?? [];
            const group = sameName.find(
                (variants) => !variants.some((v) => v.color === entity.color && v.direction === entity.direction),
            );
            if (group) {
                group.push(entity);
            } else {
                const newGroup = [entity];
                variantGroups.push(newGroup);
                variantGroupsByName.set(entity.name, [...sameName, newGroup]);
            }
        }

        return {
            version: "2.0",
            id: fileContent.collectionName,
            name: fileContent.collectionName,
            author: fileContent.creator,
            items: variantGroups.map((variants) => {
                const tags = [...new Set(variants.flatMap((variant) => variant.tags))];
                return {
                    name: variants[0].name,
                    category: getCategory(
                        variants.map((variant) => variant.category),
                        tags,
                    ),
                    tags,
                    ownerId: variants[0].ownerId,
                    // The other fields belong to the item. They are dropped when the result is parsed.
                    variants,
                };
            }),
        };
    }

    public getLatestVersion(): string {
        return Object.keys(this.migrations)[Object.keys(this.migrations).length - 1];
    }
}

export const entitiesFileMigration = new EntitiesFileMigration();
