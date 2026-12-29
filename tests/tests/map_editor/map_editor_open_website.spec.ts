import { expect, test, type Page } from "@playwright/test";
import Map from "../utils/map";
import AreaEditor from "../utils/map-editor/areaEditor";
import EntityEditor from "../utils/map-editor/entityEditor";
import { resetWamMaps } from "../utils/map-editor/uploader";
import MapEditor from "../utils/mapeditor";
import { expectWebsiteOpen } from "../utils/map-editor/website";
import Menu from "../utils/menu";
import { map_storage_url, maps_test_url } from "../utils/urls";
import { getPage } from "../utils/auth";
import { isMobile } from "../utils/isMobile";
import { assertLogMessage, startRecordLogs } from "../utils/log";

test.setTimeout(240_000); // Fix Webkit that can take more than 60s
test.use({
    baseURL: map_storage_url,
});

async function setKlaxoonLink(page: Page) {
    // Explicitly choose an iframe so the external site's current embedding policy cannot change the test mode.
    const newTab = page.getByTestId("newTab");
    await newTab.click();
    await expect(page.locator("#newTab")).toBeChecked();
    await newTab.click();
    await expect(page.locator("#newTab")).not.toBeChecked();

    const link = page.getByPlaceholder("https://app.klaxoon.com/").first();
    await link.fill("https://app.klaxoon.com/join/KXEWMSE3NF2M");
    await link.blur();
    await expect(link).toHaveValue(/^https:\/\/app\.klaxoon\.com\/join\/KXEWMSE3NF2M\?from=[^&]+$/);
    return link.inputValue();
}

test.describe("Map editor @oidc @nomobile @nowebkit", () => {
    test.beforeEach("Ignore tests on mobile because map editor not available for mobile devices", ({ page }) => {
        // Map Editor not available on mobile
        test.skip(isMobile(page), "Map editor is not available on mobile");
    });

    test.beforeEach("Ignore tests on webkit because of issue with camera and microphone", ({ browserName }) => {
        // WebKit has issue with camera
        test.skip(browserName === "webkit", "WebKit has issues with camera/microphone");
    });

    test("Successfully set open website area in the map editor, with working Scripting API @nofirefox", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"));

        await Menu.openMapEditor(page);
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, { x: 4 * 32, y: 4 * 32 }, { x: 6 * 32, y: 6 * 32 });
        await AreaEditor.setAreaName(page, "My app zone");

        await AreaEditor.addProperty(page, "openWebsite");
        await page.getByRole("textbox", { name: "Link URL" }).fill(maps_test_url + "iframe.php");
        await page.getByText("Link URL").click();

        await Map.teleportToPosition(page, 5 * 32, 5 * 32);

        // Let's check a warning message is displayed in the logs saying the Allow API checkbox is not checked
        startRecordLogs(page);

        await page
            .locator('iframe[title="Cowebsite"]')
            .contentFrame()
            .getByRole("button", { name: "Send chat message" })
            .click();

        await assertLogMessage(page, "It seems an iFrame is trying to communicate with WorkAdventure");

        await Map.teleportToPosition(page, 0, 0);

        // eslint-disable-next-line playwright/no-force-option
        await page.locator("#allowAPI").check({ force: true });

        await Map.teleportToPosition(page, 5 * 32, 5 * 32);

        await page
            .locator('iframe[title="Cowebsite"]')
            .contentFrame()
            .getByRole("button", { name: "Send chat message" })
            .click();

        await expect(page.getByText("Hello world!")).toBeVisible();
    });

    // Test to set Klaxoon application in the area with the map editor
    test("Successfully set Klaxoon's application in the area in the map editor", async ({ browser, request }) => {
        test.skip(
            process.env.NO_KLAXOON_SECRET === "true",
            "Skip Klaxoon test when the KLAXOON_CLIENT_ID secret is not available (forks, Dependabot)",
        );

        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"));

        await Menu.openMapEditor(page);
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, { x: 4 * 32, y: 4 * 32 }, { x: 6 * 32, y: 6 * 32 });
        await AreaEditor.setAreaName(page, "My app zone");

        // Adding the property opens the activity picker before the user enters the area.
        const popup = page.waitForEvent("popup");
        await AreaEditor.addProperty(page, "openWebsiteKlaxoon");
        const picker = await popup;
        await picker.close();

        const embedUrl = await setKlaxoonLink(page);
        await Menu.closeMapEditor(page);
        await expect
            .poll(async () => (await request.get("maps/empty.wam")).json())
            .toMatchObject({
                areas: [
                    {
                        properties: expect.arrayContaining([
                            expect.objectContaining({ link: embedUrl, newTab: false }),
                        ]),
                    },
                ],
            });
        await using visitor = await getPage(browser, "Alice", Map.url("empty"));
        await Map.teleportToPosition(visitor, 5 * 32, 5 * 32);
        await expectWebsiteOpen(visitor, embedUrl, "https://app.klaxoon.com/join/KXEWMSE3NF2M");
    });

    test("Successfully set GoogleWorkspace's applications in the area in the map editor", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"));

        await Menu.openMapEditor(page);
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, { x: 4 * 32, y: 4 * 32 }, { x: 6 * 32, y: 6 * 32 });

        await AreaEditor.setAreaName(page, "My app zone");

        // add property Google Docs
        await AreaEditor.addProperty(page, "openWebsiteGoogleDocs");
        // add property Google Sheets
        await AreaEditor.addProperty(page, "openWebsiteGoogleSheets");
        // add property Google Slides
        await AreaEditor.addProperty(page, "openWebsiteGoogleSlides");
        // add property Google Slides
        await AreaEditor.addProperty(page, "openWebsiteGoogleDrive");

        // fill Google Docs link
        const googleDockButtonLocator = page
            .getByPlaceholder("https://docs.google.com/document/d/1iFHmKL4HJ6WzvQI-6FlyeuCy1gzX8bWQ83dNlcTzigk/edit")
            .first();
        // While the link is not filled, loop to fill it
        await googleDockButtonLocator.fill(
            "https://docs.google.com/document/d/1iFHmKL4HJ6WzvQI-6FlyeuCy1gzX8bWQ83dNlcTzigk/edit",
        );
        await googleDockButtonLocator.first().blur({ timeout: 10_000 });
        await expect(googleDockButtonLocator).toHaveValue(
            "https://docs.google.com/document/d/1iFHmKL4HJ6WzvQI-6FlyeuCy1gzX8bWQ83dNlcTzigk/edit?embedded=true",
            { timeout: 10_000 },
        );

        // fill Google Sheets link
        const googleSheetsButtonLocator = page
            .getByPlaceholder(
                "https://docs.google.com/spreadsheets/d/1SBIn3IBG30eeq944OhT4VI_tSg-b1CbB0TV0ejK70RA/edit",
            )
            .first();
        await googleSheetsButtonLocator.fill(
            "https://docs.google.com/spreadsheets/d/1SBIn3IBG30eeq944OhT4VI_tSg-b1CbB0TV0ejK70RA/edit",
        );
        await googleSheetsButtonLocator.first().blur({ timeout: 10_000 });
        await expect(googleSheetsButtonLocator).toHaveValue(
            "https://docs.google.com/spreadsheets/d/1SBIn3IBG30eeq944OhT4VI_tSg-b1CbB0TV0ejK70RA/edit?embedded=true",
            { timeout: 10_000 },
        );

        // fill Google Slides link
        const googleSlidesButtonLocator = page
            .getByPlaceholder(
                "https://docs.google.com/presentation/d/1fU4fOnRiDIvOoVXbksrF2Eb0L8BYavs7YSsBmR_We3g/edit",
            )
            .first();
        // While the link is not filled, loop to fill it
        await googleSlidesButtonLocator.fill(
            "https://docs.google.com/presentation/d/1fU4fOnRiDIvOoVXbksrF2Eb0L8BYavs7YSsBmR_We3g/edit",
        );
        await googleSlidesButtonLocator.first().blur({ timeout: 10_000 });
        await expect(googleSlidesButtonLocator).toHaveValue(
            "https://docs.google.com/presentation/d/1fU4fOnRiDIvOoVXbksrF2Eb0L8BYavs7YSsBmR_We3g/edit?embedded=true",
            { timeout: 10_000 },
        );

        // fill Google Drive link
        const googleDriveButtonLocator = page
            .getByPlaceholder("https://drive.google.com/file/d/1DjNjZVbVeQO9EvgONLzCtl6wG-kxSr9Z/preview")
            .first();
        await googleDriveButtonLocator.fill(
            "https://drive.google.com/file/d/1DjNjZVbVeQO9EvgONLzCtl6wG-kxSr9Z/preview",
        );
        await googleDriveButtonLocator.first().blur({ timeout: 10_000 });
        await expect(googleDriveButtonLocator).toHaveValue(
            "https://drive.google.com/file/d/1DjNjZVbVeQO9EvgONLzCtl6wG-kxSr9Z/preview",
            { timeout: 10_000 },
        );

        // close object selector
        await Menu.closeMapEditor(page);

        // teleport on the area position and open the popup
        await Map.teleportToPosition(page, 5 * 32, 5 * 32);

        // check if the iframe was opened and button thumbnail is visible
        await page.getByTestId("tab1").getByText("Docs", { exact: true }).click();
        await page.getByTestId("tab2").getByText("Docs", { exact: true }).click();
        await page.locator(".flex-0 > .w-10").click();
        await page.getByTestId("tab2").getByText("Docs", { exact: true }).click();
        await page.getByTestId("tab3").getByText("Docs", { exact: true }).click();
        await page.locator("div:nth-child(3) > .w-10").click();
        await page.getByText("Drive", { exact: true }).click();
        await page.locator("div:nth-child(3) > .w-10").click();
        await page.getByText("Drive", { exact: true }).click();
    });

    test("Successfully set GoogleWorkspace's application entity in the map editor", async ({ browser, request }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"));

        // open map editor
        await Menu.openMapEditor(page);
        await MapEditor.openEntityEditor(page);

        // select entity and push it into the map
        await EntityEditor.selectEntity(page, 0, "coffee");
        await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);

        // quit object selector
        await EntityEditor.clearEntitySelection(page);
        await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);

        // add property Google Docs
        await EntityEditor.addProperty(page, "openWebsiteGoogleDocs");
        // fill Google Docs link
        await page
            .getByPlaceholder("https://docs.google.com/document/d/1iFHmKL4HJ6WzvQI-6FlyeuCy1gzX8bWQ83dNlcTzigk/edit")
            .first()
            .fill("https://docs.google.com/document/d/1iFHmKL4HJ6WzvQI-6FlyeuCy1gzX8bWQ83dNlcTzigk/edit");

        // add property Google Sheets
        await EntityEditor.addProperty(page, "openWebsiteGoogleSheets");
        // fill Google Sheets link
        await page
            .getByPlaceholder(
                "https://docs.google.com/spreadsheets/d/1SBIn3IBG30eeq944OhT4VI_tSg-b1CbB0TV0ejK70RA/edit",
            )
            .first()
            .fill("https://docs.google.com/spreadsheets/d/1SBIn3IBG30eeq944OhT4VI_tSg-b1CbB0TV0ejK70RA/edit");

        // add property Google Slides
        await EntityEditor.addProperty(page, "openWebsiteGoogleSlides");
        // fill Google Slides link
        await page
            .getByPlaceholder(
                "https://docs.google.com/presentation/d/1fU4fOnRiDIvOoVXbksrF2Eb0L8BYavs7YSsBmR_We3g/edit",
            )
            .first()
            .fill("https://docs.google.com/presentation/d/1fU4fOnRiDIvOoVXbksrF2Eb0L8BYavs7YSsBmR_We3g/edit");

        // add property Google Drive
        await EntityEditor.addProperty(page, "openWebsiteGoogleDrive");
        // fill Google Drive link
        await page
            .getByPlaceholder("https://drive.google.com/file/d/1DjNjZVbVeQO9EvgONLzCtl6wG-kxSr9Z/preview")
            .first()
            .fill("https://drive.google.com/file/d/1DjNjZVbVeQO9EvgONLzCtl6wG-kxSr9Z/preview");

        // close object selector
        await Menu.closeMapEditor(page);

        // click on the object and open popup
        await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);

        // check if the popup with application is opened and can be close
        await expect(page.getByRole("button", { name: "Open Google Drive" })).toBeVisible();
        await expect(page.getByRole("button", { name: "Open Google Slides" })).toBeVisible();
        await expect(page.getByRole("button", { name: "Open Google Sheets" })).toBeVisible();
        await expect(page.getByRole("button", { name: "Open Google Docs" })).toBeVisible();

        // Check that the button close the popup is visible
        await expect(page.getByTestId("closeActionsMenuButton")).toBeVisible();
    });

    test("Successfully set Klaxoon's application entity in the map editor @local", async ({ browser, request }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"));

        // open map editor
        await Menu.openMapEditor(page);
        await MapEditor.openEntityEditor(page);

        // select entity and push it into the map
        await EntityEditor.selectEntity(page, 0, "coffee");
        await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);

        // quit object selector
        await EntityEditor.clearEntitySelection(page);
        await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);

        // add property Klaxoon
        await EntityEditor.addProperty(page, "openWebsiteKlaxoon");

        const embedUrl = await setKlaxoonLink(page);
        await Menu.closeMapEditor(page);
        await page.getByTestId("cameras-container").waitFor({ state: "detached" });
        await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);
        await expectWebsiteOpen(page, embedUrl);
    });

    test("Entity opening a website in a new tab opens it on every activation", async ({ browser, request }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"));

        await Menu.openMapEditor(page);
        await MapEditor.openEntityEditor(page);
        await EntityEditor.selectEntity(page, 0, "coffee");
        await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);
        await EntityEditor.clearEntitySelection(page);
        await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);

        await EntityEditor.addProperty(page, "openWebsite");
        const link = maps_test_url + "iframe.php";
        const linkInput = page.getByPlaceholder("https://workadventu.re").first();
        await linkInput.fill(link);
        // Leaving the field checks the link, which disables the field and moves the form around until it is done.
        // Left to the click on the switch, it would move the switch away between the press and the release.
        await linkInput.blur();
        await expect(linkInput).toBeEnabled();
        // The checkbox itself is visually hidden (a forced click on it lands outside its label): click the switch.
        await page.getByTestId("newTab").click();
        await expect(page.locator("#newTab")).toBeChecked();
        await Menu.closeMapEditor(page);

        // The second activation used to do nothing until the page was reloaded.
        for (let i = 0; i < 2; i++) {
            // Closing a popup can leave the game canvas unfocused until the next click.
            await page.bringToFront();
            await expect.poll(() => page.evaluate(() => document.hasFocus())).toBe(true);
            const popupPromise = page.waitForEvent("popup");
            await EntityEditor.moveAndClick(page, 1.5 * 32, 3.5 * 32);
            const popup = await popupPromise;
            await expect(popup).toHaveURL(link);
            await popup.close();
        }
    });

    // Create test for Google picker docs
    // test('Successfully open Google picker for docs', async ({ page, browser, request, browserName }) => {});
    // Create test for Google picker spreadsheet
    // Create test for Google picker presentation
    // Create test for Google picker drive
});
