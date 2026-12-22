import { expect, test } from "@playwright/test";
import { oidcLogin, oidcLogout } from "../utils/oidc";
import { evaluateScript } from "../utils/scripting";
import { publicTestMapUrl } from "../utils/urls";
import { getPage } from "../utils/auth";
import { isMobileViewport } from "../utils/isMobile";
import Menu from "../utils/menu";

test.describe("OpenId connect @oidc mobile @nofirefox @nodesktop", () => {
    test.beforeEach(async ({ viewport, browserName }) => {
        // skip on firefox because the browser is too slow
        // (this is specific to mobile format make sur it work on a regular format)
        test.skip(!isMobileViewport(viewport) || browserName === "firefox", "Run only on mobile non-Firefox");
    });

    // https://github.com/element-hq/synapse/issues/19303 - skip webkit due to synapse v1.144.0 OIDC issues
    test("Can login and logout @nowebkit", async ({ browser }, { project }) => {
        await using page = await getPage(browser, "Alice", publicTestMapUrl("tests/E2E/empty.json", "oidc"));

        await page.addLocatorHandler(page.getByText("Continue without webcam"), async () => {
            await page.getByText("Continue without webcam").click();
        });

        // Test if player variable is correct
        let isLogged = await evaluateScript(page, async () => {
            await WA.onInit();
            return WA.player.isLogged;
        });
        expect(isLogged).toBe(false);

        // Login and Logout
        await Menu.openMenu(page);
        await oidcLogin(page);

        // Test  if player variable is correct
        isLogged = await evaluateScript(page, async () => {
            await WA.onInit();
            return WA.player.isLogged;
        });
        expect(isLogged).toBe(true);

        // Logout User
        await oidcLogout(page);

        // Check user is Logout
        await expect(page.getByRole("button", { name: "Login" })).toBeVisible();

        // Let's try to login using the scripting API. The page leaves for the login page as soon as the game gets the
        // query, so the answer can arrive after the script is gone: do not wait for it.
        await evaluateScript(page, async () => {
            await WA.onInit();
            WA.nav.goToLogin().catch((error: unknown) => console.error(error));
        });

        // On page Login (WA.nav.goToLogin()) we should be logged in using the oidcLogin function
        await oidcLogin(page);

        // Open the menu to check the user name
        await Menu.openMenu(page);
        await expect(page.getByRole("button", { name: "Online" })).toBeVisible();
    });
});
