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
import { assertLogMessage, startRecordLogs } from "./utils/log";
import { maps_domain, maps_test_url, play_url, publicTestMapUrl } from "./utils/urls";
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

async function readVariable(page: Page) {
    return evaluateScript(page, async () => {
        // eslint-disable-next-line @typescript-eslint/ban-ts-comment
        // @ts-ignore
        await WA.onInit();
        // eslint-disable-next-line @typescript-eslint/ban-ts-comment
        // @ts-ignore
        return WA.state.textField;
    });
}

async function expectVariableToBe(page: Page, value: string) {
    await expect.poll(() => readVariable(page), { timeout: 30_000 }).toBe(value);
}

async function expectStored(room: string, value: string) {
    await expect(() => {
        expect(readStoredRoomVariable(room, "textField")).toBe(JSON.stringify(value));
    }).toPass({ timeout: 60_000 });
}

function dumpHasRoom(dump: unknown, room: string) {
    // Rust returns room records. The TypeScript pusher prints its object graph as text.
    if (Array.isArray(dump)) {
        return dump.some((entry) => entry.roomUrl === room);
    }
    if (typeof dump === "string") {
        return dump.includes(room);
    }
    throw new Error("Unexpected pusher dump format");
}

async function expectRoom(request: APIRequestContext, room: string, present: boolean) {
    await expect(async () => {
        const response = await getPusherRooms(request);
        expect(response.ok()).toBe(true);
        const rooms: Record<string, number> = await response.json();
        expect(room in rooms).toBe(present);
        expect(dumpHasRoom(await getPusherDump(), room)).toBe(present);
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
        await rebootPlay(request);
        expect(composeContainerId("play")).not.toBe(previousPlay);
        await expectRoom(request, roomId, false);
        await openRoom(afterBack);

        const afterPlay = "value set after pusher restart";
        await setVariable(page, afterPlay);
        await expectStored(roomId, afterPlay);
        await openRoom(afterPlay);
    });

    test("cache doesnt prevent setting a variable in case the map changes @local @nowebkit", async ({
        browser,
        request,
    }) => {
        // Let's start by visiting a map that DOES not have the variable.
        fs.copyFileSync(
            "../maps/tests/Variables/Cache/variables_cache_1.json",
            "../maps/tests/Variables/Cache/variables_tmp.json",
        );
        await using page = await getPage(
            browser,
            "Alice",
            publicTestMapUrl("tests/Variables/Cache/variables_tmp.json", "variables"),
        );

        // Let's REPLACE the map by a map that has a new variable
        // At this point, the back server contains a cache of the old map (with no variables)
        fs.copyFileSync(
            "../maps/tests/Variables/Cache/variables_cache_2.json",
            "../maps/tests/Variables/Cache/variables_tmp.json",
        );

        // We need to wait 10 seconds, because if the same map is queried twice in a 10 seconds time-spawn, the back will
        // consider this to be an error. See GameRoom::setVariable in back/src/Model/GameRoom.ts
        // eslint-disable-next-line playwright/no-wait-for-timeout
        await page.waitForTimeout(10000);

        await using page2 = await getPage(
            browser,
            "Bob",
            publicTestMapUrl("tests/Variables/Cache/variables_tmp.json", "variables"),
            { pageCreatedHook: (page2) => startRecordLogs(page2) },
        );

        // Let's check we successfully manage to save the variable value.
        await assertLogMessage(page2, "SUCCESS!");

        // Let's check the pusher getRooms endpoint returns 2 users on the map
        await expect
            .poll(async () => {
                const rooms = await getPusherRooms(request);
                const json = await rooms.json();
                const users =
                    json[`${play_url}/_/variables/${maps_domain}/tests/Variables/Cache/variables_tmp.json`] ?? 0;
                return users;
            })
            .toBe(2);
    });
});

/*function timeout(ms) {
  return new Promise(resolve => setTimeout(resolve, ms));
}*/
