import { expect, test } from "@playwright/test";
import Map from "./utils/map";
import Menu from "./utils/menu";
import { getPage } from "./utils/auth";

// DIAGNOSTIC ONLY (not for merge): Firefox tabs sometimes crash on page.reload(). Reload until one does.
test.describe("Firefox reload crash @nomobile @nowebkit", () => {
    test("reloading a world page 200 times, at random moments after it loads", async ({ browser, browserName }) => {
        test.skip(browserName !== "firefox", "Firefox only");
        test.setTimeout(1_200_000);
        await using page = await getPage(browser, "Admin1", Map.url("empty"));
        let crashed = false;
        page.on("crash", () => {
            crashed = true;
            console.log(`[diag] page crashed at ${new Date().toISOString()}`);
        });
        for (let i = 1; i <= 200 && !crashed; i++) {
            const start = Date.now();
            await page.reload().catch((error: unknown) => console.log(`[diag] reload ${i} failed`, error));
            if (!crashed) {
                await Menu.waitForMapLoad(page);
            }
            console.log(`[diag] reload ${i} ${crashed ? "CRASHED" : "ok"} in ${Date.now() - start} ms`);
            // The onboarding crashes came while the chat was starting up: reload at varying moments after the load.
            // eslint-disable-next-line playwright/no-wait-for-timeout
            await page.waitForTimeout(Math.random() * 1500);
        }
        expect(crashed).toBe(false);
    });
});
