import type { Page } from "@playwright/test";
import { expect, test } from "@playwright/test";
import Map from "./utils/map";
import { publicTestMapUrl } from "./utils/urls";
import { getPage } from "./utils/auth";
import { isMobile } from "./utils/isMobile";
import { expectLivekitConnectionsCountToBe, expectWebRtcConnectionsCountToBe } from "./utils/webRtc";
import { findContainer, startContainer, stopContainer } from "./utils/containers";
import type { Manifest } from "./utils/autoRecording";
import { latestMeetingSince, oggOpusInfo } from "./utils/autoRecording";

// The mock admin of docker-compose.e2e.yml records the rooms under /_/auto-recording*/, and the back captures in the
// browsers (AUTO_RECORDING_CAPTURE=browser). The manifest comes 180 s after the meeting.
const ROOM = publicTestMapUrl("tests/E2E/empty.json", "auto-recording");
const ROOM_SEGMENT = "empty.json";

test.setTimeout(400_000);

/** The room's latest meeting since then, once the back wrote its manifest. */
async function waitForTheMeeting(sinceMs: number): Promise<{ manifest: Manifest; files: Record<string, Buffer> }> {
    let meeting: { manifest: Manifest; files: Record<string, Buffer> } | undefined;
    await expect
        .poll(
            async () => {
                meeting = await latestMeetingSince(ROOM_SEGMENT, sinceMs);
                return meeting !== undefined;
            },
            { timeout: 270_000, intervals: [10_000] },
        )
        .toBe(true);
    if (!meeting) throw new Error("No meeting");
    return meeting;
}

async function withoutAudioEncoder(page: Page): Promise<void> {
    await page.addInitScript(() => {
        // @ts-expect-error The point is a browser that does not have it.
        delete window.AudioEncoder;
    });
}

test.describe("Automatic recording captured in the browser @docker @local @nomobile @nofirefox @nowebkit", () => {
    test.beforeEach(({ browserName, page }) => {
        // WebCodecs Opus and the fake microphone: Chromium only.
        if (browserName !== "chromium" || isMobile(page)) {
            test.skip();
        }
    });

    for (const { encoder, pageCreatedHook } of [
        { encoder: "webcodecs", pageCreatedHook: undefined },
        // A browser without WebCodecs Opus (older Safari and Firefox): the capture falls back to libopus in WASM.
        { encoder: "wasm", pageCreatedHook: withoutAudioEncoder },
    ]) {
        test(`records each member to its own file, of the meeting's length, in P2P, a muted microphone included, with ${encoder}`, async ({
            browser,
        }) => {
            const sinceMs = Date.now();
            await using alice = await getPage(browser, "Alice", ROOM, { pageCreatedHook });
            await Map.teleportToPosition(alice, 160, 160);
            await using bob = await getPage(browser, "Bob", ROOM, { pageCreatedHook });
            await Map.teleportToPosition(bob, 160, 160);

            // (e) Captured in the browsers, a meeting of two stays in P2P.
            await expectWebRtcConnectionsCountToBe(alice, 1, 30_000);
            await expectLivekitConnectionsCountToBe(alice, 0);
            const meetingStartMs = Date.now();

            // (b) Bob mutes his microphone for 10 s in the middle.
            await alice.waitForTimeout(5_000);
            await bob.getByTestId("microphone-button").click();
            await alice.waitForTimeout(10_000);
            await bob.getByTestId("microphone-button").click();
            await alice.waitForTimeout(5_000);

            await Map.teleportToPosition(bob, 600, 600);
            const meetingSeconds = (Date.now() - meetingStartMs) / 1000;

            // (a) A manifest and one readable file per member, as long as the meeting.
            const { manifest, files } = await waitForTheMeeting(sinceMs);
            expect(manifest.tracks).toHaveLength(2);
            for (const track of manifest.tracks) {
                expect(track).toMatchObject({ encoder, timesFromCapture: true });
                expect(track.browser).toMatch(/^(Chrome|Edge) \d+$/);
                expect(track.stats).not.toBeNull();
                // The voice activity detection is on by default: it sends at most what was heard.
                expect(track.stats?.vad).toBe(true);
                expect(track.stats?.voicedSamples ?? 0).toBeLessThanOrEqual(track.stats?.heardSamples ?? 0);
                expect(track.file).not.toBeNull();
                const ogg = files[track.file ?? ""];
                expect(ogg, `${track.file} is in the bucket`).toBeDefined();
                const info = oggOpusInfo(ogg ?? Buffer.alloc(0));
                expect(info.preSkip).toBeGreaterThan(0);
                // The capture starts when the back asks, a moment before the test sees P2P, and ends a moment after.
                expect(info.durationSeconds).toBeGreaterThan(meetingSeconds - 3);
                expect(info.durationSeconds).toBeLessThan(meetingSeconds + 8);
                expect(Math.abs(info.durationSeconds - (track.durationSeconds ?? 0))).toBeLessThan(0.1);
            }
            // (b) The muted microphone did not shorten Bob's file: both last the meeting.
            const [first, second] = manifest.tracks.map((track) => track.durationSeconds ?? 0);
            expect(Math.abs(first - second)).toBeLessThan(2);
        });
    }

    test("loses no acknowledged audio when the gateway restarts in the middle of a meeting", async ({ browser }) => {
        const sinceMs = Date.now();
        await using alice = await getPage(browser, "Alice", ROOM);
        await Map.teleportToPosition(alice, 320, 320);
        await using bob = await getPage(browser, "Bob", ROOM);
        await Map.teleportToPosition(bob, 320, 320);
        await expectWebRtcConnectionsCountToBe(alice, 1, 30_000);
        const meetingStartMs = Date.now();

        await alice.waitForTimeout(5_000);
        // (d) The browsers buffer what the gateway has not acknowledged, and send it again once they reconnect.
        const gateway = await findContainer("audio-gateway");
        await stopContainer(gateway);
        await alice.waitForTimeout(5_000);
        await startContainer(gateway);
        await alice.waitForTimeout(15_000);

        await Map.teleportToPosition(bob, 600, 600);
        const meetingSeconds = (Date.now() - meetingStartMs) / 1000;

        const { manifest, files } = await waitForTheMeeting(sinceMs);
        expect(manifest.tracks).toHaveLength(2);
        for (const track of manifest.tracks) {
            expect(track.durationSeconds ?? 0).toBeGreaterThan(meetingSeconds - 3);
            expect(track.stats?.droppedSamples).toBe(0);
            const sidecar = JSON.parse(String(files[(track.file ?? "").replace(/\.ogg$/, ".json")] ?? "{}")) as {
                lostSamples: [number, number][];
            };
            // Nothing the browser held was lost: the timeline has no gap.
            expect(sidecar.lostSamples).toEqual([]);
        }
    });
});
