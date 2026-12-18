// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import type { WorkAdventureDesktopApi } from "@workadventure/desktop-api";

const pwa = vi.hoisted(() => ({ standalone: false }));
vi.mock("./PwaInstallEligibility", () => ({ isStandalonePwa: () => pwa.standalone }));

const { appClient } = await import("./AppClient");

afterEach(() => {
    delete window.WAD;
    pwa.standalone = false;
});

describe("appClient", () => {
    it("tells the desktop app, the installed web app and a browser tab apart", () => {
        expect(appClient()).toBe("browser");
        pwa.standalone = true;
        expect(appClient()).toBe("pwa");
        window.WAD = { desktop: true } as WorkAdventureDesktopApi;
        expect(appClient()).toBe("desktop");
    });
});
