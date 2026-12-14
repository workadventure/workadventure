import { execSync } from "node:child_process";
import type { CDPSession, ElectronApplication, Page } from "@playwright/test";
import { expect, test } from "@playwright/test";
import { publicTestMapUrl } from "./utils/urls";
import { getPage, logIn } from "./utils/auth";
import Map from "./utils/map";
import Menu from "./utils/menu";
import { expectWebRtcConnectionsCountToBe } from "./utils/webRtc";
import { getMiniWindow, getWorldPage, isMiniWindowShown, launchDesktopApp } from "./utils/desktop";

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

// DIAGNOSTIC ONLY (not for merge): find where the page hangs on the blur dispatch of the last test.
async function timeBoxed<T>(label: string, promise: Promise<T>, ms: number): Promise<T | "TIMEOUT"> {
    const start = Date.now();
    const result = await Promise.race([
        promise,
        new Promise<"TIMEOUT">((resolve) => {
            setTimeout(() => resolve("TIMEOUT"), ms);
        }),
    ]);
    console.log(`[diag] ${label}: ${result === "TIMEOUT" ? "TIMEOUT" : "ok"} after ${Date.now() - start} ms`);
    return result;
}

interface PausedEvent {
    reason: string;
    callFrames: {
        functionName: string;
        url: string;
        location: { scriptId: string; lineNumber: number; columnNumber?: number };
    }[];
}

async function dumpRendererState(app: ElectronApplication, page: Page, cdp: CDPSession | undefined): Promise<void> {
    const contents = await timeBoxed(
        "main process webContents",
        app.evaluate(({ webContents }) =>
            webContents.getAllWebContents().map((contents) => ({
                id: contents.id,
                type: contents.getType(),
                url: contents.getURL(),
                pid: contents.getOSProcessId(),
                crashed: contents.isCrashed(),
                throttled: contents.getBackgroundThrottling(),
                frameRate: contents.getFrameRate(),
            })),
        ),
        5_000,
    );
    console.log(`[diag] webContents ${JSON.stringify(contents)}`);
    const world = contents === "TIMEOUT" ? undefined : contents.find((entry) => entry.url === page.url());
    if (world) {
        const pid = String(world.pid);
        const shell = (command: string) => {
            try {
                return execSync(command, { encoding: "utf8", timeout: 120_000, maxBuffer: 64 * 1024 * 1024 });
            } catch (error) {
                return `failed: ${String(error)}`;
            }
        };
        console.log(
            `[diag] threads of ${pid}:\n${shell(`for t in /proc/${pid}/task/*; do echo "$(cat $t/comm) $(sudo cat $t/wchan) $(cut -d' ' -f3 $t/stat)"; done`)}`,
        );
        console.log(
            `[diag] maps of ${pid}:\n${shell(`grep -E 'r-xp' /proc/${pid}/maps | grep -v -E '\\.(pak|dat)$'`)}`,
        );
        console.log(
            `[diag] gdb of ${pid}:\n${shell(`sudo gdb -p ${pid} -batch -ex "set pagination off" -ex "info threads" -ex "thread apply all bt 40" 2>&1`)}`,
        );
    }
    console.log(`[diag] debugger attached before the hang: ${String(cdp !== undefined)}`);
    if (!cdp) {
        return;
    }
    const paused = new Promise<PausedEvent>((resolve) => {
        cdp.once("Debugger.paused", (event) => resolve(event as PausedEvent));
    });
    cdp.send("Debugger.pause").catch((error: unknown) => console.log("[diag] pause failed", error));
    const event = await timeBoxed("Debugger.paused", paused, 10_000);
    if (event === "TIMEOUT") {
        return;
    }
    console.log(`[diag] reason ${event.reason}`);
    for (const frame of event.callFrames.slice(0, 25)) {
        const { lineNumber, columnNumber = 0, scriptId } = frame.location;
        const source = await timeBoxed("getScriptSource", cdp.send("Debugger.getScriptSource", { scriptId }), 5_000);
        const line = source === "TIMEOUT" ? "" : (source.scriptSource.split("\n")[lineNumber] ?? "");
        const snippet = line.slice(Math.max(0, columnNumber - 200), columnNumber + 200);
        console.log(
            `[diag] frame ${frame.functionName || "(anonymous)"} ${frame.url}:${lineNumber}:${columnNumber} :: ${snippet}`,
        );
    }
}

for (const attempt of [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]) {
    test(`turning a device on from the mini window ends away mode (diag ${attempt})`, async ({ browser }) => {
        const url = publicTestMapUrl("tests/E2E/empty.json", "desktop_mini_window");
        await using app = await launchDesktopApp(url);
        const alice = await getWorldPage(app);
        await logIn(alice, "Alice");
        // Enabled before the hang: once the page stops answering, Debugger.enable never returns.
        // Odd attempts only: an attached debugger might change what happens.
        const cdp = attempt % 2 === 1 ? await alice.context().newCDPSession(alice) : undefined;
        if (cdp) {
            await timeBoxed("Debugger.enable", cdp.send("Debugger.enable"), 5_000);
        }
        await Map.teleportToPosition(alice, 4 * 32, 4 * 32);
        // Alice turned her camera and microphone off herself, then went to work in another app: away mode.
        await Menu.turnOffCamera(alice);
        await Menu.turnOffMicrophone(alice);
        await hideWa(app, alice);
        const ping = await timeBoxed(
            "evaluate 1 after hide",
            alice.evaluate(() => 1),
            5_000,
        );
        if (ping === "TIMEOUT") {
            await dumpRendererState(app, alice, cdp);
            throw new Error("[diag] the page stopped answering after the hide");
        }
        const blurred = await timeBoxed(
            "blur dispatch",
            alice.evaluate(() => window.dispatchEvent(new Event("blur"))),
            10_000,
        );
        if (blurred === "TIMEOUT") {
            await dumpRendererState(app, alice, cdp);
            throw new Error("[diag] blur dispatch hung");
        }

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
}
