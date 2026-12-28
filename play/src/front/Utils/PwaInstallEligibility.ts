import type { BeforeInstallPromptEvent } from "../../types/pwa-install";
import { desktopDownloadUrl } from "../../common/DesktopVersionPolicy";
import { localUserStore } from "../Connection/LocalUserStore";
import { DESKTOP_VERSION_POLICY } from "../Enum/EnvironmentVariable";
import { touchScreenManager } from "../Touch/TouchScreenManager";

/**
 * Where to download the desktop app, on a computer that can install it: not a phone or a tablet, not ChromeOS, and not
 * already the desktop app. There, the desktop app is what WorkAdventure offers to install, not the web app. Undefined
 * elsewhere, and when the install pins a desktop version without its own download link.
 */
export function desktopAppDownloadUrl(): string | undefined {
    if (window.WAD?.desktop || touchScreenManager.primaryTouchDevice) return undefined;
    const userAgent = navigator.userAgent;
    if (/Android|CrOS|iPhone|iPad|iPod/.test(userAgent) || !/Windows|Macintosh|Linux|X11/.test(userAgent)) {
        return undefined;
    }
    return desktopDownloadUrl(DESKTOP_VERSION_POLICY);
}

export function isStandalonePwa(): boolean {
    if (typeof window === "undefined") return false;
    const nav = window.navigator as Navigator & { standalone?: boolean };
    return (
        window.matchMedia("(display-mode: standalone)").matches ||
        nav.standalone === true ||
        document.referrer.includes("android-app://")
    );
}

export function hasPwaPromptAlreadyBeenShown(): boolean {
    return localUserStore.hasPwaInstallPromptBeenShown();
}

export function markPwaPromptNeverShow(): void {
    localUserStore.setPwaInstallPromptShown();
}

export function detectIos(): boolean {
    if (typeof navigator === "undefined") return false;
    return (
        /iPad|iPhone|iPod/.test(navigator.userAgent) ||
        (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)
    );
}

export type ShouldShowPwaInstallOptions = {
    /** When true (admin / map API `bypassApp`), never offer to install an app. */
    bypassApp?: boolean;
};

/**
 * Whether to navigate to PwaInstallScene before entering the map (same rules as the legacy overlay).
 */
export async function shouldShowPwaInstallSceneAsync(options?: ShouldShowPwaInstallOptions): Promise<boolean> {
    if (typeof window === "undefined") return false;
    if (options?.bypassApp) return false;
    // The desktop app itself, or a computer that is offered the desktop app instead.
    if (window.WAD?.desktop || desktopAppDownloadUrl()) return false;
    if (isStandalonePwa()) return false;
    if (hasPwaPromptAlreadyBeenShown()) return false;
    if (window.__workadventureDeferredPwaPrompt || detectIos()) return true;
    if (!("onbeforeinstallprompt" in window)) return false;

    return new Promise((resolve) => {
        const onBeforeInstall = (e: Event) => {
            e.preventDefault();
            window.__workadventureDeferredPwaPrompt = e as BeforeInstallPromptEvent;
            window.removeEventListener("beforeinstallprompt", onBeforeInstall);
            resolve(true);
        };

        window.addEventListener("beforeinstallprompt", onBeforeInstall);
    });
}
