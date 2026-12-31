import type { Page } from "@playwright/test";
import AreaEditor from "./map-editor/areaEditor";
import EntityEditor from "./map-editor/entityEditor";
import MapEditor from "./mapeditor";
import { expectWebsiteOpen } from "./map-editor/website";
import Menu from "./menu";

interface Coordinates {
    x: number;
    y: number;
}

class AreaAccessRights {
    private areaSize: { topLeft: Coordinates; bottomRight: Coordinates } = {
        topLeft: { x: 1 * 32, y: 2 * 32 },
        bottomRight: { x: 7 * 32, y: 7 * 32 },
    };

    public entityPositionInArea: Coordinates = { x: 4 * 32, y: 4 * 32 };
    public entityPositionOutsideArea: Coordinates = { x: 4 * 32, y: 8 * 32 };

    async openAreaEditorAndAddAreaWithRights(page: Page, writeRights: string[] = [], readRights: string[] = []) {
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, this.areaSize.topLeft, this.areaSize.bottomRight);
        await AreaEditor.setAreaRightProperty(page, writeRights, readRights);
    }

    async openAreaEditorAndAddPersonalAreaWithDynamicClaim(page: Page) {
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, this.areaSize.topLeft, this.areaSize.bottomRight);
        await AreaEditor.setPersonalAreaPropertyWithDynamicClaim(page);
    }

    async openAreaEditorAndAddArea(page: Page, topLeft?: Coordinates, bottomRight?: Coordinates) {
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, topLeft || this.areaSize.topLeft, bottomRight || this.areaSize.bottomRight);
    }

    async openEntityEditorAndAddEntityWithOpenLinkPropertyOutsideArea(page: Page) {
        await this.addWebsiteEntity(page, this.entityPositionOutsideArea);
    }

    async openEntityEditorAndAddEntityWithOpenLinkPropertyInsideArea(page: Page) {
        await this.addWebsiteEntity(page, this.entityPositionInArea);
    }

    private async addWebsiteEntity(page: Page, { x, y }: Coordinates) {
        await MapEditor.openEntityEditor(page);
        await EntityEditor.selectEntity(page, 0, "coffee");
        // The initial camera preview shifts the map when it disappears. Let it close before placing the object.
        await page.getByTestId("cameras-container").waitFor({ state: "detached" });
        await EntityEditor.moveAndClick(page, x, y);
        await EntityEditor.clearEntitySelection(page);
        await EntityEditor.moveAndClick(page, x, y);
        await EntityEditor.addProperty(page, "openWebsite");
        await page.getByPlaceholder("https://workadventu.re").first().fill("https://workadventu.re");
        await Menu.closeMapEditor(page);
        await EntityEditor.moveAndClick(page, x, y);
        await expectWebsiteOpen(page, "https://workadventu.re");
    }
}

export default new AreaAccessRights();
