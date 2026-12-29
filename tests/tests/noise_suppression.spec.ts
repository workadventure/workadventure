import { expect, test } from "@playwright/test";
import { getPage } from "./utils/auth";
import { isMobile } from "./utils/isMobile";
import Menu from "./utils/menu";
import { publicTestMapUrl } from "./utils/urls";

test.describe("Noise suppression @nomobile @nowebkit", () => {
    test.beforeEach("Skip unsupported browsers", ({ browserName, page }) => {
        if (browserName === "webkit" || isMobile(page)) {
            test.skip();
        }
    });

    test("should enable custom noise suppression without staying stuck loading or showing an error", async ({
        browser,
    }) => {
        await using page = await getPage(
            browser,
            "User1",
            publicTestMapUrl("tests/E2E/empty.json", "noise-suppression"),
            {
                pageCreatedHook: (page) =>
                    page.addInitScript(() => {
                        if (window.origin === "null") return;
                        localStorage.setItem("noiseSuppressionEnabled", "false");
                        localStorage.setItem("noiseSuppressionProvider", "workadventure");
                    }),
            },
        );

        await Menu.turnOnMicrophone(page);
        await Menu.openMediaSettings(page);

        await page.getByTestId("microphone-settings-button").click();
        await expect(page.getByTestId("microphone-settings-section")).toBeVisible();

        await page.locator("#noise-suppression-settings-toggle").evaluate((input: HTMLInputElement) => input.click());
        await expect(page.locator("#noise-suppression-settings-toggle")).toBeChecked();

        await page
            .locator("#noise-suppression-provider-workadventure")
            .evaluate((input: HTMLInputElement) => input.click());
        await expect(page.locator("#noise-suppression-provider-workadventure")).toBeChecked();

        const noiseSuppressionPanel = page.getByTestId("microphone-settings-section");
        await expect(noiseSuppressionPanel).toHaveAttribute("data-noise-suppression-status", "ready", {
            timeout: 30_000,
        });
        await expect(noiseSuppressionPanel.getByTestId("noise-suppression-loading")).toBeHidden();
        await expect(noiseSuppressionPanel.getByTestId("noise-suppression-error")).toBeHidden();
    });
});
