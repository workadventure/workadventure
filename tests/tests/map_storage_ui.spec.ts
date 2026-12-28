import { expect, test } from "@playwright/test";
import { map_storage_url } from "./utils/urls";

const storage = new URL(map_storage_url);
test.use({
    httpCredentials: {
        origin: storage.origin,
        username: storage.username,
        password: storage.password,
    },
});
storage.username = "";
storage.password = "";

test("map storage opens its bundled UI and lists maps after authentication", async ({ page }) => {
    await page.goto(storage.href);
    await expect(page).toHaveURL(new URL("ui/", storage).href);
    await expect(page.getByRole("heading", { name: "Maps list" })).toBeVisible();
    await expect(page.locator('form[method="post"]')).toHaveJSProperty("action", new URL("upload", storage).href);
});
