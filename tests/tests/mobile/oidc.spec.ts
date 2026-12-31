import { expect, test } from "@playwright/test";
import { completeOidcLogin, oidcLogin, oidcLogout, openOidcLoginFromScript } from "../utils/oidc";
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
    test("Can login and logout @nowebkit", async ({ browser }) => {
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

        await openOidcLoginFromScript(page);
        await completeOidcLogin(page);

        // Open the menu to check the user name
        await Menu.openMenu(page);
        await expect(page.getByRole("button", { name: "Online" })).toBeVisible();
    });
});
