import { describe, expect, it } from "vitest";
import { CompanionTextures } from "../../../../src/front/Phaser/Companion/CompanionTextures";

describe("CompanionTextures", () => {
    const createTexture = (id: string) => ({ id, name: id, url: `${id}.png` });

    describe("getCompanionCollectionAndIndexByCompanionId", () => {
        const companionTextures = new CompanionTextures();
        companionTextures.loadCompanionTexturesMetadata([
            { name: "dogs", textures: [createTexture("dog1"), createTexture("dog2")] },
            { name: "cats", textures: [createTexture("cat1"), createTexture("cat2")] },
        ]);

        it("should return the collection and the index of the companion", () => {
            expect(companionTextures.getCompanionCollectionAndIndexByCompanionId("dog2")).toEqual(["dogs", 1]);
            expect(companionTextures.getCompanionCollectionAndIndexByCompanionId("cat2")).toEqual(["cats", 1]);
        });

        it("should return undefined when the companion does not exist", () => {
            expect(companionTextures.getCompanionCollectionAndIndexByCompanionId("unknown")).toBeUndefined();
        });
    });
});
