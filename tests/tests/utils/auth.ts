import fs from "fs";
import type { Browser, BrowserContext, BrowserContextOptions, Page } from "playwright/test";
import { expect } from "playwright/test";
import { oidcAdminTagLogin, oidcMatrixUserLogin, oidcMemberTagLogin, oidcLogin } from "./oidc";
import Menu from "./menu";
import { play_url } from "./urls";
import { dismissPwaInstallScreenIfShown } from "./pwaInstall";
import { dismissDuplicateUserConnectedModalIfShown } from "./duplicateUserModal";
import { dismissNoBrowserSoundInfoToast, dismissNoMicrophoneSoundToast } from "./doNotDisturbInfoToast";

/**
 * `getPage()` gives every page its own browser context, and nothing else ever closes those
 * contexts, so `page.close()` has to close the context too or it leaks for the rest of the worker.
 *
 * Closing the context is enough on its own: juggler's `BrowserContext.destroy()` already closes
 * every page of the context and waits for each `TargetDestroyed`. Closing the page first only adds
 * a second, redundant teardown of the same tab — and because juggler drops a page from
 * `context.pages` on the async `TabClose` event, that second close can land on a window Firefox has
 * already stopped tracking, which is where Firefox 153 throws
 * `Browser.removeBrowserContext ... can't access property "_maybeDontRestoreTabs"`.
 *
 * `Page` already implements `Symbol.asyncDispose` as `close()`, so patching `close` is all it takes
 * for `await using page = await getPage(...)` to tear the context down as well.
 */
/**
 * Firefox 153 (bundled with Playwright 1.62) intermittently throws out of `context.close()`:
 *
 *     Protocol error (Browser.removeBrowserContext): can't access property
 *     "_maybeDontRestoreTabs", this._windows[aWindow.__SSi] is undefined
 *
 * `SessionStore.maybeDontRestoreTabs()` indexes `this._windows[aWindow.__SSi]` with no guard, so it
 * throws when juggler closes the last tab of a window SessionStore is no longer tracking. It is
 * purely teardown-time bookkeeping for session restore, which tests never use, and every assertion
 * in the test has already run by the time it fires — but it still fails the test.
 *
 * This is a workaround, not a fix. Firefox bails out of `closeWindow()` before it reaches
 * `window.close()`, so the window it failed to close leaks for the rest of the worker. That happens
 * whether or not we rethrow, so swallowing costs nothing beyond hiding the leak. Drop this once the
 * upstream bug is fixed.
 */
async function closeContext(context: BrowserContext): Promise<void> {
    try {
        await context.close();
    } catch (e) {
        if (!(e instanceof Error)) {
            throw e;
        }
        if (e.message.includes("has been closed") || e.message.includes("_maybeDontRestoreTabs")) {
            return;
        }
        throw e;
    }
}

function disposeWithContext(page: Page): Page {
    const context = page.context();
    let closePromise: Promise<void> | undefined;

    page.close = () => {
        closePromise ??= closeContext(context);
        return closePromise;
    };

    return page;
}

type UserName =
    | "Alice"
    | "Bob"
    | "Charlie"
    | "Eve"
    | "Mallory"
    | "Admin1"
    | "Admin2"
    | "Member1"
    | "UserMatrix"
    | "UserLogin1"
    | "John"
    | "UserMatrix2"
    | "User1"
    | "Carol"
    | "Dave";

function selectWoka(name: string): number {
    let res = 0;
    for (let i = 0; i < name.length; i++) {
        res += name.charCodeAt(i);
    }
    return res % 10;
}

function isJsonCreate(name: string): boolean {
    const file: string = "./.auth/" + name + ".json";
    if (!fs.existsSync(file)) {
        return false;
    }

    const stats = fs.statSync(file);
    const timeCreation = stats.mtime.getTime();
    const twoHoursAgo = new Date().getTime() - 60 * 60 * 1000; // 1 hour in ms
    if (timeCreation <= twoHoursAgo) {
        return false;
    }
    // Storage is per origin: a state saved against another deployment (PLAY_URL changed) is worthless here
    const state = JSON.parse(fs.readFileSync(file, "utf8")) as { origins?: { origin: string }[] };
    return (state.origins ?? []).some((entry) => entry.origin === new URL(play_url).origin);
}

/**
 * Goes through the screens of a page that shows the login screen (name, Woka, camera and microphone) up to
 * the map, then through the OpenID login of the users that have one.
 */
export async function logIn(page: Page, name: UserName): Promise<void> {
    const loginSceneNameInput = page.getByTestId("loginSceneNameInput");
    const loginSubmitButton = page.locator("button.loginSceneFormSubmit");

    await loginSceneNameInput.fill(name);
    await expect(loginSubmitButton).toBeVisible();
    await loginSceneNameInput.press("Enter");

    await expect(page.locator("button.selectCharacterSceneFormSubmit")).toBeVisible();
    for (let i = 0; i < selectWoka(name); i++) {
        await page.keyboard.press("ArrowRight");
    }
    await page.click("button.selectCharacterSceneFormSubmit");

    // selectMedia
    await expect(page.locator("h2", { hasText: "Turn on your camera and microphone" })).toBeVisible();
    // Save stores the selected devices only once both are chosen (same fix as PR #6776): clicking earlier leaves the
    // user with camera and microphone off.
    if (page.context().browser()?.browserType().name() !== "webkit") {
        await expect(page.getByText("Turn off your camera")).toBeHidden();
        await expect(page.getByText("Turn off your microphone")).toBeHidden();
    }
    await page.click("text=Save");

    await dismissDuplicateUserConnectedModalIfShown(page);
    await dismissPwaInstallScreenIfShown(page);
    await dismissNoBrowserSoundInfoToast(page);
    await dismissNoMicrophoneSoundToast(page);
    await closeOnboardingWhenShown(page);

    if (page.context().browser()?.browserType().name() !== "webkit") {
        await Menu.expectButtonState(page, "microphone-button", "normal");
        await Menu.expectButtonState(page, "camera-button", "normal");
    } else {
        await Menu.expectButtonState(page, "microphone-button", "forbidden");
        await Menu.expectButtonState(page, "camera-button", "forbidden");
    }

    switch (name) {
        case "Admin1":
        case "Admin2":
            await oidcAdminTagLogin(page);
            await waitForMatrixLogin(page);
            break;
        case "Member1":
            await oidcMemberTagLogin(page);
            await waitForMatrixLogin(page);
            break;
        case "UserMatrix":
            await oidcMatrixUserLogin(page);
            await waitForMatrixLogin(page);
            break;
        case "UserMatrix2":
            await oidcMatrixUserLogin(page, "UserMatrix2");
            await waitForMatrixLogin(page);
            break;
        case "UserLogin1":
            await oidcLogin(page);
            await waitForMatrixLogin(page);
            break;
        default:
            break;
    }
}

async function createUser(
    name: UserName,
    browser: Browser,
    url: string,
    contextOptions?: BrowserContextOptions,
): Promise<void> {
    if (isJsonCreate(name)) {
        return;
    }
    const context: BrowserContext = await browser.newContext(contextOptions);
    const page: Page = await context.newPage();
    const targetUrl = new URL(url, play_url).toString();

    await page.goto(targetUrl);
    await logIn(page, name);

    await page.context().storageState({ path: "./.auth/" + name + ".json" });

    // Closing the context closes its pages; closing the page first is the redundant second teardown
    // that Firefox 153 chokes on. See `disposeWithContext`.
    await closeContext(context);
}

/**
 * The OpenID login hands the page a single-use Matrix login token, which it swaps for an access token right after
 * /me. The map does not wait for that, so saving the state as soon as the map shows could miss the Matrix session.
 */
async function waitForMatrixLogin(page: Page): Promise<void> {
    await page.waitForFunction(() => localStorage.getItem("matrixAccessToken") !== null, undefined, {
        timeout: 60_000,
    });
}

export async function getPage(
    browser: Browser,
    name: UserName,
    url: string,
    options: {
        pageCreatedHook?: (page: Page) => void | Promise<void>;
        /** Extra options for the page's context, e.g. a phone viewport with touch for one test. */
        contextOptions?: BrowserContextOptions;
        /** Leave the tutorial, announcements and tips on screen. By default they are closed as soon as they show. */
        keepOnboardingTips?: boolean;
    } = {},
): Promise<Page> {
    await createUser(name, browser, url, options.contextOptions);
    const newBrowser: BrowserContext = await browser.newContext({
        ...options.contextOptions,
        storageState: "./.auth/" + name + ".json",
    });
    // Noise suppression is on by default: turn it off so that each page does not load the noise suppression models.
    // Only when unset, so a test that turns it on keeps its choice across reloads.
    await newBrowser.addInitScript(() => {
        // Initial blank pages and sandboxed frames can have opaque origins without localStorage.
        if (window.origin === "null") {
            return;
        }
        if (localStorage.getItem("noiseSuppressionEnabled") === null) {
            localStorage.setItem("noiseSuppressionEnabled", "false");
        }
    });
    const page: Page = await newBrowser.newPage();
    if (options.pageCreatedHook) {
        await options.pageCreatedHook(page);
    }
    const targetUrl = new URL(url, play_url).toString();
    await page.goto(targetUrl);
    await dismissPwaInstallScreenIfShown(page, true);
    await dismissDuplicateUserConnectedModalIfShown(page, true);
    await dismissNoBrowserSoundInfoToast(page);
    await dismissNoMicrophoneSoundToast(page);
    if (!options.keepOnboardingTips) {
        await closeOnboardingWhenShown(page);
    }

    await expect(page.getByTestId("microphone-button")).toBeVisible({ timeout: 120_000 });
    return disposeWithContext(page);
}

/**
 * The tutorial and announcements open as a modal when the map loads. A user's onboarding state outlives the test (it is
 * a persisted player variable), so a tour can also show up in any test from the user's second day on a long-lived
 * stack. Closing them records them as dismissed, and they do not come back.
 */
export async function closeOnboardingWhenShown(page: Page) {
    for (const [shown, close] of [
        ["onboarding-modal", "onboarding-modal-close"],
        ["onboarding-popover", "onboarding-popover-close"],
    ]) {
        await page.addLocatorHandler(page.getByTestId(shown), async () => {
            try {
                await page.getByTestId(close).click();
            } catch (e) {
                if (e instanceof Error && e.message.includes("Target page, context or browser has been closed")) {
                    return;
                }
                throw e;
            }
        });
    }
}
