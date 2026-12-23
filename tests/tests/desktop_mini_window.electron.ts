import type { ElectronApplication, Page } from "@playwright/test";
import { expect, test } from "@playwright/test";
import { publicTestMapUrl } from "./utils/urls";
import { getPage, logIn } from "./utils/auth";
import Map from "./utils/map";
import Menu from "./utils/menu";
import { evaluateScript } from "./utils/scripting";
import { expectLivekitConnectionsCountToBe, expectWebRtcConnectionsCountToBe } from "./utils/webRtc";
import { getMiniWindow, getWorldPage, isMiniWindowShown, launchDesktopApp } from "./utils/desktop";
import { resetWamMaps } from "./utils/map-editor/uploader";
import AreaAccessRights from "./utils/areaAccessRights";
import { dismissDuplicateUserConnectedModalIfShown } from "./utils/duplicateUserModal";

/**
 * Hides WA, as when the user goes to work in another app. The app first shows and focuses its window once the world
 * page has loaded, which can come after the login: shown or focused after the hide, WA would count as back. Wait for it.
 */
async function hideWa(app: ElectronApplication, page: Page): Promise<void> {
    const mainWindow = await app.browserWindow(page);
    await expect.poll(() => mainWindow.evaluate((window) => window.isVisible())).toBe(true);
    await expect.poll(() => page.evaluate(() => document.hasFocus())).toBe(true);
    await mainWindow.evaluate((window) => window.hide());
}

test("the mini window opens while WA is hidden and closes once the bubble ends", async ({ browser }) => {
    const url = publicTestMapUrl("tests/E2E/empty.json", "desktop_mini_window");
    await using app = await launchDesktopApp(url);
    const alice = await getWorldPage(app);
    await logIn(alice, "Alice");
    await Map.teleportToPosition(alice, 4 * 32, 4 * 32);

    await using bob = await getPage(browser, "Bob", url);
    await Map.teleportToPosition(bob, 4 * 32 + 16, 4 * 32);
    await expectWebRtcConnectionsCountToBe(alice, 1, 30_000);
    expect(await isMiniWindowShown(app)).toBe(false);

    // WA hidden. Not minimized: minimize() does nothing without a window manager, as under xvfb. Like a
    // minimized page, the world page then gets no animation frames (though it still says it is visible).
    await hideWa(app, alice);
    await expect.poll(() => isMiniWindowShown(app)).toBe(true);
    const gotFrame = alice.evaluate(
        () =>
            new Promise<boolean>((resolve) => {
                requestAnimationFrame(() => resolve(true));
                setTimeout(() => resolve(false), 1000);
            }),
    );
    expect(await gotFrame).toBe(false);

    // Bob leaves: the bubble ends while WA is still hidden.
    await Map.teleportToPosition(bob, 0, 0);
    await expect.poll(() => isMiniWindowShown(app)).toBe(false);
});

test("a mini window opened by hand stays once the bubble ends", async ({ browser }) => {
    const url = publicTestMapUrl("tests/E2E/empty.json", "desktop_mini_window");
    await using app = await launchDesktopApp(url);
    const alice = await getWorldPage(app);
    await logIn(alice, "Alice");
    await Map.teleportToPosition(alice, 4 * 32, 4 * 32);

    // Opened by hand, as from the profile menu.
    await alice.evaluate(() => window.WAD?.windows?.openMiniWindow());
    await expect.poll(() => isMiniWindowShown(app)).toBe(true);
    // Then the user goes to work in another app.
    await hideWa(app, alice);

    await using bob = await getPage(browser, "Bob", url);
    await Map.teleportToPosition(bob, 4 * 32 + 16, 4 * 32);
    await expectWebRtcConnectionsCountToBe(alice, 1, 30_000);

    await Map.teleportToPosition(bob, 0, 0);
    await expectWebRtcConnectionsCountToBe(alice, 0, 30_000);
    // Give a wrong close time to happen: leaving a bubble is reported within about 250 ms.
    await alice.waitForTimeout(2000);
    expect(await isMiniWindowShown(app)).toBe(true);
});

test("a visitor shown in the mini window does not end away mode; one click does", async ({ browser }) => {
    const url = publicTestMapUrl("tests/E2E/empty.json", "desktop_mini_window");
    await using app = await launchDesktopApp(url);
    const alice = await getWorldPage(app);
    await logIn(alice, "Alice");
    await Map.teleportToPosition(alice, 4 * 32, 4 * 32);
    // Alice goes to work in another app before anyone comes: away mode. Without a window manager (xvfb), hiding
    // the window does not take the focus from the page: blur it ourselves.
    await hideWa(app, alice);
    await alice.evaluate(() => window.dispatchEvent(new Event("blur")));

    await using bob = await getPage(browser, "Bob", url);
    await Map.teleportToPosition(bob, 4 * 32 + 16, 4 * 32);
    await expect.poll(() => isMiniWindowShown(app)).toBe(true);
    const miniWindow = await getMiniWindow(app);

    // Default away settings: the camera is held off, the microphone kept. Alice's own tile comes first.
    const ownTile = miniWindow.locator(".group\\/screenshare").first();
    const shutter = ownTile.getByTestId("away-paused-overlay");
    await expect(shutter).toBeVisible();
    // The header's buttons: the meeting layout shown below brings its own, hidden.
    const header = miniWindow.locator("header");
    const heldCamera = header.getByTestId("camera-button").getByTestId("status-dot");
    await expect(heldCamera).toBeVisible();
    await expect(header.getByTestId("microphone-button").getByTestId("status-dot")).toBeHidden();

    await miniWindow.getByTestId("away-paused-turn-on").click();
    await expect(shutter).toBeHidden();
    await expect(heldCamera).toBeHidden();
    // Her camera shows in her own tile, sized to it.
    await expect(ownTile.locator("video")).toBeVisible();
});

test("turning a device on from the mini window ends away mode", async ({ browser }) => {
    const url = publicTestMapUrl("tests/E2E/empty.json", "desktop_mini_window");
    await using app = await launchDesktopApp(url);
    const alice = await getWorldPage(app);
    await logIn(alice, "Alice");
    await Map.teleportToPosition(alice, 4 * 32, 4 * 32);
    // Alice turned her camera and microphone off herself, then went to work in another app: away mode.
    await Menu.turnOffCamera(alice);
    await Menu.turnOffMicrophone(alice);
    await hideWa(app, alice);
    await alice.evaluate(() => window.dispatchEvent(new Event("blur")));

    await using bob = await getPage(browser, "Bob", url);
    await Map.teleportToPosition(bob, 4 * 32 + 16, 4 * 32);
    await expect.poll(() => isMiniWindowShown(app)).toBe(true);
    const miniWindow = await getMiniWindow(app);
    const ownStatus = miniWindow.getByTestId("mini-window-status").locator(".dot");
    await expect(ownStatus).toHaveAttribute("data-status", "away");
    await expect(miniWindow.getByTestId("mini-window-status")).toHaveAttribute("title", "Away");
    // Nothing is paused: she turned both off herself.
    await expect(miniWindow.getByTestId("away-paused-overlay")).toBeHidden();

    // The header's buttons: the meeting layout shown below brings its own, hidden.
    const header = miniWindow.locator("header");
    await header.getByTestId("camera-button").click();
    await expect(header.getByTestId("camera-button")).not.toHaveClass(/bg-danger/);
    await expect(ownStatus).not.toHaveAttribute("data-status", "away");
    await expect(miniWindow.locator(".group\\/screenshare").first().locator("video")).toBeVisible();

    await header.getByTestId("microphone-button").click();
    await expect(header.getByTestId("microphone-button")).not.toHaveClass(/bg-danger/);
});

test("a camera turned on in a LiveKit meeting plays in the mini window while WA is hidden", async ({ browser }) => {
    test.setTimeout(180_000);
    const url = publicTestMapUrl("tests/E2E/empty.json", "desktop_mini_window_livekit");
    await using app = await launchDesktopApp(url);
    const alice = await getWorldPage(app);
    await logIn(alice, "Alice");
    await Map.teleportToPosition(alice, 4 * 32, 4 * 32);
    // Four users: the bubble goes to LiveKit (MAX_USERS_FOR_WEBRTC is 3 in dev and CI). Only Bob's camera, later.
    await using bob = await getPage(browser, "Bob", url);
    await using carol = await getPage(browser, "Carol", url);
    await using dave = await getPage(browser, "Dave", url);
    for (const page of [bob, carol, dave]) {
        await Menu.turnOffCamera(page);
        await Map.teleportToPosition(page, 4 * 32 + 16, 4 * 32);
    }
    await expectLivekitConnectionsCountToBe(alice, 3, 60_000);

    // The mini window, opened by hand: the meeting moves into it.
    await alice.evaluate(() => window.WAD?.windows?.openMiniWindow());
    await expect.poll(() => isMiniWindowShown(app)).toBe(true);

    // Then WA goes to the background. Hiding the window does not hide the page without a window manager (xvfb):
    // emulate it, as LiveKit pauses the videos of a hidden page.
    await (await app.browserWindow(alice)).evaluate((window) => window.hide());
    await alice.evaluate(() => {
        Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
        document.dispatchEvent(new Event("visibilitychange"));
    });

    // Bob turns his camera on while Alice only sees the mini window.
    await Menu.turnOnCamera(bob);
    const miniWindow = await getMiniWindow(app);
    const bobVideo = miniWindow.locator(".group\\/screenshare").filter({ hasText: "Bob" }).locator("video");
    await expect(bobVideo).toBeAttached({ timeout: 30_000 });
    const framesInOneSecond = () =>
        bobVideo.evaluate(async (video: HTMLVideoElement) => {
            const before = video.getVideoPlaybackQuality().totalVideoFrames;
            await new Promise((resolve) => {
                setTimeout(resolve, 1000);
            });
            return video.getVideoPlaybackQuality().totalVideoFrames - before;
        });
    await expect.poll(framesInOneSecond, { timeout: 30_000 }).toBeGreaterThan(5);
});

test("a message sent from the mini window does not freeze the map once the user is back on it", async ({ browser }) => {
    const url = publicTestMapUrl("tests/E2E/empty.json", "desktop_mini_window");
    await using app = await launchDesktopApp(url);
    const alice = await getWorldPage(app);
    await logIn(alice, "Alice");
    await Map.teleportToPosition(alice, 4 * 32, 4 * 32);
    await using bob = await getPage(browser, "Bob", url);
    await Map.teleportToPosition(bob, 4 * 32 + 16, 4 * 32);
    await expectWebRtcConnectionsCountToBe(alice, 1, 30_000);

    // Opened by hand, so it stays open when the user goes back to the map.
    await alice.evaluate(() => window.WAD?.windows?.openMiniWindow());
    await expect.poll(() => isMiniWindowShown(app)).toBe(true);
    const miniWindow = await getMiniWindow(app);
    await miniWindow.getByRole("button", { name: "Chat", exact: true }).click();
    await miniWindow.getByTestId("messageInput").click();
    await miniWindow.keyboard.type("hello from the mini window");
    await miniWindow.keyboard.press("Enter");

    // Back on the map, the mini window's input still has the focus of its own window: the arrows must move Alice.
    await (await app.browserWindow(alice)).evaluate((window) => window.focus());
    await alice.bringToFront();
    const y = () => evaluateScript(alice, async () => (await WA.player.getPosition()).y);
    const before = await y();
    await alice.keyboard.down("ArrowDown");
    await expect.poll(y).toBeGreaterThan(before + 32);
    await alice.keyboard.up("ArrowDown");
});

test("the hand is raised and lowered from the mini window's status menu", async ({ browser }) => {
    const url = publicTestMapUrl("tests/E2E/empty.json", "desktop_mini_window_hand");
    await using app = await launchDesktopApp(url);
    const alice = await getWorldPage(app);
    await logIn(alice, "Alice");
    await Map.teleportToPosition(alice, 4 * 32, 4 * 32);
    // The tip about the status menu, asked for in the Help menu: it waits for the mini window.
    await Menu.openMenu(alice);
    await alice.getByRole("button", { name: "All settings" }).click();
    await alice.getByRole("button", { name: "Help & tutorials" }).click();
    await alice.getByTestId("onboarding-help-group-conversation").locator("summary").click();
    await alice.getByTestId("onboarding-help-remind-wa.conversation.miniWindowStatus").click();
    await alice.locator("#closeMenu").click();

    await alice.evaluate(() => window.WAD?.windows?.openMiniWindow());
    await expect.poll(() => isMiniWindowShown(app)).toBe(true);
    const miniWindow = await getMiniWindow(app);
    const status = miniWindow.getByTestId("mini-window-status");
    const raiseHand = miniWindow.getByTestId("mini-window-status-raise-hand");
    const raisedBadge = miniWindow.getByTestId("mini-window-status-hand-raised");

    // It shows in the mini window, and ends when the menu opens.
    const tip = miniWindow.getByTestId("onboarding-popover");
    await expect(tip).toContainText("Do more from this window", { timeout: 30_000 });
    // Alone, there is nobody to raise a hand to.
    await status.click();
    await expect(tip).toBeHidden();
    await expect(miniWindow.getByRole("menuitemradio", { name: "Available" })).toBeVisible();
    await expect(raiseHand).toBeHidden();
    await status.click();

    await using bob = await getPage(browser, "Bob", url);
    await Map.teleportToPosition(bob, 4 * 32 + 16, 4 * 32);
    await expectWebRtcConnectionsCountToBe(alice, 1, 30_000);

    await status.click();
    await expect(raiseHand).toHaveText("Raise your hand");
    await raiseHand.click();
    // The badge says so once the menu is closed, and Bob sees the hand.
    await expect(raiseHand).toBeHidden();
    await expect(raisedBadge).toBeVisible();
    await expect(bob.getByTestId("raised-hand-badge").first()).toBeVisible({ timeout: 20_000 });

    await status.click();
    await expect(raiseHand).toContainText("Lower hand");
    await raiseHand.click();
    await expect(raisedBadge).toBeHidden();
    await expect(bob.getByTestId("raised-hand-badge").first()).toBeHidden({ timeout: 20_000 });
});

test("the mini window walks the user back to their desk, out of a meeting too @oidc", async ({ browser, request }) => {
    test.setTimeout(240_000);
    await resetWamMaps(request);
    const url = Map.url("empty");
    // An admin draws a desk anyone can claim, at tiles (1,2) to (7,7).
    await using admin = await getPage(browser, "Admin1", url);
    await Menu.openMapEditor(admin);
    await AreaAccessRights.openAreaEditorAndAddPersonalAreaWithDynamicClaim(admin);
    await Menu.closeMapEditor(admin);
    await Map.teleportToPosition(admin, 13 * 32, 1 * 32);

    // Only a signed-in user can claim a desk.
    await using app = await launchDesktopApp(url, browser);
    const alice = await getWorldPage(app);
    await logIn(alice, "Alice");
    await alice.getByRole("button", { name: "Login" }).click();
    const signIn = await app.waitForSystemBrowserPage();
    await signIn.fill("#Input_Username", "User1");
    await signIn.fill("#Input_Password", "pwd");
    await signIn.click('button:has-text("Login")');
    await expect(alice.getByRole("button", { name: "Login" })).toBeHidden({ timeout: 60_000 });
    // The guest Alice was is still connected for a moment.
    await dismissDuplicateUserConnectedModalIfShown(alice);
    await Map.teleportToPosition(alice, 4 * 32, 4 * 32);
    await alice.getByTestId("claimPersonalAreaButton").click();
    await Map.teleportToPosition(alice, 12 * 32, 12 * 32);

    await alice.evaluate(() => window.WAD?.windows?.openMiniWindow());
    await expect.poll(() => isMiniWindowShown(app)).toBe(true);
    const aliceWindow = await app.browserWindow(alice);
    // WA hidden: no animation frames (as in the first test), the walk has to go on all the same.
    await aliceWindow.evaluate((window) => window.hide());
    // A frame already asked for can still come right after the hide.
    await expect
        .poll(() =>
            alice.evaluate(
                () =>
                    new Promise<boolean>((resolve) => {
                        requestAnimationFrame(() => resolve(true));
                        setTimeout(() => resolve(false), 1000);
                    }),
            ),
        )
        .toBe(false);
    const miniWindow = await getMiniWindow(app);
    const deskButton = miniWindow.getByTestId("mini-window-my-desk");
    await expect(deskButton).toHaveText("My desk");
    await deskButton.click();
    await expect(deskButton).toHaveText("At your desk", { timeout: 30_000 });
    await expect(deskButton).toBeDisabled();

    // Away from the desk again, then in a meeting: the window shows the cameras, the way back is in the status menu.
    await aliceWindow.evaluate((window) => window.show());
    await Map.teleportToPosition(alice, 12 * 32, 12 * 32);
    await expect(deskButton).toHaveText("My desk");
    await aliceWindow.evaluate((window) => window.hide());
    await using bob = await getPage(browser, "Bob", url);
    await Map.teleportToPosition(bob, 12 * 32 + 16, 12 * 32);
    await expectWebRtcConnectionsCountToBe(alice, 1, 30_000);
    await miniWindow.getByTestId("mini-window-status").click();
    const menuDeskButton = miniWindow.getByTestId("mini-window-status-my-desk");
    await expect(menuDeskButton).toContainText("Leaves the meeting");
    // A signed-in user can record the bubble from the same menu.
    const recordButton = miniWindow.getByTestId("mini-window-status-recording");
    await expect(recordButton).toContainText("Start recording");
    await expect(recordButton).toBeEnabled();
    await menuDeskButton.click();
    await expectWebRtcConnectionsCountToBe(alice, 0, 30_000);
    await expect(menuDeskButton).toBeHidden();
    await expect(deskButton).toHaveText("At your desk", { timeout: 30_000 });

    // The app's shortcut works from the mini window too.
    await aliceWindow.evaluate((window) => window.show());
    await Map.teleportToPosition(alice, 4 * 32, 12 * 32);
    await expect(deskButton).toHaveText("My desk");
    await miniWindow.locator("body").press("ControlOrMeta+d");
    await expect(deskButton).toHaveText("At your desk", { timeout: 30_000 });
});
