import { describe, expect, it } from "vitest";
import type { EntityPropertyTemplate } from "../src/types";
import { EntityDataProperties } from "../src/types";
import { resolveTemplateLinks, withNewPropertyIds } from "../src/Utils";

const COLLECTION_URL = "https://collections.test/office/collection.json";

function website(link: string | null, poster?: string): EntityPropertyTemplate {
    const type = "openWebsite";
    return { type, link, poster, newTab: false, application: "website", forceNewTab: false, hideUrl: false };
}

describe("resolveTemplateLinks", () => {
    it("resolves the links against the URL of the collection", () => {
        expect(resolveTemplateLinks({ type: "playAudio", audioLink: "sounds/gong.mp3" }, COLLECTION_URL)).toEqual({
            type: "playAudio",
            audioLink: "https://collections.test/office/sounds/gong.mp3",
        });
        expect(resolveTemplateLinks(website("guide.pdf", "/guide.png"), COLLECTION_URL)).toMatchObject({
            link: "https://collections.test/office/guide.pdf",
            poster: "https://collections.test/guide.png",
        });
    });

    it.each(["https://example.com/a", "{play_url}/a.html", "", null])("keeps the link %s", (link) => {
        expect(resolveTemplateLinks(website(link), COLLECTION_URL)).toMatchObject({ link });
    });
});

describe("withNewPropertyIds", () => {
    it("turns a template into valid properties, which two entities do not share", () => {
        const template: EntityPropertyTemplate[] = [
            { type: "playAudio", audioLink: "https://collections.test/gong.mp3" },
            { type: "livekitRoomProperty", roomName: "" },
        ];
        const [first, second] = [withNewPropertyIds(template), withNewPropertyIds(template)];

        expect(EntityDataProperties.parse(first)).toEqual(first);
        expect(first).toMatchObject(template);
        expect(new Set([...first, ...second].map(({ id }) => id)).size).toBe(4);
    });
});
