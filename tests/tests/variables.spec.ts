import { randomUUID } from "crypto";
import fs from "fs";
import type { APIRequestContext, Page } from "@playwright/test";
import { expect, test } from "@playwright/test";
import {
    composeContainerId,
    readStoredRoomVariable,
    rebootBack,
    rebootPlay,
    startRedis,
    startTraefik,
    stopRedis,
    stopTraefik,
} from "./utils/containers";
import { getPusherDump, getPusherRooms } from "./utils/debug";
import { maps_test_url, play_url, publicTestMapUrl } from "./utils/urls";
import { getPage } from "./utils/auth";
import { isMobileViewport } from "./utils/isMobile";
import { evaluateScript } from "./utils/scripting";

async function setVariable(page: Page, value: string) {
    await evaluateScript(
        page,
        async (value) => {
            // eslint-disable-next-line @typescript-eslint/ban-ts-comment
            // @ts-ignore
            await WA.onInit();
            // Await the write: "WA.state.textField = value" returns before the front has even received it, and
            // the test often navigates away right after, which silently drops the variable.
            // eslint-disable-next-line @typescript-eslint/ban-ts-comment
            // @ts-ignore
            await WA.state.saveVariable("textField", value);
        },
        value,
    );
}

async function readVariable(page: Page, name = "textField") {
    return evaluateScript(
        page,
        async (key) => {
            // eslint-disable-next-line @typescript-eslint/ban-ts-comment
            // @ts-ignore
            await WA.onInit();
            // eslint-disable-next-line @typescript-eslint/ban-ts-comment
            // @ts-ignore
            return WA.state[key];
        },
        name,
    );
}

async function expectVariableToBe(page: Page, value: string) {
    await expect.poll(() => readVariable(page), { timeout: 30_000 }).toBe(value);
}

async function expectStored(room: string, value: string) {
    await expect(() => {
        expect(readStoredRoomVariable(room, "textField")).toBe(JSON.stringify(value));
    }).toPass({ timeout: 60_000 });
}

async function expectRoom(request: APIRequestContext, room: string, present: boolean) {
    await expect(async () => {
        // The process can answer /ping before it has the template needed to reopen the room.
        const ready = await request.get(new URL("/ready", play_url).href, { timeout: 5_000 });
        expect(ready.ok()).toBe(true);
        const response = await getPusherRooms(request);
        expect(response.ok()).toBe(true);
        const rooms: Record<string, number> = await response.json();
        expect(room in rooms).toBe(present);
        expect((await getPusherDump()).includes(room)).toBe(present);
    }).toPass({ timeout: 60_000 });
}

test.setTimeout(360000);

test.describe("Variables @nomobile", () => {
    test.beforeEach(async ({ viewport }) => {
        test.skip(isMobileViewport(viewport), "Skip on mobile devices");
    });

    // Run against the isolated Compose stack. This test stops its reverse proxy and Redis.
    test("storage works @docker", async ({ browser, request }) => {
        // A fresh room isolates the default value without clearing other rooms in Redis.
        const url = publicTestMapUrl("tests/Variables/empty_with_variable.json", `variables-${randomUUID()}`);
        const room = new URL(url);
        room.search = "";
        room.hash = "";
        const roomId = room.href;
        expect(readStoredRoomVariable(roomId, "textField")).toBe("");
        await using page = await getPage(browser, "Alice", url + "&somerandomparam=1");
        const openRoom = async (expected: string) => {
            await page.goto(url);
            await expect(page.getByTestId("camera-button")).toBeVisible({ timeout: 50_000 });
            await expectVariableToBe(page, expected);
        };

        await expectRoom(request, roomId, true);
        await expectVariableToBe(page, "default value");
        await setVariable(page, "new value");
        await expectStored(roomId, "new value");
        await openRoom("new value");

        const reconnecting = page
            .getByTestId("websocket-reconnecting-toast")
            .or(page.getByTestId("reconnecting-error-screen"));
        stopTraefik();
        try {
            await expect(reconnecting).toBeVisible();
        } finally {
            startTraefik();
        }
        await expect(reconnecting).toBeHidden({ timeout: 50_000 });
        await expect(page.getByTestId("camera-button")).toBeVisible({ timeout: 50_000 });
        await expectVariableToBe(page, "new value");

        // A second client confirms the server processed the write during the outage.
        await using observer = await getPage(browser, "Bob", url);
        await expectVariableToBe(observer, "new value");
        const offlineValue = "value set while Redis stopped";
        stopRedis();
        try {
            await setVariable(page, offlineValue);
            await expectVariableToBe(observer, offlineValue);
        } finally {
            startRedis();
        }
        await expectStored(roomId, offlineValue);
        await Promise.all([page.goto(maps_test_url), observer.goto(maps_test_url)]);
        await expectRoom(request, roomId, false);
        await openRoom(offlineValue);

        // CI runs the back and pusher in play. Leave before each recreation so
        // the old transport cannot repopulate the room before the cold read.
        await page.goto(maps_test_url);
        const previousBack = composeContainerId("back");
        await rebootBack();
        expect(composeContainerId("back")).not.toBe(previousBack);
        await expectRoom(request, roomId, false);
        await openRoom(offlineValue);

        const afterBack = "value set after back restart";
        await setVariable(page, afterBack);
        await expectStored(roomId, afterBack);
        await openRoom(afterBack);
        await page.goto(maps_test_url);
        const previousPlay = composeContainerId("play");
        rebootPlay();
        expect(composeContainerId("play")).not.toBe(previousPlay);
        await expectRoom(request, roomId, false);
        await openRoom(afterBack);

        const afterPlay = "value set after pusher restart";
        await setVariable(page, afterPlay);
        await expectStored(roomId, afterPlay);
        await openRoom(afterPlay);
    });

    test("a new map variable reaches a client that joined before the map changed @local @nowebkit", async ({
        browser,
        request,
    }) => {
        const path = `tests/Variables/Cache/variables_${randomUUID()}.json`;
        const file = `../maps/${path}`;
        const url = publicTestMapUrl(path, "variables");
        const room = new URL(url);
        room.search = "";
        fs.copyFileSync("../maps/tests/Variables/Cache/variables_cache_1.json", file);
        try {
            await using alice = await getPage(browser, "Alice", url);
            expect(await readVariable(alice, "myvar")).toBeUndefined();
            fs.copyFileSync("../maps/tests/Variables/Cache/variables_cache_2.json", file);

            // Both servers throttle unknown-variable reloads for ten seconds after loading a map.
            await alice.waitForTimeout(10_000);
            await using bob = await getPage(browser, "Bob", url);
            await expect.poll(() => readVariable(alice, "myvar")).toEqual({ foo: "bar" });
            await expect.poll(() => readVariable(bob, "myvar")).toEqual({ foo: "bar" });
            await expect
                .poll(async () => {
                    const response = await getPusherRooms(request);
                    const rooms: Record<string, number> = await response.json();
                    return rooms[room.href];
                })
                .toBe(2);
        } finally {
            fs.rmSync(file, { force: true });
        }
    });
});
