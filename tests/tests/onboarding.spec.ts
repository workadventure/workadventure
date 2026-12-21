import { expect, test, type Page } from "@playwright/test";
import Map from "./utils/map";
import Menu from "./utils/menu";
import { getPage } from "./utils/auth";
import chatUtils from "./utils/chat";
import MapEditor from "./utils/mapeditor";
import AreaEditor from "./utils/map-editor/areaEditor";
import EntityEditor from "./utils/map-editor/entityEditor";
import { resetWamMaps } from "./utils/map-editor/uploader";
import { evaluateScript } from "./utils/scripting";
import { isMobile } from "./utils/isMobile";
import { map_storage_url, maps_test_url, publicTestMapUrl } from "./utils/urls";
import setFrontEnvVars from "./utils/setFrontEnvVars";

test.use({
    baseURL: map_storage_url,
});

const TOUR_ID = "wa.mapEditor.furniture";
const LOCK_TIP_ID = "wa.conversation.lockBubble";
const STATUS_TIP_ID = "wa.presence.status";
const SAY_TIP_ID = "wa.presence.sayThink";
const EMOTES_TIP_ID = "wa.presence.emotes";
const BACKGROUND_TIP_ID = "wa.conversation.background";
const INVITE_TIP_ID = "wa.conversation.invite";
const FOLLOW_TIP_ID = "wa.conversation.follow";
const ANNOTATE_TIP_ID = "wa.conversation.annotate";
const TALK_TO_TIP_ID = "wa.navigation.talkTo";
/** From day 8, it starts at load out of a bubble: a test of another tip from that day marks it over. */
const SHARE_LINK_TIP_ID = "wa.navigation.shareLink";
/** The tips of a conversation. A test of one marks the others over: they start on buttons that show up together. */
const CONVERSATION_TIPS = [
    LOCK_TIP_ID,
    "wa.conversation.screenShare",
    "wa.conversation.pictureInPicture",
    BACKGROUND_TIP_ID,
    INVITE_TIP_ID,
    FOLLOW_TIP_ID,
    ANNOTATE_TIP_ID,
    "wa.conversation.recording",
    "wa.conversation.raiseHand",
    "wa.conversation.resize",
];
const TUTORIAL_ID = "wa.tutorial";
const ANNOUNCEMENT_ID = "wa.announcement.v1.35";
/** The newest release notes: marked over, so that the tests of `ANNOUNCEMENT_ID` see it. */
const LATEST_ANNOUNCEMENT_ID = "wa.announcement.v1.36";
/** The draft of `maps/tests/e2e-onboarding.json`, the world's onboarding file set by `setWorldOnboarding()`. */
const WORLD_DRAFT_ID = "e2e-draft";
/**
 * The built-in items that start by themselves at load. A test marks over the ones it does not test: one still pending
 * would start first and set off the quiet period. A new built-in announcement goes in here.
 */
const AT_LOAD = [TUTORIAL_ID, LATEST_ANNOUNCEMENT_ID, ANNOUNCEMENT_ID];
/**
 * The tips of the admins the tests log in as: from day 2, the announcement tip starts at load, and those of Configure my
 * room start when the map editor opens. Marked over like `AT_LOAD`.
 */
const ADMIN_TIPS = ["announcement", "goLive", "megaphoneSetup", "recordingSettings"].map(
    (name) => `wa.worldAdmin.${name}`,
);
/**
 * Tips that start at a moment any test can bring about: back from another window (another page of the test takes the
 * focus), a map that plays a sound, or the 3rd page load on a computer (the desktop app). Marked over like `AT_LOAD`.
 */
const MOMENT_TIPS = ["awayMode", "notifications", "blockAmbient", "desktop"].map((name) => `wa.app.${name}`);

interface OnboardingState {
    firstVisit: string;
    optedOut?: true;
    items: Record<string, { status: string; at: string }>;
    used: string[];
    requested?: string[];
}

function localDateDaysAgo(days: number): string {
    const date = new Date(Date.now() - days * 86_400_000);
    const pad = (n: number) => String(n).padStart(2, "0");
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

async function readOnboardingState(page: Page): Promise<OnboardingState | undefined> {
    return evaluateScript(page, async () => {
        await WA.onInit();
        return WA.player.state.onboarding as OnboardingState | undefined;
    });
}

/** The `AT_LOAD`, `ADMIN_TIPS` and `MOMENT_TIPS` items but `except`, and the `others`, recorded as done. */
function overBut(except?: string, others: string[] = []): OnboardingState["items"] {
    const at = new Date().toISOString();
    const ids = [...[...AT_LOAD, ...ADMIN_TIPS, ...MOMENT_TIPS].filter((id) => id !== except), ...others];
    return Object.fromEntries(ids.map((id) => [id, { status: "done", at }]));
}

/**
 * Replaces the user's onboarding state and `tutorialDone`, and reloads so that the front reads them. They are persisted
 * player variables: the reload is retried until the server has both.
 */
async function reloadWithState(page: Page, state: OnboardingState, tutorialDone = true) {
    await expect(async () => {
        await evaluateScript(
            page,
            async ({ state, tutorialDone }) => {
                const options = { public: false, persist: true, scope: "world" } as const;
                await WA.player.state.saveVariable("onboarding", state, options);
                await WA.player.state.saveVariable("tutorialDone", tutorialDone, options);
            },
            { state, tutorialDone },
        );
        await page.reload();
        await Menu.waitForMapLoad(page);
        // Both: a reload can land between the two writes.
        const saved = await evaluateScript(page, async () => {
            await WA.onInit();
            const onboarding = WA.player.state.onboarding as OnboardingState | undefined;
            return { firstVisit: onboarding?.firstVisit, tutorialDone: WA.player.state.tutorialDone };
        });
        expect(saved).toEqual({ firstVisit: state.firstVisit, tutorialDone });
    }).toPass({ timeout: 60_000 });
}

/** CI turns the tutorial off for every spec (`ENABLE_TUTORIAL=false`): this turns it back on in the room's metadata. */
async function enableTutorial(page: Page) {
    await page.route(/\/map\?/, async (route) => {
        const response = await route.fetch();
        const json = (await response.json()) as { metadata?: Record<string, unknown> };
        await route.fulfill({ response, json: { ...json, metadata: { ...json.metadata, enableTutorial: true } } });
    });
}

/** Gives the world an onboarding file, in the room's details, as `ONBOARDING_URL` or the SaaS admin would. */
async function setWorldOnboarding(page: Page) {
    await page.route(/\/map\?/, async (route) => {
        const response = await route.fetch();
        const json = (await response.json()) as Record<string, unknown>;
        await route.fulfill({ response, json: { ...json, onboardingUrl: maps_test_url + "e2e-onboarding.json" } });
    });
}

/** The Help menu shows its items by group, each closed: opens one. */
async function openHelpGroup(page: Page, group: string) {
    await page.getByTestId(`onboarding-help-group-${group}`).locator("summary").click();
}

/**
 * Day 24, when the last of the conversation tips can start: only `tip` is still to come. The ones about the status,
 * emotes… wait for a free user. Then joins the bubble of the user standing at (5, 5).
 */
async function enterBubble(page: Page, tip: string) {
    await reloadWithState(page, {
        firstVisit: localDateDaysAgo(24),
        items: overBut(undefined, [
            TOUR_ID,
            STATUS_TIP_ID,
            SAY_TIP_ID,
            EMOTES_TIP_ID,
            "wa.presence.companion",
            SHARE_LINK_TIP_ID,
            ...CONVERSATION_TIPS.filter((id) => id !== tip),
        ]),
        used: [],
    });
    await Map.teleportToPosition(page, 5 * 32, 5 * 32);
}

/** Starts the user's onboarding over, as if their first visit to the world was `days` ago. */
async function reloadWithFirstVisit(page: Page, days: number) {
    await reloadWithState(page, { firstVisit: localDateDaysAgo(days), items: overBut(), used: [] });
}

test.describe("Onboarding @oidc @nomobile @nowebkit", () => {
    test.beforeEach(({ page, browserName }) => {
        test.skip(isMobile(page), "The map editor tour is for desktop");
        test.skip(browserName === "webkit", "WebKit has issues with camera/microphone");
    });

    test("The map editor tour leads an editor from the Tools menu to the entity list", async ({ browser, request }) => {
        // The tour runs on the editable "empty" map, which a fresh stack does not have yet.
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            // Tours start as soon as their target is on screen, instead of after the 30 s a user spends in the world.
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // On the first day, the tour waits.
        await reloadWithFirstVisit(page, 0);
        // eslint-disable-next-line playwright/no-wait-for-timeout
        await page.waitForTimeout(2000);
        await expect(popover).toBeHidden();

        await reloadWithFirstVisit(page, 1);
        await expect(popover).toContainText("Open the Tools menu");
        await expect(page.getByTestId("map-menu").locator("[data-onboarding-highlight]")).toBeVisible();

        await page.getByTestId("map-menu").click();
        await expect(popover).toContainText("Click Map editor");
        await expect(page.getByRole("button", { name: "Map editor" })).toHaveAttribute("data-onboarding-highlight");

        // Closing the menu takes the tour back to the button that opens it.
        await page.getByTestId("map-menu").click();
        await expect(popover).toContainText("Open the Tools menu");

        await page.getByTestId("map-menu").click();
        await page.getByRole("button", { name: "Map editor" }).click();
        await expect(popover).toContainText("Place furniture");
        await expect(popover).toContainText("drag it with the middle mouse button");
        await popover.getByTestId("onboarding-popover-next").click();
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[TOUR_ID]?.status).toBe("done");

        // The Help menu replays it, and Esc dismisses it.
        await Menu.closeMapEditor(page);
        await Menu.openMenu(page);
        await page.getByRole("button", { name: "All settings" }).click();
        await page.getByRole("button", { name: "Help & tutorials" }).click();
        await openHelpGroup(page, "mapEditor");
        await page.getByTestId(`onboarding-help-${TOUR_ID}`).click();
        await expect(popover).toContainText("Open the Tools menu");
        await page.keyboard.press("Escape");
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[TOUR_ID]?.status).toBe("dismissed");
    });

    test("The tutorial starts at load, and shows a fake bubble", async ({ browser, request }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: enableTutorial,
            keepOnboardingTips: true,
        });
        const modal = page.getByTestId("onboarding-modal");
        const popover = page.getByTestId("onboarding-popover");

        // A user who has not done the tutorial yet. The start delay stays the default 30 s.
        await reloadWithState(page, { firstVisit: localDateDaysAgo(2), items: overBut(TUTORIAL_ID), used: [] }, false);
        await expect(modal).toContainText("Welcome to", { timeout: 10_000 });
        await modal.getByTestId("onboarding-modal-next").click();

        await expect(page.getByRole("heading", { name: "Move around" })).toBeVisible();
        await Map.walkTo(page, "ArrowRight", 500);
        // A fake user walks up: the popover points at their video.
        await expect(popover).toContainText("Communication bubbles", { timeout: 20_000 });
        await expect(page.locator(".camera-box[data-onboarding-highlight]")).toBeVisible();
        await popover.getByTestId("onboarding-popover-next").click();

        await expect(modal).toContainText("You're all set");
        await modal.getByTestId("onboarding-modal-next").click();
        await expect(modal).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[TUTORIAL_ID]?.status).toBe("done");
        // Map scripts still read tutorialDone.
        await expect
            .poll(() =>
                evaluateScript(page, async () => {
                    await WA.onInit();
                    return WA.player.state.tutorialDone;
                }),
            )
            .toBe(true);
    });

    test("An announcement shows at load to an existing user", async ({ browser, request }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), { keepOnboardingTips: true });
        const modal = page.getByTestId("onboarding-modal");

        // The start delay stays the default 30 s: an announcement does not wait for it.
        await reloadWithState(page, { firstVisit: localDateDaysAgo(2), items: overBut(ANNOUNCEMENT_ID), used: [] });
        await expect(modal).toContainText("What's new in WorkAdventure 1.35", { timeout: 10_000 });
        // The video written in the Markdown plays by itself, muted.
        const video = modal.locator("video");
        await expect(video).toHaveJSProperty("muted", true);
        await expect(video).toHaveJSProperty("paused", false);

        // A `---` line in the Markdown starts a new page.
        const next = modal.getByTestId("onboarding-modal-next");
        await expect(modal).not.toContainText("A desktop app");
        await expect(modal.getByTestId("onboarding-modal-previous")).toBeHidden();
        await next.click();
        await expect(modal).toContainText("A desktop app");
        await modal.getByTestId("onboarding-modal-previous").click();
        await expect(modal).toContainText("Drag the map to look around");
        await next.click();
        await expect(next).toHaveText("Got it");

        // A link in the same tab would take the user out of the world.
        await expect(modal.getByRole("link", { name: "full release notes" })).toHaveAttribute("target", "_blank");
        // On a short window, the body scrolls and the button stays in view.
        await page.setViewportSize({ width: 1280, height: 480 });
        await expect(next).toBeInViewport({ ratio: 1 });
        await next.click();
        await expect(modal).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[ANNOUNCEMENT_ID]?.status).toBe("done");
    });

    test("The tip on the lock button shows in a bubble, from the day after the first visit", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // The map editor tour would start first, on the Tools menu, and the other tips of the bubble could.
        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(1),
            items: overBut(undefined, [
                TOUR_ID,
                "wa.conversation.screenShare",
                "wa.conversation.pictureInPicture",
                "wa.conversation.resize",
            ]),
            used: [],
        });
        await Map.teleportToPosition(page, 5 * 32, 5 * 32);
        // Out of a bubble, there is no lock button to point at.
        // eslint-disable-next-line playwright/no-wait-for-timeout
        await page.waitForTimeout(2000);
        await expect(popover).toBeHidden();

        await using bob = await getPage(browser, "Bob", Map.url("empty"));
        await Map.teleportToPosition(bob, 5 * 32, 5 * 32);
        await expect(popover).toContainText("Lock your conversation", { timeout: 30_000 });
        await expect(page.getByTestId("lock-button")).toHaveAttribute("data-onboarding-highlight");
        // Locking the bubble closes the tip as done, as its "Got it" button would.
        await page.getByTestId("lock-button").click();
        await expect(popover).toBeHidden();
        await Menu.expectButtonState(page, "lock-button", "forbidden");
        await expect.poll(async () => (await readOnboardingState(page))?.items[LOCK_TIP_ID]?.status).toBe("done");
    });

    test("The tip on the handle under the videos shows in a bubble, and ends when the user drags it", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // The lock tip comes first on the same day, in the same bubble.
        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(1),
            items: overBut(undefined, [TOUR_ID, LOCK_TIP_ID]),
            used: [],
        });
        await Map.teleportToPosition(page, 5 * 32, 5 * 32);
        await using bob = await getPage(browser, "Bob", Map.url("empty"));
        await Map.teleportToPosition(bob, 5 * 32, 5 * 32);

        await expect(popover).toContainText("Make the videos bigger", { timeout: 30_000 });
        const handle = page.getByTestId("resize-handle");
        await expect(handle).toHaveAttribute("data-onboarding-highlight");
        // Down, below the handle, which sits under a single row of videos.
        await handle.hover();
        await page.mouse.down();
        await page.mouse.move(640, 450, { steps: 5 });
        await page.mouse.up();
        await expect(popover).toBeHidden();
        await expect
            .poll(async () => (await readOnboardingState(page))?.items["wa.conversation.resize"]?.status)
            .toBe("done");
    });

    test("A tip of the Help menu that cannot start here starts in the next bubble, if the user asks for it", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), { keepOnboardingTips: true });
        const popover = page.getByTestId("onboarding-popover");

        // Over: the tip would never start by itself again.
        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(1),
            items: overBut(undefined, [
                TOUR_ID,
                LOCK_TIP_ID,
                "wa.conversation.screenShare",
                "wa.conversation.pictureInPicture",
                "wa.conversation.resize",
            ]),
            used: [],
        });
        await Map.teleportToPosition(page, 5 * 32, 5 * 32);

        // Out of a bubble, the Help menu lists it greyed out, with where its button shows up.
        await Menu.openMenu(page);
        await page.getByRole("button", { name: "All settings" }).click();
        await page.getByRole("button", { name: "Help & tutorials" }).click();
        await openHelpGroup(page, "conversation");
        await expect(page.getByTestId(`onboarding-help-${LOCK_TIP_ID}`)).toContainText("During a conversation");
        const remind = page.getByTestId(`onboarding-help-remind-${LOCK_TIP_ID}`);
        await expect(remind).toHaveAttribute("aria-pressed", "false");
        await remind.click();
        await expect(remind).toHaveAttribute("aria-pressed", "true");
        await expect.poll(async () => (await readOnboardingState(page))?.requested).toEqual([LOCK_TIP_ID]);
        await page.locator("#closeMenu").click();

        await using bob = await getPage(browser, "Bob", Map.url("empty"));
        await Map.teleportToPosition(bob, 5 * 32, 5 * 32);
        await expect(popover).toContainText("Lock your conversation", { timeout: 30_000 });
        await expect.poll(async () => (await readOnboardingState(page))?.requested).toBeUndefined();
    });

    test("The background tour goes through the camera settings, which its popover does not close", async ({
        browser,
        browserName,
        request,
    }) => {
        // Firefox in CI has no WebGL2: the device cannot run the effects, and the tip never starts.
        test.skip(browserName === "firefox", "No WebGL2 for the background effects");
        await resetWamMaps(request);
        await using bob = await getPage(browser, "Bob", Map.url("empty"));
        await Map.teleportToPosition(bob, 5 * 32, 5 * 32);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // The arrow below the camera, then a tab of the panel it opens.
        await enterBubble(page, BACKGROUND_TIP_ID);
        await expect(popover).toContainText("Click this arrow", { timeout: 70_000 });
        await page.getByTestId("media-settings-toggle-button").click();
        await expect(popover).toContainText("Click Camera background");
        await popover.locator("h3").click();
        await expect(page.getByTestId("background-settings-tab")).toHaveAttribute("data-onboarding-highlight");
        await page.getByTestId("background-settings-tab").click();
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[BACKGROUND_TIP_ID]?.status).toBe("done");
    });

    test("The annotation tip shows on the pencil of a shared screen's tile, before the user draws @nofirefox", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using bob = await getPage(browser, "Bob", Map.url("empty"));
        await Map.teleportToPosition(bob, 5 * 32, 5 * 32);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // The Help menu tells where its button shows up: on a screen share, not in any conversation.
        await reloadWithState(page, { firstVisit: localDateDaysAgo(24), items: overBut(), used: [] });
        await Menu.openMenu(page);
        await page.getByRole("button", { name: "All settings" }).click();
        await page.getByRole("button", { name: "Help & tutorials" }).click();
        await openHelpGroup(page, "conversation");
        await expect(page.getByTestId(`onboarding-help-${ANNOTATE_TIP_ID}`)).toContainText("During a screen share");
        await page.locator("#closeMenu").click();

        // The other tips of the bubble would start first.
        await enterBubble(page, ANNOTATE_TIP_ID);
        await page.getByTestId("screenShareButton").click();
        await Menu.expectButtonState(page, "screenShareButton", "active");
        await page.mouse.move(300, 300);

        // On the tile's pencil, shown without hovering the tile, before anything is drawn.
        const pencil = page.getByTestId("screenshare-annotate-button");
        await expect(popover).toContainText("Draw on the shared screen", { timeout: 70_000 });
        await expect(pencil).toHaveAttribute("data-onboarding-highlight");
        await expect
            .poll(() => pencil.evaluate((node) => getComputedStyle(node.parentElement as Element).opacity))
            .toBe("1");
        await pencil.click();
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[ANNOTATE_TIP_ID]?.status).toBe("done");
    });

    test("The tours of a conversation go through the panels they open, which their popover does not close", async ({
        browser,
        request,
    }) => {
        test.slow();
        await resetWamMaps(request);
        await using bob = await getPage(browser, "Bob", Map.url("empty"));
        await Map.teleportToPosition(bob, 5 * 32, 5 * 32);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // The invitation: the participants button, then an entry of its menu.
        await enterBubble(page, INVITE_TIP_ID);
        await expect(popover).toContainText("see who is in this conversation", { timeout: 70_000 });
        await page.getByTestId("participant-menu").click();
        await expect(popover).toContainText("Click Invite a user");
        await popover.locator("h3").click();
        await page.getByTestId("participant-invite-user").click();
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[INVITE_TIP_ID]?.status).toBe("done");

        // Following: the shortcut the tip tells does the same as its button.
        await enterBubble(page, FOLLOW_TIP_ID);
        await expect(popover).toContainText("or press F", { timeout: 70_000 });
        await page.keyboard.press("f");
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[FOLLOW_TIP_ID]?.status).toBe("done");
    });

    test("The tours of the Share panel and the user list go through the menus they open, which their popover does not close", async ({
        browser,
        request,
    }) => {
        test.slow();
        await resetWamMaps(request);
        await using bob = await getPage(browser, "Bob", Map.url("empty"));
        await Map.teleportToPosition(bob, 5 * 32, 5 * 32);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");
        /**
         * Day 8, when both can start. The tip about the status, due by then, is over, and so is the one about inviting
         * from the user list: it starts on a name of the list, which can show before the ⋯ that Talk To starts on.
         */
        const reloadFor = (tip: string) =>
            reloadWithState(page, {
                firstVisit: localDateDaysAgo(8),
                items: overBut(undefined, [
                    TOUR_ID,
                    STATUS_TIP_ID,
                    "wa.navigation.invite",
                    ...[SHARE_LINK_TIP_ID, TALK_TO_TIP_ID].filter((id) => id !== tip),
                ]),
                used: [],
            });

        // A link that brings people to you: Share, then a switch of the panel it opens.
        await reloadFor(SHARE_LINK_TIP_ID);
        await expect(popover).toContainText("to get a link to this map", { timeout: 70_000 });
        await page.getByRole("button", { name: "Share" }).click();
        await expect(popover).toContainText("Turn this on before you copy the link");
        await popover.locator("h3").click();
        await page.locator("label[for=walkto]").click();
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[SHARE_LINK_TIP_ID]?.status).toBe("done");
        await expect(page.locator("#input-share-link")).toHaveValue(/moveTo=/);

        // Walking up to someone: the ⋯ next to their name in the user list, then an entry of its menu.
        await reloadFor(TALK_TO_TIP_ID);
        await chatUtils.openUserList(page, false);
        await expect(popover).toContainText("next to someone's name", { timeout: 70_000 });
        const bobRow = page.locator(".user", { hasText: "Bob" });
        await bobRow.locator(".wa-dropdown button").click();
        await expect(popover).toContainText("Talk To walks you up to them");
        await popover.locator("h3").click();
        await bobRow.getByText("Talk To").click();
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[TALK_TO_TIP_ID]?.status).toBe("done");
    });

    test("The tour about starting a discussion goes through the menu of the room list, which its popover does not close", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // Day 9, when it can start. The tips due at load by then are over, and so is the one about an invitation: it
        // starts in the same list, if another test left one there.
        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(9),
            items: overBut(undefined, [TOUR_ID, STATUS_TIP_ID, SHARE_LINK_TIP_ID, "wa.chat.invitation"]),
            used: [],
        });
        await chatUtils.open(page, false);
        await expect(popover).toContainText("Click here to start a new discussion", { timeout: 70_000 });
        await page.getByTestId("openOptionToCreateRoomOrFolder").click();
        await expect(popover).toContainText("for a topic or a team");
        const createRoom = page.getByTestId("openCreateRoomModalButton");
        await expect(createRoom).toHaveAttribute("data-onboarding-highlight");
        await popover.locator("h3").click();
        await expect(createRoom).toBeVisible();

        await createRoom.click();
        await expect(popover).toBeHidden();
        await expect
            .poll(async () => (await readOnboardingState(page))?.items["wa.chat.createRoom"]?.status)
            .toBe("done");
    });

    test("The tip about links starts in the options of an area, as it does in those of an object", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // Day 2, when it can start. The furniture tour and the status tip, due by then, are over, and so is the tip
        // about clicking an object, which starts when the map editor opens on a map with objects.
        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(2),
            items: overBut(undefined, [TOUR_ID, STATUS_TIP_ID, "wa.mapEditor.selectObject"]),
            used: [],
        });
        await Menu.openMapEditor(page);
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, { x: 1 * 32, y: 2 * 32 }, { x: 3 * 32, y: 4 * 32 });
        await expect(popover).toContainText("open a website or a document", { timeout: 70_000 });
        const link = page.getByTestId("openWebsite").first();
        await expect(link).toHaveAttribute("data-onboarding-highlight");

        await link.click();
        await expect(popover).toBeHidden();
        await expect
            .poll(async () => (await readOnboardingState(page))?.items["wa.mapEditor.link"]?.status)
            .toBe("done");
    });

    test("The podium tour goes on in the area of the audience, and ends on the podium it listens to", async ({
        browser,
        request,
    }) => {
        test.slow();
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");
        /**
         * Day 12, when it can start. The tips due at load by then are over, and so are the other map editor tips:
         * an area's options start several. `pending` is the one tip left to start.
         */
        const mapEditorTips = ["selectObject", "upload", "areaTool", "link", "meetingRoom", "desk", "searchable"]
            .concat(["silent", "file", "start", "sound", "exit", "tooltip", "focusable", "podium", "rights"])
            .map((name) => `wa.mapEditor.${name}`);
        const reloadWith = (pending: string[]) =>
            reloadWithState(page, {
                firstVisit: localDateDaysAgo(12),
                items: overBut(undefined, [
                    TOUR_ID,
                    STATUS_TIP_ID,
                    EMOTES_TIP_ID,
                    SHARE_LINK_TIP_ID,
                    ...mapEditorTips.filter((id) => !pending.includes(id)),
                ]),
                used: [],
            });

        // The audience's area, drawn first while no tip is pending.
        await reloadWith([]);
        await Menu.openMapEditor(page);
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, { x: 1 * 32, y: 2 * 32 }, { x: 2 * 32, y: 3 * 32 });

        await reloadWith(["wa.mapEditor.podium"]);
        await Menu.openMapEditor(page);
        await MapEditor.openAreaEditor(page);
        await AreaEditor.drawArea(page, { x: 4 * 32, y: 2 * 32 }, { x: 5 * 32, y: 3 * 32 });
        await expect(popover).toContainText("make it a podium", { timeout: 70_000 });
        await page.getByTestId("speakerMegaphone").click();
        await expect(popover).toContainText("Give it a name");
        await page.locator("#tabLink").fill("stage");
        await page.locator("#tabLink").press("Enter");

        // Leaving the podium for the audience's area takes the tour along.
        await EntityEditor.moveAndClick(page, 1 * 32 + 16, 2 * 32 + 16);
        await expect(popover).toContainText("make this zone the audience");
        await page.getByTestId("listenerMegaphone").click();
        await expect(popover).toContainText("Pick the podium in this list");
        await expect(page.locator("#speakerZoneSelector")).toHaveAttribute("data-onboarding-highlight");
        await popover.getByRole("button", { name: "Got it" }).click();
        await expect(popover).toBeHidden();
        await expect
            .poll(async () => (await readOnboardingState(page))?.items["wa.mapEditor.podium"]?.status)
            .toBe("done");
    });

    test("The announcement tour goes from the Tools menu into the window it opens, which its popover does not close", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // Day 2, when it can start. The furniture tour and the status tip, due by then, are over.
        const tipId = "wa.worldAdmin.announcement";
        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(2),
            items: overBut(tipId, [TOUR_ID, STATUS_TIP_ID]),
            used: [],
        });
        await expect(popover).toContainText("Send an announcement", { timeout: 70_000 });
        await page.getByTestId("map-menu").click();
        await expect(popover).toContainText("Write to everyone at once");
        await page.getByTestId("send-announcement-button").click();

        const composer = page.getByTestId("announcement-composer");
        await expect(composer).toBeVisible();
        await expect(popover).toContainText("Choose who receives it");
        await composer.getByRole("radio", { name: "Whole world" }).click();
        await expect(popover).toContainText("pick a named area");
        await expect(page.getByTestId("announcement-place")).toBeVisible();
        await popover.getByRole("button", { name: "Got it" }).click();
        await expect(popover).toBeHidden();
        await expect(composer).toBeVisible();
        await expect.poll(async () => (await readOnboardingState(page))?.items[tipId]?.status).toBe("done");
    });

    test("The tip about the sound of a map shows on its volume, which opens when the sound starts", async ({
        browser,
    }) => {
        await using page = await getPage(browser, "Admin1", publicTestMapUrl("tests/E2E/audio.json", "onboarding"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        // Day 2, when it can start. The furniture tour and the status tip, due by then, are over.
        const tipId = "wa.app.blockAmbient";
        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(2),
            items: overBut(tipId, [TOUR_ID, STATUS_TIP_ID]),
            used: [],
        });
        // Into the area that plays a sound.
        await evaluateScript(page, async () => {
            await WA.onInit();
            await WA.player.teleport(240, 144);
        });
        await expect(popover).toContainText("This place plays music or sound", { timeout: 70_000 });
        await expect(page.getByRole("slider")).toBeVisible();
        await popover.getByRole("button", { name: "Got it" }).click();
        await expect(popover).toBeHidden();
        await expect(page.getByRole("slider")).toBeVisible();
        await expect.poll(async () => (await readOnboardingState(page))?.items[tipId]?.status).toBe("done");
    });

    test("The desktop app tip shows on a computer from the 3rd start, and comes back 30 days after", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const modal = page.getByTestId("onboarding-modal");
        const tipId = "wa.app.desktop";
        const reloadAfterStarts = async (starts: number, items: OnboardingState["items"]) => {
            // The reload is one more start.
            await page.evaluate((count) => localStorage.setItem("workadventure_starts", String(count)), starts - 1);
            await reloadWithState(page, { firstVisit: localDateDaysAgo(1), items, used: [] });
        };

        // Day 1, when it can start. The furniture tour, due by then, is over.
        await reloadAfterStarts(3, overBut(tipId, [TOUR_ID]));
        await expect(modal).toContainText("Get the desktop app", { timeout: 70_000 });
        await expect(modal.getByRole("link", { name: "Download the desktop app" })).toHaveAttribute(
            "href",
            "https://workadventu.re/download/",
        );
        await page.getByTestId("onboarding-modal-close").click();
        await expect(modal).toBeHidden();
        await expect
            .poll(async () => (await readOnboardingState(page))?.items[tipId])
            .toMatchObject({ status: "dismissed", times: 1 });

        // Closed 30 days ago: it comes back.
        const closedLongAgo = {
            status: "dismissed",
            at: new Date(Date.now() - 30 * 86_400_000).toISOString(),
            times: 1,
        };
        await reloadAfterStarts(10, { ...overBut(tipId, [TOUR_ID]), [tipId]: closedLongAgo });
        await expect(modal).toContainText("Get the desktop app", { timeout: 70_000 });
    });

    test("The status tour goes through the profile menu, which its popover does not close", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(2),
            items: overBut(undefined, [TOUR_ID]),
            used: [],
        });
        await expect(popover).toContainText("Open this menu to change your status");
        await expect(popover.getByTestId("onboarding-popover-next")).toBeHidden();
        await Menu.openMenu(page);
        await expect(popover).toContainText("Click Do not disturb");
        const doNotDisturb = page.locator(".status-button", { hasText: "Do not disturb" });
        await expect(doNotDisturb).toHaveAttribute("data-onboarding-highlight");
        await popover.locator("h3").click();
        await expect(doNotDisturb).toBeVisible();

        // Choosing another status does what the tour is about too.
        await Menu.clickOnStatus(page, "Back in a moment");
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[STATUS_TIP_ID]?.status).toBe("done");
        expect((await readOnboardingState(page))?.used).toContain("status.chosen");
        // The status outlives the test.
        await Menu.openMenu(page);
        await Menu.clickOnStatus(page, "Online");
    });

    test("The Say and Think tour goes through the emoji menu, by click or by key", async ({ browser, request }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");

        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(15),
            items: overBut(undefined, [TOUR_ID, STATUS_TIP_ID, EMOTES_TIP_ID, SHARE_LINK_TIP_ID]),
            used: [],
        });
        await expect(popover).toContainText("write a message above your Woka");
        await expect(popover.getByTestId("onboarding-popover-next")).toBeHidden();
        await page.getByTestId("emoji-btn").click();
        await expect(popover).toContainText("Say something without a microphone");
        await expect(popover.locator("kbd")).toHaveText(["Enter"]);
        await expect(page.getByTestId("say-bubble-button")).toHaveAttribute("data-onboarding-highlight");

        // The key reaches the game, not the button clicked last, and moves on as a click on Say does.
        await page.keyboard.press("Enter");
        await expect(page.getByTestId("say-popup")).toBeVisible();
        await expect(popover).toContainText("Leave a thought");
        await expect(popover.locator("kbd")).toHaveText(["Ctrl", "Enter"]);
        // Escape closes the Say window, not the tip.
        await page.keyboard.press("Escape");
        await expect(page.getByTestId("say-popup")).toBeHidden();
        await expect(page.getByTestId("think-bubble-button")).toHaveAttribute("data-onboarding-highlight");

        await page.getByTestId("think-bubble-button").click();
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[SAY_TIP_ID]?.status).toBe("done");
    });

    test("The emotes tour goes through the emoji menu", async ({ browser, request }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const popover = page.getByTestId("onboarding-popover");
        const next = popover.getByTestId("onboarding-popover-next");
        let emotesSent = 0;
        page.on("websocket", (socket) =>
            socket.on("framesent", ({ payload }) => {
                // The emote of key 3, which the protobuf message holds as plain UTF-8.
                emotesSent += Buffer.from(payload).includes("😂") ? 1 : 0;
            }),
        );

        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(10),
            items: overBut(undefined, [TOUR_ID, STATUS_TIP_ID, SHARE_LINK_TIP_ID]),
            used: [],
        });
        // The first step waits for the menu to open.
        await expect(popover).toContainText("see your emotes");
        await expect(next).toBeHidden();
        await page.getByTestId("emoji-btn").click();
        await expect(popover).toContainText("Pick an emote");
        const emotes = page.locator("button.emoji");
        await expect(emotes.first()).toHaveAttribute("data-onboarding-highlight");

        // The popover's own button does not close the menu it points into.
        await next.click();
        await expect(popover).toContainText("Click Edit");
        await expect(page.getByRole("button", { name: "Edit" })).toHaveAttribute("data-onboarding-highlight");

        // Closing the menu takes the tour back to the button that opens it.
        await page.getByTestId("emoji-btn").click();
        await expect(popover).toContainText("see your emotes");
        await page.getByTestId("emoji-btn").click();
        await expect(popover).toContainText("Pick an emote");
        // Any emote will do, not only the one the popover is on, and its key too.
        await page.keyboard.press("Digit3");
        await expect(popover).toContainText("Click Edit");
        await page.getByRole("button", { name: "Edit" }).click();
        await expect(popover).toBeHidden();
        await expect.poll(async () => (await readOnboardingState(page))?.items[EMOTES_TIP_ID]?.status).toBe("done");
        // Once: the open menu and the game both listen to the key.
        expect(emotesSent).toBe(1);
    });

    test("A draft of the world's onboarding file never starts, and only admins open it from the Help menu", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: setWorldOnboarding,
            keepOnboardingTips: true,
        });
        const modal = page.getByTestId("onboarding-modal");

        // An existing user, with nothing pending at load: a published announcement would start now.
        await reloadWithState(page, { firstVisit: localDateDaysAgo(2), items: overBut(), used: [] });
        // eslint-disable-next-line playwright/no-wait-for-timeout
        await page.waitForTimeout(2000);
        await expect(modal).toBeHidden();

        await Menu.openMenu(page);
        await page.getByRole("button", { name: "All settings" }).click();
        await page.getByRole("button", { name: "Help & tutorials" }).click();
        await openHelpGroup(page, "world");
        await page.getByTestId(`onboarding-help-${WORLD_DRAFT_ID}`).click();
        await expect(modal).toContainText("Only admins see drafts");
        await expect(modal).toContainText("This item comes from the world's onboarding file.");
        await modal.getByTestId("onboarding-modal-next").click();
        await expect(modal).toBeHidden();

        // Without the admin tag, the Help menu lists the built-in items only.
        await using bob = await getPage(browser, "Bob", Map.url("empty"), { pageCreatedHook: setWorldOnboarding });
        await Menu.openMenu(bob);
        await bob.getByRole("button", { name: "All settings" }).click();
        await bob.getByRole("button", { name: "Help & tutorials" }).click();
        await openHelpGroup(bob, "announcement");
        await expect(bob.getByTestId(`onboarding-help-${ANNOUNCEMENT_ID}`)).toBeVisible();
        // Not listed at all: a closed group would hide it too.
        await expect(bob.getByTestId(`onboarding-help-${WORLD_DRAFT_ID}`)).toHaveCount(0);
    });

    test("Stop showing tips stops the tips, not the announcements, until the Help menu turns them back on", async ({
        browser,
        request,
    }) => {
        await resetWamMaps(request);
        await using page = await getPage(browser, "Admin1", Map.url("empty"), {
            pageCreatedHook: (newPage) => setFrontEnvVars(newPage, { ONBOARDING_START_DELAY: 0 }),
            keepOnboardingTips: true,
        });
        const modal = page.getByTestId("onboarding-modal");
        const popover = page.getByTestId("onboarding-popover");

        // The user stopped the tips: the announcement still shows, without the link.
        await reloadWithState(page, {
            firstVisit: localDateDaysAgo(2),
            optedOut: true,
            items: overBut(ANNOUNCEMENT_ID, [TOUR_ID]),
            used: [],
        });
        await expect(modal).toContainText("What's new in WorkAdventure 1.35", { timeout: 10_000 });
        await expect(modal.getByTestId("onboarding-modal-opt-out")).toBeHidden();
        await page.keyboard.press("Escape");
        await expect(modal).toBeHidden();

        // The map editor tour is pending, its target on screen, but it does not start by itself.
        await reloadWithState(page, { firstVisit: localDateDaysAgo(2), optedOut: true, items: overBut(), used: [] });
        // eslint-disable-next-line playwright/no-wait-for-timeout
        await page.waitForTimeout(2000);
        await expect(popover).toBeHidden();

        await Menu.openMenu(page);
        await page.getByRole("button", { name: "All settings" }).click();
        await page.getByRole("button", { name: "Help & tutorials" }).click();
        await expect(page.locator("#onboarding-show-tips")).not.toBeChecked();
        await page.getByTestId("onboarding-show-tips").click();
        await expect(page.locator("#onboarding-show-tips")).toBeChecked();
        await expect.poll(async () => (await readOnboardingState(page))?.optedOut).toBeUndefined();
        await page.locator("#closeMenu").click();
        await expect(popover).toContainText("Open the Tools menu");
    });
});
