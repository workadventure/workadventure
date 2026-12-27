import type { EntityCollection, EntityPrefab, EntityPrefabType, EntityRawPrefab } from "@workadventure/map-editor";
import type { Readable } from "svelte/store";
import { get, writable } from "svelte/store";
import { resolveTemplateLinks } from "@workadventure/map-editor/src/Utils";
import { entitiesFileMigration } from "@workadventure/map-editor/src/Migrations/EntitiesFileMigration";
import { EntityVariant } from "./Entities/EntityVariant";

export class EntitiesCollectionsManager {
    private loadPromise: Promise<void> = Promise.resolve();
    private readonly entityVariantsStore = writable<EntityVariant[]>([]);
    /** The prefabs by collection, then by id. */
    private readonly prefabs = new Map<string, Map<string, EntityPrefab>>();

    /** The items of all the collections. */
    public getEntitiesPrefabsVariantStore(): Readable<EntityVariant[]> {
        return this.entityVariantsStore;
    }

    public async getEntityPrefab(collectionId: string, entityPrefabId: string): Promise<EntityPrefab | undefined> {
        await this.loadPromise;
        const prefab = this.prefabs.get(collectionId)?.get(entityPrefabId);
        if (prefab) {
            return prefab;
        }
        // The id of a collection may not be the one the map was saved with: an entity is found by its own id then, and
        // the last collection wins.
        return [...this.prefabs.values()]
            .reverse()
            .find((prefabs) => prefabs.has(entityPrefabId))
            ?.get(entityPrefabId);
    }

    public loadCollections(collectionDescriptors: { url: string; type: EntityPrefabType }[]): void {
        const collections = Promise.all(
            collectionDescriptors.map(async ({ url, type }) => {
                try {
                    const response = await fetch(url);
                    if (!response.ok) {
                        throw new Error(`Failed to fetch ${url}: ${response.statusText}`);
                    }
                    return this.toEntityVariants(entitiesFileMigration.migrate(await response.json()), url, type);
                } catch (error) {
                    console.error("Error while loading entity collection", url, error);
                    return [];
                }
            }),
        );
        this.whenLoaded(async () => {
            this.setEntityVariants((await collections).flat());
        });
    }

    public addUploadedEntity(uploadedEntity: EntityRawPrefab, customEntityCollectionUrl: string): void {
        this.whenLoaded(() => {
            this.replaceCustomEntity(uploadedEntity.id, this.toCustomEntity(uploadedEntity, customEntityCollectionUrl));
        });
    }

    public modifyCustomEntity(
        id: string,
        name: string,
        tags: string[],
        depthOffset?: number,
        collisionGrid?: number[][],
    ): void {
        this.whenLoaded(() => {
            const prefab = get(this.entityVariantsStore)
                .flatMap((entityVariant) => entityVariant.prefabs)
                .find((prefab) => prefab.type === "Custom" && prefab.id === id);
            if (prefab) {
                const entity = { ...prefab, name, tags, depthOffset, collisionGrid };
                this.replaceCustomEntity(id, this.toCustomEntity(entity, prefab.imagePath));
            }
        });
    }

    public deleteCustomEntity(id: string): void {
        this.whenLoaded(() => {
            this.replaceCustomEntity(id, []);
        });
    }

    /** Runs the updates one after the other. getEntityPrefab waits for them. */
    private whenLoaded(update: () => void | Promise<void>): void {
        this.loadPromise = this.loadPromise
            .then(update)
            .catch((error) => console.error("Error while updating the entities of the map editor", error));
    }

    /** Puts the replacement where the entity was, or at the end if it is new. */
    private replaceCustomEntity(id: string, replacement: EntityVariant[]): void {
        const entityVariants = get(this.entityVariantsStore);
        const index = entityVariants.findIndex(
            ({ defaultPrefab, prefabIds }) => defaultPrefab.type === "Custom" && prefabIds.includes(id),
        );
        if (index === -1) {
            this.setEntityVariants([...entityVariants, ...replacement]);
            return;
        }
        const otherPrefabs = entityVariants[index].prefabs.filter((prefab) => prefab.id !== id);
        const others = otherPrefabs.length > 0 ? [new EntityVariant(otherPrefabs)] : [];
        this.setEntityVariants([
            ...entityVariants.slice(0, index),
            ...others,
            ...replacement,
            ...entityVariants.slice(index + 1),
        ]);
    }

    private setEntityVariants(entityVariants: EntityVariant[]): void {
        this.prefabs.clear();
        for (const prefab of entityVariants.flatMap((entityVariant) => entityVariant.prefabs)) {
            const prefabs = this.prefabs.get(prefab.collectionName) ?? new Map<string, EntityPrefab>();
            this.prefabs.set(prefab.collectionName, prefabs.set(prefab.id, prefab));
        }
        this.entityVariantsStore.set(entityVariants);
    }

    private toCustomEntity(entity: EntityRawPrefab, collectionUrl: string): EntityVariant[] {
        const collection = {
            version: "1.0",
            collectionName: "custom entities",
            tags: [],
            // The category comes from the tags, which the user can edit.
            collection: [{ ...entity, category: undefined }],
        };
        return this.toEntityVariants(entitiesFileMigration.migrate(collection), collectionUrl, "Custom");
    }

    private toEntityVariants(collection: EntityCollection, url: string, type: EntityPrefabType): EntityVariant[] {
        return collection.items.map(
            ({ name, category, tags, ownerId, properties, variants }) =>
                new EntityVariant(
                    variants.map((variant) => ({
                        ...variant,
                        depthOffset: variant.depthOffset ?? 0,
                        imagePath: new URL(variant.imagePath, url).toString(),
                        name,
                        category,
                        tags,
                        ownerId,
                        properties: properties?.map((property) => resolveTemplateLinks(property, url)),
                        collectionName: collection.id,
                        type,
                    })),
                ),
        );
    }
}
