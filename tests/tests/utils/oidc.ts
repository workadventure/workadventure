import type { Page } from "@playwright/test";
import { expect } from "@playwright/test";
import Menu from "./menu";
import { dismissDuplicateUserConnectedModalIfShown } from "./duplicateUserModal";
import { dismissNoBrowserSoundInfoToast } from "./doNotDisturbInfoToast";

// for oidcLogin to work on mobile you must open the burger menu before calling this function
export async function oidcLogin(page: Page, userName = "User1", password = "pwd") {
    await page.getByRole("button", { name: "Login" }).click();
    const usernameInput = page.locator("#Input_Username");
    // With MAS, a logout does not end the OIDC mock session: logging in again skips its form and goes straight to MAS.
    const withMas = Boolean(process.env.MATRIX_ADMIN_ACCESS_TOKEN);
    if (withMas) {
        await expect(usernameInput.or(masContinueButton(page)).first()).toBeVisible({ timeout: 40_000 });
    }
    if (!withMas || (await usernameInput.isVisible())) {
        await usernameInput.fill(userName, {
            timeout: 40_000,
        });
        await page.fill("#Input_Password", password);

        await page.click('button:has-text("Login")', {
            // Give ample time for login to occur
            timeout: 50000,
        });
    }

    await passMasScreens(page);

    // Dismiss the duplicate user connected modal if it is shown
    await dismissDuplicateUserConnectedModalIfShown(page);
    // Dismiss the do not disturb info toast if it is shown
    await dismissNoBrowserSoundInfoToast(page);

    await expect(page.locator("#main-layout")).toBeVisible({
        timeout: 50_000,
    });
}

/**
 * With Matrix authentication delegated to MAS (docker-compose.mas.yaml), the Matrix sign-in that follows the OpenID
 * login can stop on two MAS pages: "Create Account" the first time someone signs in, then "Continue to <client>?".
 * Without MAS, the game shows up and this returns at once.
 */
async function passMasScreens(page: Page) {
    const mainLayout = page.locator("#main-layout");
    const createAccount = page.getByRole("button", { name: "Create Account", exact: true });
    const continueButton = masContinueButton(page);
    for (let screen = 0; screen < 2; screen++) {
        await expect(mainLayout.or(createAccount).or(continueButton).first()).toBeVisible({ timeout: 50_000 });
        if (await mainLayout.isVisible()) {
            return;
        }
        await ((await createAccount.isVisible()) ? createAccount : continueButton).click();
    }
}

function masContinueButton(page: Page) {
    return page.getByRole("button", { name: "Continue", exact: true });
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
