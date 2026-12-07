import { describe, expect, it, vi } from "vitest";
import { get, writable } from "svelte/store";

vi.mock("../../../src/front/Components/Whiteboard/WhiteboardTile.svelte", () => ({ default: {} }));
vi.mock("../../../src/front/Space/VideoBox", () => ({ VideoBox: { fromLocalStreamable: vi.fn() } }));
vi.mock("../../../src/front/Stores/HighlightedEmbedScreenStore", () => ({
    highlightedEmbedScreen: { ...writable(undefined), highlight: vi.fn(), removeHighlight: vi.fn() },
}));
vi.mock("../../../src/front/Stores/ActionsCamStore", () => ({ highlightFullScreen: writable(false) }));
vi.mock("../../../src/front/Stores/UserInputStore", () => ({ inputFormFocusStore: writable(false) }));
vi.mock("../../../src/front/WebRtc/CoWebsite/WhiteboardCoWebsite", () => ({
    WhiteboardCoWebsite: class {
        private readonly id = `whiteboard-${Math.random()}`;
        getId() {
            return this.id;
        }
        getWidthPercent() {
            return undefined;
        }
        getUrl() {
            return new URL("http://map.test/");
        }
    },
}));
const destroy = vi.fn();
vi.mock("../../../src/front/Whiteboard/WhiteboardApp", () => ({
    mountWhiteboard: () => ({ destroy, preview: vi.fn(), follow: vi.fn() }),
}));

const { coWebsites } = await import("../../../src/front/Stores/CoWebsiteStore");
const { whiteboardStore } = await import("../../../src/front/Stores/WhiteboardStore");
import type { WhiteboardOptions } from "../../../src/front/Stores/WhiteboardStore";

const options = {
    areaId: "area",
    areaName: "Atelier",
    propertyId: "board",
    title: "Atelier",
    url: new URL("http://map.test/#whiteboard-area-board"),
    langCode: "en",
    filesUrl: undefined,
    fullMessage: "full",
} as unknown as WhiteboardOptions;

describe("WhiteboardStore", () => {
    it("closes the board when its panel is closed from elsewhere, and opens it again", async () => {
        whiteboardStore.open(options);
        await vi.dynamicImportSettled();
        expect(get(coWebsites)).toHaveLength(1);

        // A map script (WA.nav.closeCoWebsites) or the full-screen close button.
        coWebsites.removeAll();
        expect(destroy).toHaveBeenCalledTimes(1);

        whiteboardStore.open(options);
        expect(get(coWebsites)).toHaveLength(1);
        whiteboardStore.close("board");
        expect(get(coWebsites)).toHaveLength(0);
    });
});
