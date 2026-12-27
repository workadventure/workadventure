import path from "path";
import {
    CollisionGrid,
    ENTITIES_FOLDER_PATH,
    ENTITY_COLLECTION_FILE,
    EntityCollectionRaw,
    EntityRawPrefab,
    entityUploadSupportedFormatForMapStorage,
    mapCustomEntityDirectionToDirection,
} from "@workadventure/map-editor";
import type {
    DeleteCustomEntityMessage,
    ModifyCustomEntityMessage,
    UploadEntityMessage,
} from "@workadventure/messages";
import { LockByKey } from "@workadventure/shared-utils/src/LockByKey";
import { fileSystem } from "../fileSystem";
import { mapPathUsingDomainWithPrefix } from "./PathMapper";

/**
 * All the maps of a domain share one collection file, and every command creates its own service. The lock is therefore
 * shared by all the instances, and must be held from the read to the write.
 *
 * It only covers this process: two map-storage replicas can still overwrite each other's changes.
 *
 * The callbacks are empty because the callers already report the errors, and no operation has a timeout.
 */
const collectionFileLocks = new LockByKey<string>(
    () => {},
    () => {},
);

export class CustomEntityCollectionService {
    private readonly hostname: string;

    constructor(hostname: string) {
        this.hostname = hostname;
    }

    /**
     * The key is the path of the file and not the hostname: hostnames share the same file when
     * USE_DOMAIN_NAME_IN_PATH is off.
     */
    private withCollectionFileLock<T>(callback: () => Promise<T>): Promise<T> {
        return collectionFileLocks.waitForLock(this.getEntityCollectionFileVirtualPath(), callback);
    }

    private getEntityCollectionFileVirtualPath() {
        return mapPathUsingDomainWithPrefix(`${ENTITIES_FOLDER_PATH}/${ENTITY_COLLECTION_FILE}`, this.hostname);
    }

    private getEntityToUploadVirtualPath(fileName: string) {
        const { base: filenameWithoutPotentialPath, ext: fileExtension } = path.parse(fileName);

        if (fileExtension.match(entityUploadSupportedFormatForMapStorage) === null) {
            throw new Error("File extension is not a supported image");
        }
        return mapPathUsingDomainWithPrefix(`${ENTITIES_FOLDER_PATH}/${filenameWithoutPotentialPath}`, this.hostname);
    }

    public async uploadEntity(uploadEntityMessage: UploadEntityMessage) {
        const { imagePath, file } = uploadEntityMessage;
        await fileSystem.writeByteArrayAsFile(this.getEntityToUploadVirtualPath(imagePath), file);
        await this.addEntityInEntityCollectionFile(
            this.mapEntityFromUploadEntityMessageToEntityRawPrefab(uploadEntityMessage),
        );
        return;
    }

    public async getEntity(id: string): Promise<EntityRawPrefab | undefined> {
        // Reading needs the lock too: it creates the file when it is missing.
        const customEntityCollection = await this.withCollectionFileLock(() => this.getCollection());
        return customEntityCollection.collection.find((entity) => entity.id === id);
    }

    public async modifyEntity(modifyCustomEntityMessage: ModifyCustomEntityMessage) {
        const { id, name, tags, depthOffset } = modifyCustomEntityMessage;
        let collisionGrid = undefined;
        if (modifyCustomEntityMessage.collisionGrid) {
            collisionGrid = CollisionGrid.parse(modifyCustomEntityMessage.collisionGrid);
        }
        await this.withCollectionFileLock(async () => {
            const customEntityCollection = await this.getCollection();
            const indexOfEntityToModify = customEntityCollection.collection.findIndex((entity) => entity.id === id);
            if (indexOfEntityToModify !== -1) {
                const entityToModify = customEntityCollection.collection[indexOfEntityToModify];
                customEntityCollection.collection[indexOfEntityToModify] = {
                    ...entityToModify,
                    name,
                    tags,
                    depthOffset,
                    collisionGrid,
                };
                await fileSystem.writeStringAsFile(
                    this.getEntityCollectionFileVirtualPath(),
                    JSON.stringify(customEntityCollection),
                );
            } else {
                console.error(
                    `[${new Date().toISOString()}] Unable to find the entity to modify in custom entities file`,
                );
            }
        });
    }

    public async deleteEntity(deleteCustomEntityMessage: DeleteCustomEntityMessage) {
        const { id } = deleteCustomEntityMessage;
        await this.withCollectionFileLock(async () => {
            const customEntityCollection = await this.getCollection();
            const customEntityToDelete = customEntityCollection.collection.find((entity) => entity.id === id);
            customEntityCollection.collection = customEntityCollection.collection.filter(
                (customEntity) => customEntity.id !== id,
            );
            await fileSystem.writeStringAsFile(
                this.getEntityCollectionFileVirtualPath(),
                JSON.stringify(customEntityCollection),
            );
            if (customEntityToDelete) {
                await fileSystem.deleteFiles(this.getEntityToUploadVirtualPath(customEntityToDelete.imagePath));
            }
        });
    }

    private async readOrCreateEntitiesCollectionFile() {
        const entityCollectionFileVirtualPath = this.getEntityCollectionFileVirtualPath();
        const fileExist = await fileSystem.exist(entityCollectionFileVirtualPath);
        if (!fileExist) {
            const entityCollectionFile: EntityCollectionRaw = {
                version: "1.0",
                collection: [],
                collectionName: "custom entities",
                tags: [],
            };
            await fileSystem.writeStringAsFile(entityCollectionFileVirtualPath, JSON.stringify(entityCollectionFile));
        }
        //Check current version and migrate to new one
        return fileSystem.readFileAsString(entityCollectionFileVirtualPath);
    }

    private async getCollection(): Promise<EntityCollectionRaw> {
        return EntityCollectionRaw.parse(JSON.parse(await this.readOrCreateEntitiesCollectionFile()));
    }

    private mapEntityFromUploadEntityMessageToEntityRawPrefab(
        uploadEntityMessage: UploadEntityMessage,
    ): EntityRawPrefab {
        return EntityRawPrefab.parse({
            ...uploadEntityMessage,
            direction: mapCustomEntityDirectionToDirection(uploadEntityMessage.direction),
            // MapStorageServer overwrites ownerId with the authenticated user UUID before we get
            // here, so this is the server-side value and never what the client sent.
            ownerId: uploadEntityMessage.ownerId,
        });
    }

    private async addEntityInEntityCollectionFile(entityToAddInCollection: EntityRawPrefab) {
        await this.withCollectionFileLock(async () => {
            const customEntityCollection = await this.getCollection();
            customEntityCollection.collection.push(entityToAddInCollection);
            await fileSystem.writeStringAsFile(
                this.getEntityCollectionFileVirtualPath(),
                JSON.stringify(customEntityCollection),
            );
        });
    }
}
