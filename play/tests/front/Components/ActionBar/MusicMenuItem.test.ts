// @vitest-environment jsdom
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { flushSync, mount, unmount } from "svelte";
import MusicMenuItem from "../../../../src/front/Components/ActionBar/MenuIcons/MusicMenuItem.svelte";
import { audioManagerPlayerState, audioManagerVisibilityStore } from "../../../../src/front/Stores/AudioManagerStore";
import { loadLocale } from "../../../../src/i18n/i18n-util.sync";
import { setLocale } from "../../../../src/i18n/i18n-svelte";

vi.mock("../../../../src/front/Phaser/Game/GameManager", () => ({ gameManager: {} }));

describe("MusicMenuItem", () => {
    const target = document.createElement("div");
    let component: ReturnType<typeof mount> | undefined;

    beforeAll(() => {
        // jsdom has no Web Animations: the tooltip's fly transition needs a stand-in.
        Element.prototype.animate = vi.fn(() => ({ cancel: vi.fn(), finish: vi.fn() }) as unknown as Animation);
        loadLocale("en-US");
        setLocale("en-US");
    });

    afterEach(async () => {
        const mountedComponent = component;
        component = undefined;
        if (mountedComponent) await unmount(mountedComponent, { outro: false });
        target.replaceChildren();
        audioManagerVisibilityStore.set("hidden");
        audioManagerPlayerState.set("loading");
    });

    function hoverTooltip(): string | null | undefined {
        audioManagerVisibilityStore.set("visible");
        component = mount(MusicMenuItem, { target, intro: false });
        target.querySelector("[data-testid='music-button']")?.dispatchEvent(new MouseEvent("mouseenter"));
        flushSync();
        return target.querySelector(".help-tooltip")?.textContent;
    }

    it("shows its description in the help tooltip", () => {
        audioManagerPlayerState.set("playing");
        expect(hoverTooltip()).toContain("Adjust the volume of the map's ambient sounds (music, sound effects).");
    });

    it("explains how to unblock sounds the browser prevented", () => {
        audioManagerPlayerState.set("not_allowed");
        expect(hoverTooltip()).toContain("Your browser prevented ambient sounds from playing.");
    });
});
