// Shared helpers for the documentation screenshot scripts (*.shots.mts, next to their images in docs/).
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, extname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, expect, test } from "@playwright/test";
import type { APIRequestContext, Browser, Locator, Page } from "@playwright/test";
import AdmZip from "adm-zip";
import { closeOnboardingWhenShown } from "../tests/utils/auth";
import Menu from "../tests/utils/menu";
import { map_storage_url, play_url } from "../tests/utils/urls";

const STARTER_MAP_DIR = fileURLToPath(new URL("../../maps/starter/", import.meta.url));

export type Clip = { x: number; y: number; width: number; height: number };

// Top of the screen (action bar + video tiles).
export const TOP: Clip = { x: 0, y: 0, width: 1280, height: 330 };

// The starter map as a zip, without its script, whose pop-ups would hide the page.
function starterMap(): Buffer {
    const map = JSON.parse(readFileSync(join(STARTER_MAP_DIR, "map.json"), "utf8")) as {
        properties: { name: string }[];
        tilesets: { image: string }[];
    };
    const zip = new AdmZip();
    map.properties = map.properties.filter(({ name }) => name !== "script");
    for (const tileset of map.tilesets) {
        zip.addLocalFile(join(STARTER_MAP_DIR, tileset.image));
        tileset.image = basename(tileset.image);
    }
    zip.addFile("starter.tmj", Buffer.from(JSON.stringify(map)));
    return zip.toBuffer();
}

// Fresh map on every run, so settings start from scratch. Use a docs-<topic>/ path of your own:
// never another session's map or an E2E map.
export async function putMap(request: APIRequestContext, wam: string) {
    // Without a directory, map-storage would delete all the other maps
    const upload = await request.post(new URL("upload", map_storage_url).toString(), {
        multipart: {
            directory: dirname(wam),
            file: { name: "map.zip", mimeType: "application/zip", buffer: starterMap() },
        },
    });
    await expect(upload).toBeOK();
    const response = await request.put(new URL(wam, map_storage_url).toString(), {
        multipart: {
            file: {
                name: basename(wam),
                mimeType: "application/json",
                buffer: Buffer.from(
                    JSON.stringify({
                        version: "1.0.0",
                        mapUrl: "./starter.tmj",
                        areas: [],
                        entities: {},
                        entityCollections: [
                            {
                                url: "http://play.workadventure.localhost/collections/FurnitureCollection.json",
                                type: "file",
                            },
                            {
                                url: "http://play.workadventure.localhost/collections/OfficeCollection.json",
                                type: "file",
                            },
                        ],
                    }),
                ),
            },
        },
    });
    await expect(response).toBeOK();
}

export async function newPage(browser: Browser): Promise<Page> {
    const context = await browser.newContext({
        permissions: ["microphone", "camera"],
        locale: "en-US",
        viewport: { width: 1280, height: 1080 },
        deviceScaleFactor: 2,
    });
    const page = await context.newPage();
    await closeOnboardingWhenShown(page);
    return page;
}

// Participant whose camera shows an image or a clip (never Chromium's green pattern).
// The Chromium flag applies to the whole browser: one browser per person. Close with page.context().browser()?.close().
export async function newCameraPage(cameraName: string): Promise<Page> {
    const browser = await chromium.launch({
        executablePath: process.env.CHROME_PATH,
        args: [
            "--use-fake-ui-for-media-stream",
            "--use-fake-device-for-media-stream",
            `--use-file-for-fake-video-capture=${camera(cameraName)}`,
        ],
    });
    return newPage(browser);
}

// Converts $WA_DOC_CAMERAS/<name> (a .png still or a .mp4 clip) to the .y4m Chromium needs (.mjpeg is ignored), once.
function camera(name: string): string {
    const dir = process.env.WA_DOC_CAMERAS;
    if (!dir) throw new Error("Set WA_DOC_CAMERAS to the folder holding the camera images");
    const y4m = join(tmpdir(), `wa-doc-${name}.y4m`);
    if (!existsSync(y4m)) {
        // A still needs a single frame: Chromium loops the file.
        const still = extname(name) === ".png" ? ["-frames:v", "1", "-vf", "scale=1280:720"] : [];
        execFileSync("ffmpeg", [
            "-y",
            "-loglevel",
            "error",
            "-i",
            join(dir, name),
            ...still,
            "-pix_fmt",
            "yuv420p",
            y4m,
        ]);
    }
    return y4m;
}

// Enters without an account. For an account, call one of the helpers of ../tests/utils/oidc.ts next: the user of
// oidcAdminTagLogin() can edit maps.
export async function enter(page: Page, wam: string, name: string) {
    await page.goto(new URL(`/~/${wam}`, play_url).toString());
    await page.getByTestId("loginSceneNameInput").fill(name);
    await page.getByTestId("loginSceneNameInput").press("Enter");
    await page.locator("button.selectCharacterSceneFormSubmit").click();
    await expect(page.locator("h2", { hasText: "Turn on your camera and microphone" })).toBeVisible();
    await page.locator("text=Save").click();
    await expect(page.getByTestId("microphone-button")).toBeVisible({ timeout: 120_000 });
    // No green fake camera in the docs. With newCameraPage(), turn it on afterwards.
    await Menu.turnOffCamera(page);
}

// Numbered red badge, same style as the older doc screenshots.
export async function badgeAt(page: Page, x: number, y: number, n: number) {
    await page.evaluate(
        ({ x, y, n }) => {
            const d = document.createElement("div");
            d.className = "docs-badge";
            d.textContent = String(n);
            d.style.cssText = `position:fixed;left:${x - 18}px;top:${y - 18}px;width:36px;height:36px;z-index:2147483647;
                background:#fff;color:#e5352b;border:3px solid #e5352b;border-radius:9px;display:flex;
                align-items:center;justify-content:center;font:700 20px/1 Roboto,Arial,sans-serif;
                box-shadow:0 2px 6px rgba(0,0,0,.35);pointer-events:none;`;
            document.body.appendChild(d);
        },
        { x, y, n },
    );
}

// Top-left corner of the target, or centred below it (below = true, for an action bar button).
export async function badge(page: Page, target: Locator, n: number, below = false) {
    const box = await target.boundingBox();
    if (!box) throw new Error(`no box for badge ${n}`);
    await badgeAt(page, below ? box.x + box.width / 2 : box.x, below ? box.y + box.height + 4 : box.y, n);
}

// Red frame around the button to click. Drawn inside the button, so that its container does not cut it.
export async function frame(target: Locator, shown = true) {
    await target.evaluate((element: HTMLElement, shown) => {
        element.style.boxShadow = shown ? "inset 0 0 0 3px #e5352b" : "";
    }, shown);
}

// The panels are translucent: a close-up of one is only readable without the map behind it.
export async function showMap(page: Page, shown: boolean) {
    await page.evaluate((shown) => {
        document.querySelectorAll<HTMLElement>("#game canvas").forEach((canvas) => {
            canvas.style.visibility = shown ? "" : "hidden";
        });
    }, shown);
}

// Writes the image next to the script that calls it. Give the whole file name, in plain text: a search for the name of
// an image must find its script.
export async function shot(page: Page, fileName: string, clip?: Clip) {
    await page.mouse.move(1, 1); // No tooltip nor hover style
    await page.waitForTimeout(700);
    await page.screenshot({ path: join(dirname(test.info().file), fileName), clip });
    await page.evaluate(() => document.querySelectorAll(".docs-badge").forEach((e) => e.remove()));
}

// The smallest rectangle that holds every element of the target.
export async function clipOf(target: Locator, margin = 0): Promise<Clip> {
    const boxes = (await Promise.all((await target.all()).map((element) => element.boundingBox()))).filter(
        (box) => box !== null,
    );
    if (boxes.length === 0) throw new Error("no box for clip");
    const x = Math.min(...boxes.map((box) => box.x)) - margin;
    const y = Math.min(...boxes.map((box) => box.y)) - margin;
    return {
        x,
        y,
        width: Math.max(...boxes.map((box) => box.x + box.width)) + margin - x,
        height: Math.max(...boxes.map((box) => box.y + box.height)) + margin - y,
    };
}

// Fallback when the play container cannot be recreated with DEBUG_MODE=false: hides the magenta boxes
// (Phaser physics debug) in this browser only. The game is not exposed on window; we import the app's
// GameManager module by its exact URL (with ?t=…), otherwise we get another instance.
// Call it once inside the map. Verified on 2026-10-02.
export async function hidePhysicsDebug(page: Page) {
    const result = await page.evaluate(async () => {
        const url = performance
            .getEntriesByType("resource")
            .map((e) => e.name)
            .find((n) => n.includes("/Phaser/Game/GameManager.ts"));
        if (!url) return "GameManager module not found";
        const { gameManager } = await import(/* @vite-ignore */ url);
        const world = gameManager.getCurrentGameScene().physics.world;
        world.drawDebug = false;
        world.debugGraphic?.clear();
        world.debugGraphic?.setVisible(false);
        return "hidden";
    });
    if (result !== "hidden") throw new Error(result);
}

// "No sound detected" can show up a few seconds after the microphone is turned on: close it in a loop.
export async function dismissToasts(...pages: Page[]) {
    for (let i = 0; i < 6; i++) {
        for (const page of pages) {
            const ignore = page.getByRole("button", { name: "Ignore" });
            if (await ignore.isVisible()) await ignore.click();
        }
        await pages[0].waitForTimeout(500);
    }
}

// The fake camera is named after the full .y4m path and the microphone "Fake Default Audio Input":
// rename the device selector options before the screenshot.
export async function renameFakeDevices(page: Page) {
    await page.evaluate(() => {
        document.querySelectorAll("select option").forEach((o) => {
            if (o.textContent?.includes(".y4m")) o.textContent = "HD Webcam";
            if (o.textContent?.includes("Fake Default Audio Input")) o.textContent = "Default microphone";
        });
    });
}
