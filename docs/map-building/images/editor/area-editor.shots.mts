import { expect, test } from "@playwright/test";
import {
    badge,
    clipOf,
    enter,
    frame,
    newPage,
    putMap,
    shot,
    showMap,
} from "../../../../tests/docs-screenshots/helpers";
import AreaEditor from "../../../../tests/tests/utils/map-editor/areaEditor";
import MapEditor from "../../../../tests/tests/utils/mapeditor";
import Menu from "../../../../tests/tests/utils/menu";
import { oidcAdminTagLogin } from "../../../../tests/tests/utils/oidc";

test("area editor", async ({ browser, request }) => {
    await putMap(request, "docs-area-editor/office.wam");
    await using page = await newPage(browser);
    await page.setViewportSize({ width: 1400, height: 900 });
    await enter(page, "docs-area-editor/office.wam", "David");
    await oidcAdminTagLogin(page);
    await Menu.openMapEditor(page);
    await MapEditor.openAreaEditor(page);
    await AreaEditor.drawArea(page, { x: 4 * 32, y: 5 * 32 }, { x: 9 * 32, y: 9 * 32 });
    // drawArea() may turn the camera on
    await Menu.turnOffCamera(page);
    await expect(page.locator("#cameras-container").getByText("You", { exact: true })).toBeHidden();

    const buttons = page.locator(".map-editor .properties-buttons button");
    await showMap(page, false);
    for (const { testId, image } of [
        { testId: "addSilentProperty", image: "silent_property.png" },
        { testId: "focusable", image: "focusable_property.png" },
    ]) {
        await frame(page.getByTestId(testId));
        await shot(page, image, await clipOf(buttons, 8));
        await frame(page.getByTestId(testId), false);
    }
    await showMap(page, true);

    await badge(page, page.getByTestId("map-menu"), 1, true);
    await badge(page, page.locator("button#AreaEditor").first(), 2);
    await shot(page, "area_editor.png");
});
