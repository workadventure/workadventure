import type { Page } from "@playwright/test";
import { expect } from "@playwright/test";
import Menu from "./menu";
import { dismissDuplicateUserConnectedModalIfShown } from "./duplicateUserModal";
import { dismissNoBrowserSoundInfoToast } from "./doNotDisturbInfoToast";

// for oidcLogin to work on mobile you must open the burger menu before calling this function
export async function oidcLogin(page: Page, userName = "User1", password = "pwd") {
    const loginButton = page.getByRole("button", { name: "Login" });
    const usernameInput = page.locator("#Input_Username");

    // Wait for the button first: after a logout, the game is still loading and its own load must not count below.
    await loginButton.waitFor();
    // Leave the current game before looking for the next screen, or its #main-layout would match at once.
    await Promise.all([page.waitForEvent("domcontentloaded"), loginButton.click()]);

    // With MAS, a logout does not end the OIDC mock session: logging in again goes straight back to the game.
    // MAS's own pages are skipped by its configuration (contrib/mas): a login that stops on one of them must fail here.
    await expect(usernameInput.or(page.locator("#main-layout")).first()).toBeVisible({ timeout: 50_000 });
    if (await usernameInput.isVisible()) {
        await usernameInput.fill(userName);
        await page.fill("#Input_Password", password);
        await page.click('button:has-text("Login")', {
            // Give ample time for login to occur
            timeout: 50000,
        });
    }

    // Dismiss the duplicate user connected modal if it is shown
    await dismissDuplicateUserConnectedModalIfShown(page);
    // Dismiss the do not disturb info toast if it is shown
    await dismissNoBrowserSoundInfoToast(page);

    await expect(page.locator("#main-layout")).toBeVisible({
        timeout: 50_000,
    });
}

export async function oidcLogout(page: Page) {
    await Menu.openMenu(page);
    await page.getByRole("button", { name: "Log out" }).click();
}

export async function oidcAdminTagLogin(page: Page) {
    await oidcLogin(page, "User1", "pwd");
}

export async function oidcMatrixUserLogin(page: Page, userName = "UserMatrix") {
    await oidcLogin(page, userName, "pwd");
}

export async function oidcMemberTagLogin(page: Page) {
    await oidcLogin(page, "User2", "pwd");
}
