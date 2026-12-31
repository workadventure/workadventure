import { test, expect } from "@playwright/test";
import { getPage } from "./utils/auth";
import { publicTestMapUrl } from "./utils/urls";
import { isMobile } from "./utils/isMobile";
import Map from "./utils/map";
import menu from "./utils/menu";

test.describe("Say bubbles @nomobile @nowebkit", () => {
    test.beforeEach(
        "Ignore tests on mobilechromium because map editor not available for mobile devices",
        ({ page }) => {
            // Map Editor not available on mobile
            test.skip(isMobile(page), "Map editor is not available on mobile");
        },
    );

    test("should display a speech bubble and be received by other users", async ({ browser }) => {
        // Create two browser contexts for Alice and Bob
        await using alicePage = await getPage(
            browser,
            "Alice",
            publicTestMapUrl("tests/E2E/empty.json", "say_bubbles"),
        );

        await using bobPage = await getPage(browser, "Bob", publicTestMapUrl("tests/E2E/empty.json", "say_bubbles"));

        // Wait for both users to be connected
        await expect(alicePage.getByText("Bob", { exact: true }).first()).toBeVisible({ timeout: 20_000 });
        await Map.teleportToPosition(alicePage, 15 * 12, 15 * 12);

        // Alice sends a message
        await alicePage.keyboard.press("Enter");
        await alicePage.keyboard.type("Hello Bob, this is a test message!");
        await alicePage.keyboard.press("Enter");

        // Verify the speech bubble is visible and contains the correct text for both users
        await expect(alicePage.locator(".say-bubble")).toBeAttached();
        await expect(alicePage.locator(".say-bubble")).toHaveText("Hello Bob, this is a test message!");

        await expect(bobPage.locator(".say-bubble")).toBeAttached();
        await expect(bobPage.locator(".say-bubble")).toHaveText("Hello Bob, this is a test message!");

        // Close both pages
    });

    test("should display a thinking bubble and be received by other users", async ({ browser }) => {
        // Create two browser contexts for Alice and Bob
        await using alicePage = await getPage(
            browser,
            "Alice",
            publicTestMapUrl("tests/E2E/empty.json", "say_bubbles"),
        );
        //await Map.teleportToPosition(alicePage, 0, 0);
        await using bobPage = await getPage(browser, "Bob", publicTestMapUrl("tests/E2E/empty.json", "say_bubbles"));

        // Wait for both users to be connected
        await expect(alicePage.getByText("Bob", { exact: true }).first()).toBeVisible({ timeout: 20_000 });
        await Map.teleportToPosition(alicePage, 15 * 12, 15 * 12);

        // Alice sends a thinking message
        await alicePage.keyboard.down("Control");
        await alicePage.keyboard.press("Enter");
        await alicePage.keyboard.up("Control");
        await alicePage.keyboard.type("This is a thinking message for Bob!");
        await alicePage.keyboard.press("Enter");

        // Verify the thinking bubble is visible and contains the correct text for both users
        await expect(alicePage.locator(".thinking-cloud")).toBeAttached();
        await expect(alicePage.locator(".thinking-cloud")).toHaveText("This is a thinking message for Bob!");

        await expect(bobPage.locator(".thinking-cloud")).toBeAttached();
        await expect(bobPage.locator(".thinking-cloud")).toHaveText("This is a thinking message for Bob!");

        // Close both pages
    });

    test("walking does not erase speech that replaced a thought", async ({ browser }) => {
        const url = publicTestMapUrl("tests/E2E/empty.json", "replace_thought");
        await using alice = await getPage(browser, "Alice", url);
        await using bob = await getPage(browser, "Bob", url);
        await Map.teleportToPosition(alice, 160, 160);
        await Map.teleportToPosition(bob, 160, 160);
        await expect(alice.getByText("Bob", { exact: true }).first()).toBeVisible();

        await alice.keyboard.press("Control+Enter");
        await alice.keyboard.type("Thinking");
        await alice.keyboard.press("Enter");
        await expect(bob.locator(".thinking-cloud")).toHaveText("Thinking");

        await menu.openEmoji(alice);
        await menu.clickOnSayBubble(alice);
        await alice.keyboard.type("Still speaking");
        await alice.keyboard.press("Enter");
        await expect(bob.locator(".say-bubble")).toHaveText("Still speaking");
        await Map.walkToPosition(alice, 224, 160);
        for (const page of [alice, bob]) {
            await expect(page.locator(".thinking-cloud")).toHaveCount(0);
            await expect(page.locator(".say-bubble")).toHaveText("Still speaking");
        }
        await expect(alice.locator(".say-bubble")).toHaveCount(0);
        await expect(bob.locator(".say-bubble")).toHaveCount(0);
    });

    test("should display a Say and Think bubble via action menu", async ({ browser }) => {
        // Create two browser contexts for Alice and Bob
        await using alicePage = await getPage(
            browser,
            "Alice",
            publicTestMapUrl("tests/E2E/empty.json", "say_bubbles"),
        );

        // Click on the emoji button to open the action menu
        await menu.openEmoji(alicePage);
        // Open say popup
        await menu.clickOnSayBubble(alicePage);
        // Close the Say popup
        await menu.closeSayPopup(alicePage);
        // Open think popup
        await menu.clickOnThinkBubble(alicePage);
    });
});
