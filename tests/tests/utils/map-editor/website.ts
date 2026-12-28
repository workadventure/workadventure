import { expect, type Page } from "@playwright/test";

export async function expectWebsiteOpen(page: Page, url: string, displayedUrl = url) {
    const container = page.locator("#cowebsites-container");
    await expect(container).toBeVisible();
    await expect(container).toContainText(displayedUrl);
    const iframe = page.locator('iframe[title="Cowebsite"]:visible');
    await expect(iframe).toHaveJSProperty("src", new URL(url).href);
}
