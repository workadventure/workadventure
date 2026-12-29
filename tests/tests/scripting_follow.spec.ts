import { expect, test, webkit } from "@playwright/test";
import { evaluateScript } from "./utils/scripting";
import Map from "./utils/map";
import { publicTestMapUrl } from "./utils/urls";
import { getPage } from "./utils/auth";

test.describe("Scripting follow functions", () => {
    test("dismisses a pending invitation when the leader disconnects @nowebkit", async ({ browser }) => {
        test.skip(browser.browserType() === webkit, "WebRTC is unavailable on WebKit");
        const url = publicTestMapUrl("tests/E2E/empty.json", "pending_follow");
        await using alice = await getPage(browser, "Alice", url);
        await Map.teleportToPosition(alice, 32, 32);
        await using bob = await getPage(browser, "Bob", url);
        await Map.teleportToPosition(bob, 32, 32);

        await expect(alice.getByText("Bob", { exact: true }).first()).toBeVisible();
        await alice.keyboard.press("f");
        const invitation = bob.getByText("Do you want to follow Alice?", { exact: true });
        await expect(invitation).toBeVisible();
        await alice.close();
        await expect(invitation).toBeHidden();
        await expect(bob.getByTestId("microphone-button")).toBeVisible();
    });

    test("stops waiting when the last invitee leaves the bubble @nowebkit", async ({ browser }) => {
        test.skip(browser.browserType() === webkit, "WebRTC is unavailable on WebKit");
        const url = publicTestMapUrl("tests/E2E/empty.json", "invitee_leaves");
        await using alice = await getPage(browser, "Alice", url);
        await Map.teleportToPosition(alice, 32, 32);
        await using bob = await getPage(browser, "Bob", url);
        await Map.teleportToPosition(bob, 32, 32);

        await expect(alice.getByText("Bob", { exact: true }).first()).toBeVisible();
        await alice.keyboard.press("f");
        const waiting = alice.getByText("Waiting for followers confirmation");
        const invitation = bob.getByText("Do you want to follow Alice?", { exact: true });
        await expect(waiting).toBeVisible();
        await expect(invitation).toBeVisible();
        await Map.teleportToPosition(bob, 300, 300);
        await expect(invitation).toBeHidden();
        await expect(waiting).toBeHidden();
    });

    test("keeps the remaining follower after one of two players stops @nowebkit", async ({ browser }) => {
        test.skip(browser.browserType() === webkit, "WebRTC is unavailable on WebKit");
        const url = publicTestMapUrl("tests/E2E/empty.json", "two_followers");
        await using alice = await getPage(browser, "Alice", url);
        await Map.teleportToPosition(alice, 32, 32);
        await using bob = await getPage(browser, "Bob", url);
        await Map.teleportToPosition(bob, 32, 32);
        await using charlie = await getPage(browser, "Charlie", url);
        await Map.teleportToPosition(charlie, 32, 32);

        await expect(alice.getByText("Bob", { exact: true }).first()).toBeVisible();
        await expect(alice.getByText("Charlie", { exact: true }).first()).toBeVisible();
        await alice.keyboard.press("f");
        const waiting = alice.getByText("Waiting for followers confirmation");
        const invitation = charlie.getByText("Do you want to follow Alice?", { exact: true });
        await expect(invitation).toBeVisible();
        await bob.getByRole("button", { name: "No", exact: true }).click();
        await expect(waiting).toBeVisible();
        await alice.getByRole("button", { name: "Cancel", exact: true }).click();
        await expect(invitation).toBeHidden();
        await expect(waiting).toBeHidden();

        await alice.keyboard.press("f");
        await bob.getByRole("button", { name: "Yes", exact: true }).click();
        await expect(alice.getByText("Bob is following you")).toBeVisible();
        await charlie.getByRole("button", { name: "Yes", exact: true }).click();
        await expect(alice.getByText("Bob and Charlie are following you")).toBeVisible();
        await expect(alice.getByRole("button", { name: "Stop following" })).toBeVisible();
        await bob.getByRole("button", { name: "Stop following" }).click();
        await expect(alice.getByText("Charlie is following you")).toBeVisible();
        await expect(charlie.getByText("Following Alice", { exact: true })).toBeVisible();
    });

    test("can trigger follow from script @nowebkit", async ({ browser }, { project }) => {
        // It seems WebRTC fails to start on Webkit
        test.skip(browser.browserType() === webkit, "WebRTC fails to start on WebKit");
        await using page = await getPage(
            browser,
            "Alice",
            publicTestMapUrl("tests/E2E/empty.json", "scripting_follow"),
        );
        await Map.teleportToPosition(page, 32, 32);

        await using page2 = await getPage(browser, "Bob", publicTestMapUrl("tests/E2E/empty.json", "scripting_follow"));
        await Map.teleportToPosition(page2, 32, 32);

        await expect(page.getByText("Bob").first()).toBeVisible();

        const waitForFollowPromise = evaluateScript(page, async () => {
            return new Promise<void>((resolve) => {
                WA.player.proximityMeeting.onFollowed().subscribe(() => {
                    resolve();
                });
            });
        });

        await evaluateScript(page, async () => {
            await WA.player.proximityMeeting.followMe();
            await WA.player.moveTo(300, 300);
        });

        await waitForFollowPromise;

        await expect
            .poll(async () => {
                const position = await Map.getPosition(page2);
                return position.x;
            })
            .toBeGreaterThan(100);

        // Now, let's stop loading the users and move to the top right of the map
        await evaluateScript(page, async () => {
            await WA.player.proximityMeeting.stopLeading();
            await WA.player.moveTo(300, 32);
        });

        // Let's check that Bob is not following us anymore
        await expect
            .poll(async () => {
                const position = await Map.getPosition(page2);
                return position.y;
            })
            .toBeGreaterThan(100);

        // Let's move back Bob in the same position as Alice
        await Map.teleportToPosition(page2, 300, 32);

        // Alice triggers a follow request and bob cancels it
        await evaluateScript(page, async () => {
            await WA.player.proximityMeeting.followMe();
        });

        const waitForUnfollowPromise = evaluateScript(page, async () => {
            return new Promise<void>((resolve) => {
                WA.player.proximityMeeting.onUnfollowed().subscribe(() => {
                    resolve();
                });
            });
        });

        await page2.getByRole("button", { name: "Stop following" }).click();

        await waitForUnfollowPromise;
    });
});
