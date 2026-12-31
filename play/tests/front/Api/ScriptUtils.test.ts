import { describe, expect, it, vi } from "vitest";
import { scriptUtils } from "../../../src/front/Api/ScriptUtils";

vi.mock("../../../src/front/Administration/AnalyticsClient", () => ({ analyticsClient: {} }));
vi.mock("../../../src/front/Phaser/Game/GameManager", () => ({
    gameManager: { getCurrentGameScene: () => ({ connection: { userRoomToken: "room" } }) },
}));

describe("website destinations", () => {
    it.each([
        ["https://app.klaxoon.com/join/example", "from=embedded"],
        ["https://docs.google.com/document/d/example/edit", "embedded=true"],
    ])("keeps embed parameters inside the map for %s", (base, parameter) => {
        const embedded = `${base}?lang=en&${parameter}#part`;
        expect(scriptUtils.getWebsiteUrl(embedded, "iframe")).toBe(embedded);
        expect(scriptUtils.getWebsiteUrl(embedded)).toBe(`${base}?lang=en#part`);
    });

    it("keeps relative map links and attaches the current room token to connected Cards frames", () => {
        const link = "https://member.workadventu.re/cards?tenant=example&training=one";
        expect(scriptUtils.getWebsiteUrl("../guide.html", "iframe")).toBe("../guide.html");
        expect(scriptUtils.getWebsiteUrl(link, "iframe")).toBe(link + "&token=room");
    });
});
