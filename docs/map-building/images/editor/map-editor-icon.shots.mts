import { expect, test } from "@playwright/test";
import { enter, frame, newPage, putMap, shot } from "../../../../tests/docs-screenshots/helpers";
import Menu from "../../../../tests/tests/utils/menu";
import { oidcAdminTagLogin } from "../../../../tests/tests/utils/oidc";

test("map editor icon", async ({ browser, request }) => {
    await putMap(request, "docs-map-editor-icon/office.wam");
    await using page = await newPage(browser);
    await enter(page, "docs-map-editor-icon/office.wam", "David");
    await oidcAdminTagLogin(page);
    await Menu.openMapMenu(page);

    const mapEditor = page.getByRole("button", { name: "Map editor" });
    await expect(mapEditor).toBeVisible();
    await frame(mapEditor);
    await shot(page, "map-editor-icon.png", { x: 640, y: 0, width: 640, height: 300 });
});
