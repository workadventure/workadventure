import type { Page } from "@playwright/test";
import { expect } from "@playwright/test";
import { expectInViewport } from "./viewport";

class MapEditor {
    async openConfigureMyRoom(page: Page) {
        await page.locator("section.side-bar-container .side-bar .tool-button button#WAMSettingsEditor").click();
        await expectInViewport(".configure-my-room", page);
        // The popup waits 200 ms, then flies in from 100 px to the right. While it waits it does not move, so a click
        // then passes Playwright's stability check and lands 100 px beside its target. It ends at opacity 1.
        await expect(page.locator(".configure-my-room")).toHaveCSS("opacity", "1");
    }

    async openAreaEditor(page: Page) {
        await page.locator("section.side-bar-container .side-bar .tool-button button#AreaEditor").first().click();
    }

    async openEntityEditor(page: Page) {
        await page
            .locator("section.side-bar-container .side-bar .tool-button button#EntityEditor")
            .first()
            .click(/*{force: true}*/);
        // note: set click force to true because sometimes a property tooltip is overlapping the button
    }

    async openExploration(page: Page) {
        await page.locator("section.side-bar-container .side-bar .tool-button button#ExploreTheRoom").first().click();
    }

    async openTrashEditor(page: Page) {
        await page.locator("section.side-bar-container .side-bar .tool-button button#TrashEditor").first().click();
    }
}

export default new MapEditor();
