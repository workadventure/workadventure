import { beforeEach, describe, expect, it, vi } from "vitest";
import { sendToWorkadventure } from "../IframeApiContribution";
import { UIWebsite } from "./UIWebsite";

vi.mock("../IframeApiContribution", () => ({
    IframeApiContribution: class {},
    queryWorkadventure: vi.fn(),
    sendToWorkadventure: vi.fn(),
}));

function createWebsite(): UIWebsite {
    return new UIWebsite({
        id: "website-id",
        url: "https://example.com",
        visible: true,
        allowApi: false,
        allowPolicy: "",
        position: { vertical: "top", horizontal: "left" },
        size: { height: "10px", width: "20px" },
        margin: { top: "1px", bottom: "2px", left: "3px", right: "4px" },
    });
}

describe("UIWebsite", () => {
    beforeEach(() => {
        vi.mocked(sendToWorkadventure).mockClear();
    });

    it("returns the width of the website, not its height", () => {
        expect(createWebsite().size.width).toBe("20px");
    });

    it("sends both dimensions when the size is replaced", () => {
        createWebsite().size = { height: "30px", width: "40px" };

        expect(sendToWorkadventure).toHaveBeenCalledExactlyOnceWith({
            type: "modifyUIWebsite",
            data: { id: "website-id", size: { height: "30px", width: "40px" } },
        });
    });

    it.each(["top", "bottom", "left", "right"] as const)("keeps the other margins when %s changes", (side) => {
        createWebsite().margin[side] = "50px";

        expect(sendToWorkadventure).toHaveBeenCalledExactlyOnceWith({
            type: "modifyUIWebsite",
            data: {
                id: "website-id",
                margin: { top: "1px", bottom: "2px", left: "3px", right: "4px", [side]: "50px" },
            },
        });
    });
});
