import { expect, test } from "@playwright/test";
import Map from "../utils/map";
import AreaEditor from "../utils/map-editor/areaEditor";
import { resetWamMaps } from "../utils/map-editor/uploader";
import MapEditor from "../utils/mapeditor";
import Menu from "../utils/menu";
import { map_storage_url } from "../utils/urls";
import { getPage } from "../utils/auth";
import { clickCoordinates } from "../utils/gameCoordinates";
import { isMobile } from "../utils/isMobile";

test.setTimeout(240_000); // Fix Webkit that can take more than 60s
test.use({
    baseURL: map_storage_url,
});

test.describe("Map editor @oidc @nomobile @nowebkit", () => {
    test.beforeEach(({ browserName, page }) => {
        test.skip(browserName === "webkit" || isMobile(page), "Map editor unavailable on mobile; WebKit camera issues");
    });

    test("another editor's changes to another area leave the selected area open", async ({ browser, request }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"));
        await Menu.openMapEditor(page);
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, { x: 1 * 32, y: 5 * 32 }, { x: 4 * 32, y: 8 * 32 });
        await AreaEditor.setAreaName(page, "Area X");

        // Record every name the panel shows (null when it is closed) from now on.
        await page.evaluate(() => {
            const shown: (string | null)[] = [];
            const record = () => {
                const name = document.querySelector<HTMLInputElement>('input[placeholder="MyArea"]')?.value ?? null;
                if (shown.at(-1) !== name) shown.push(name);
                return shown;
            };
            (window as unknown as { recordShownAreaNames: typeof record }).recordShownAreaNames = record;
            setInterval(record, 20);
        });

        await using page2 = await getPage(browser, "Admin2", Map.url("empty"));
        await Menu.openMapEditor(page2);
        await MapEditor.openAreaEditor(page2);
        await AreaEditor.drawArea(page2, { x: 6 * 32, y: 5 * 32 }, { x: 9 * 32, y: 8 * 32 });
        await AreaEditor.setAreaName(page2, "Area Y");
        await page2.getByPlaceholder("MyArea").blur();
        await page2.keyboard.press("Delete");
        await expect(page2.getByPlaceholder("MyArea")).toBeHidden();

        // Admin2 renames area X last: once Admin1 shows the new name, it has received all the commands above.
        await clickCoordinates(page2, { x: 2.5 * 32, y: 6.5 * 32 });
        await AreaEditor.setAreaName(page2, "Area X renamed");
        await expect(page.getByPlaceholder("MyArea")).toHaveValue("Area X renamed");

        // Sample once more: a background page may run the timer only once a second.
        const shownAreaNames = await page.evaluate(() =>
            (window as unknown as { recordShownAreaNames: () => (string | null)[] }).recordShownAreaNames(),
        );
        expect(shownAreaNames).toEqual(["Area X", "Area X renamed"]);
    });
});
