// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WorkAdventureDesktopApi } from "@workadventure/desktop-api";

const device = vi.hoisted(() => ({ primaryTouchDevice: false }));
const policy: { recommendedVersion?: string; downloadUrl?: string } = vi.hoisted(() => ({}));
vi.mock("../Touch/TouchScreenManager", () => ({ touchScreenManager: device }));
vi.mock("../Enum/EnvironmentVariable", () => ({ DESKTOP_VERSION_POLICY: policy }));
vi.mock("../Connection/LocalUserStore", () => ({ localUserStore: { hasPwaInstallPromptBeenShown: () => false } }));

const { desktopAppDownloadUrl, shouldShowPwaInstallSceneAsync } = await import("./PwaInstallEligibility");

const WINDOWS =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";
const userAgents = {
    windows: WINDOWS,
    mac: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15",
    linux: "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
    android:
        "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36",
    iphone: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148",
    chromeOs:
        "Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36",
};

function on(userAgent: string) {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(userAgent);
}

beforeEach(() => {
    on(WINDOWS);
    device.primaryTouchDevice = false;
    delete policy.recommendedVersion;
    delete policy.downloadUrl;
});
afterEach(() => {
    vi.restoreAllMocks();
    delete window.WAD;
    window.__workadventureDeferredPwaPrompt = null;
});

describe("desktopAppDownloadUrl", () => {
    it.each(["windows", "mac", "linux"] as const)("offers the download page on a %s computer", (system) => {
        on(userAgents[system]);
        expect(desktopAppDownloadUrl()).toBe("https://workadventu.re/download/");
    });

    it.each(["android", "iphone", "chromeOs"] as const)("offers nothing on %s", (system) => {
        on(userAgents[system]);
        expect(desktopAppDownloadUrl()).toBeUndefined();
    });

    it("offers nothing on a tablet that says it is a Mac, or inside the desktop app", () => {
        on(userAgents.mac);
        device.primaryTouchDevice = true;
        expect(desktopAppDownloadUrl()).toBeUndefined();
        device.primaryTouchDevice = false;
        window.WAD = { desktop: true } as WorkAdventureDesktopApi;
        expect(desktopAppDownloadUrl()).toBeUndefined();
    });

    it("follows the install's own link, and offers nothing for a pinned version without one", () => {
        policy.downloadUrl = "https://example.com/our-app";
        expect(desktopAppDownloadUrl()).toBe("https://example.com/our-app");
        delete policy.downloadUrl;
        policy.recommendedVersion = "2.0.0";
        expect(desktopAppDownloadUrl()).toBeUndefined();
    });
});

describe("shouldShowPwaInstallSceneAsync", () => {
    beforeEach(() => {
        // The browser offered to install the web app.
        window.__workadventureDeferredPwaPrompt = {} as NonNullable<typeof window.__workadventureDeferredPwaPrompt>;
    });

    it("shows the web app screen on a phone, unless bypassed", async () => {
        on(userAgents.android);
        expect(await shouldShowPwaInstallSceneAsync()).toBe(true);
        expect(await shouldShowPwaInstallSceneAsync({ bypassApp: true })).toBe(false);
    });

    it("never shows it on a computer offered the desktop app", async () => {
        expect(await shouldShowPwaInstallSceneAsync()).toBe(false);
    });

    it("never shows it inside the desktop app", async () => {
        on(userAgents.android);
        window.WAD = { desktop: true } as WorkAdventureDesktopApi;
        expect(await shouldShowPwaInstallSceneAsync()).toBe(false);
    });
});
