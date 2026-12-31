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

test("map storage resolves relative Tiled links from the WAM directory", async ({ page }) => {
    await page.route(new URL("maps", storage).href, (route) =>
        route.fulfill({
            json: {
                version: "1.0.0",
                maps: {
                    "floor/room.wam": { mapUrl: "./room.tmj" },
                    "remote.wam": { mapUrl: "https://maps.example.org/office.tmj" },
                },
            },
        }),
    );
    await page.goto(new URL("ui/", storage).href);
    const link = (name: string) => page.getByRole("link", { name, exact: true });
    await expect(link("floor/room.wam")).toHaveJSProperty("href", new URL("floor/room.wam", storage).href);
    await expect(link("./room.tmj")).toHaveJSProperty("href", new URL("floor/room.tmj", storage).href);
    const remote = "https://maps.example.org/office.tmj";
    await expect(link(remote)).toHaveJSProperty("href", remote);
});
