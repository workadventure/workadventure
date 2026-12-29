import { expect, test } from "@playwright/test";
import Map from "./utils/map";
import { publicTestMapUrl } from "./utils/urls";
import { getPage } from "./utils/auth";
import { isMobile } from "./utils/isMobile";
import {
    expectWebRtcConnectionsCountToBe,
    expectLivekitConnectionsCountToBe,
    triggerWebRtcRetryAndVerifyReconnection,
    triggerWebRtcUnilateralDestroyRetryAndVerifyReconnection,
    watchLivekitSignaling,
    expectLivekitRoomsCountToBe,
} from "./utils/webRtc";

test.describe("WebRTC/LiveKit Reconnection @nomobile @nowebkit", () => {
    test.beforeEach("Skip on mobile and webkit", ({ browserName, page, browser }) => {
        if (browserName === "webkit" || isMobile(page) || browser.browserType().name() === "firefox") {
            test.skip();
            return;
        }
    });

    test("Should reconnect WebRTC peer after multiple forced failures with verified disconnections", async ({
        browser,
    }) => {
        // Given: 2 users in a meeting (WebRTC mode - less than 4 users)
        await using page = await getPage(browser, "Alice", publicTestMapUrl("tests/E2E/empty.json", "webrtc-retry"));
        await using userBob = await getPage(browser, "Bob", publicTestMapUrl("tests/E2E/empty.json", "webrtc-retry"));

        // Move both users to the same position to trigger WebRTC meeting
        await Map.teleportToPosition(page, 160, 160);
        await Map.teleportToPosition(userBob, 160, 160);

        // Wait for cameras to be visible
        await expect(page.locator("#cameras-container")).toBeVisible({ timeout: 30_000 });
        await expect(page.locator("#cameras-container").getByText("Bob")).toBeVisible({ timeout: 30_000 });

        // Verify initial WebRTC connection
        await expectWebRtcConnectionsCountToBe(page, 1);
        await expectWebRtcConnectionsCountToBe(userBob, 1);

        // When: Force multiple failures in sequence, verifying disconnection each time
        for (let i = 0; i < 3; i++) {
            const { disconnectionObserved, result } = await triggerWebRtcRetryAndVerifyReconnection(page);

            // Verify each iteration had a proper disconnection (count went to 0 then back to 1)
            expect(result).not.toBeNull();
            expect(result?.triggered).toBe(true);
            expect(disconnectionObserved).toBe(true);

            // Small delay between retries to let the connection stabilize
            await new Promise<void>((resolve) => {
                setTimeout(resolve, 2000);
            });
        }

        // Then: Connection should still be stable after multiple retries
        await expectWebRtcConnectionsCountToBe(page, 1);
        await expectWebRtcConnectionsCountToBe(userBob, 1, 60_000);

        // And: Both users should still see each other
        await expect(page.locator("#cameras-container").getByText("Bob")).toBeVisible({ timeout: 30_000 });
        await expect(userBob.locator("#cameras-container").getByText("Alice")).toBeVisible({ timeout: 30_000 });

        // Clean up
    });

    test("Should reconnect WebRTC peer after unilateral unintentional destroy", async ({ browser }) => {
        // Given: 2 users in a meeting (WebRTC mode - less than 4 users)
        await using page = await getPage(
            browser,
            "Alice",
            publicTestMapUrl("tests/E2E/empty.json", "webrtc-unilateral-destroy-retry"),
        );
        await using userBob = await getPage(
            browser,
            "Bob",
            publicTestMapUrl("tests/E2E/empty.json", "webrtc-unilateral-destroy-retry"),
        );

        // Move both users to the same position to trigger WebRTC meeting
        await Map.teleportToPosition(page, 160, 160);
        await Map.teleportToPosition(userBob, 160, 160);

        // Wait for cameras to be visible
        await expect(page.locator("#cameras-container")).toBeVisible({ timeout: 30_000 });
        await expect(page.locator("#cameras-container").getByText("Bob")).toBeVisible({ timeout: 30_000 });

        // Verify initial WebRTC connection
        await expectWebRtcConnectionsCountToBe(page, 1);
        await expectWebRtcConnectionsCountToBe(userBob, 1);

        // When: Destroy Alice's local peer without going through an intentional close path
        const { disconnectionObserved, result } = await triggerWebRtcUnilateralDestroyRetryAndVerifyReconnection(page);

        // Then: Alice observed a real local disconnect and reconnected
        expect(result).not.toBeNull();
        expect(result?.triggered).toBe(true);
        expect(disconnectionObserved).toBe(true);

        // And: Both users should still be connected and see each other
        await expectWebRtcConnectionsCountToBe(page, 1);
        await expectWebRtcConnectionsCountToBe(userBob, 1, 60_000);
        await expect(page.locator("#cameras-container").getByText("Bob")).toBeVisible({ timeout: 30_000 });
        await expect(userBob.locator("#cameras-container").getByText("Alice")).toBeVisible({ timeout: 30_000 });
    });

    test("should reconnect LiveKit after WebSocket close", async ({ browser }) => {
        // Given: 5 users in a meeting (LiveKit mode - more than 4 users)
        await using page = await getPage(browser, "Alice", publicTestMapUrl("tests/E2E/empty.json", "livekit-retry"));
        const reconnect = watchLivekitSignaling(page);
        await using userBob = await getPage(browser, "Bob", publicTestMapUrl("tests/E2E/empty.json", "livekit-retry"));
        await using userEve = await getPage(browser, "Eve", publicTestMapUrl("tests/E2E/empty.json", "livekit-retry"));
        await using userMallory = await getPage(
            browser,
            "Mallory",
            publicTestMapUrl("tests/E2E/empty.json", "livekit-retry"),
        );
        await using userJohn = await getPage(
            browser,
            "John",
            publicTestMapUrl("tests/E2E/empty.json", "livekit-retry"),
        );

        // Move all users to the same position to trigger LiveKit
        await Map.teleportToPosition(page, 160, 160);
        await Map.teleportToPosition(userBob, 160, 160);
        await Map.teleportToPosition(userEve, 160, 160);
        await Map.teleportToPosition(userMallory, 160, 160);
        await Map.teleportToPosition(userJohn, 160, 160);

        // Wait for cameras container and verify LiveKit mode
        await expect(page.locator("#cameras-container")).toBeVisible({ timeout: 30_000 });
        await expect(page.locator("#cameras-container .camera-box")).toHaveCount(5, { timeout: 30_000 });

        // Verify we're in LiveKit mode (4 connections for 5 users)
        await expectLivekitConnectionsCountToBe(page, 4);
        await expectWebRtcConnectionsCountToBe(page, 0);

        await reconnect();

        const peers = [
            ["Bob", userBob],
            ["Eve", userEve],
            ["Mallory", userMallory],
            ["John", userJohn],
        ] as const;
        await expectLivekitRoomsCountToBe(page, 1);
        await expectLivekitConnectionsCountToBe(page, peers.length, 60_000);
        await expectWebRtcConnectionsCountToBe(page, 0);
        await expect(page.locator("#cameras-container .camera-box")).toHaveCount(5, { timeout: 30_000 });
        for (const [name, peer] of peers) {
            await expect(page.locator("#cameras-container").getByText(name)).toBeVisible({ timeout: 30_000 });
            await expectLivekitConnectionsCountToBe(peer, peers.length, 30_000);
            await expect(peer.locator("#cameras-container").getByText("Alice")).toBeVisible({ timeout: 30_000 });
        }

        // Participant tiles can survive a signaling outage. Verify media flows both ways again.
        await expect
            .poll(
                () =>
                    page.evaluate(async () => {
                        const { sent, received } = await window.e2eHooks.getLivekitVideoStreams();
                        return {
                            sending: sent.some((stream) => stream.fps > 0),
                            receiving: received.some((stream) => stream.fps > 0),
                        };
                    }),
                { timeout: 30_000 },
            )
            .toEqual({ sending: true, receiving: true });
    });
});
