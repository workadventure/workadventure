import { isStandalonePwa } from "./PwaInstallEligibility";

/** Where WorkAdventure runs: the desktop app, the installed web app, or a browser tab. */
export function appClient(): "browser" | "pwa" | "desktop" {
    if (window.WAD?.desktop) {
        return "desktop";
    }
    return isStandalonePwa() ? "pwa" : "browser";
}
