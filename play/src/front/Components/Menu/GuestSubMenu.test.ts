// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mount, tick, unmount } from "svelte";
import { loadLocale } from "../../../i18n/i18n-util.sync";
import { setLocale } from "../../../i18n/i18n-svelte";
const trackEvent = vi.hoisted(() => vi.fn());
vi.mock("../../Phaser/Game/GameManager", () => ({ gameManager: { getCurrentGameScene: () => null } }));
vi.mock("../../Stores/GameSceneStore", async () => {
    const { writable } = await import("svelte/store");
    return { gameSceneStore: writable(null) };
});
vi.mock("../../Administration/AnalyticsClient", () => ({ analyticsClient: { trackAdminEvent: trackEvent } }));
import Guest from "./GuestSubMenu.svelte";
let component: ReturnType<typeof mount> | undefined;
const originalShare = Object.getOwnPropertyDescriptor(navigator, "share");
const originalClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
const originalExecCommand = Object.getOwnPropertyDescriptor(document, "execCommand");
beforeEach(() => {
    vi.clearAllMocks();
    loadLocale("en-US");
    setLocale("en-US");
});
afterEach(async () => {
    const mounted = component;
    component = undefined;
    if (mounted) await unmount(mounted);
    document.body.replaceChildren();
    if (originalClipboard) Object.defineProperty(navigator, "clipboard", originalClipboard);
    else Reflect.deleteProperty(navigator, "clipboard");
    if (originalShare) Object.defineProperty(navigator, "share", originalShare);
    else Reflect.deleteProperty(navigator, "share");
    if (originalExecCommand) Object.defineProperty(document, "execCommand", originalExecCommand);
    else Reflect.deleteProperty(document, "execCommand");
    vi.restoreAllMocks();
});
async function show(writeText?: (text: string) => Promise<void>) {
    if (writeText) Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    component = mount(Guest, { target: document.body });
    await tick();
    const button = document.querySelector<HTMLButtonElement>(".share-url button");
    const input = document.querySelector<HTMLInputElement>("#input-share-link");
    if (!button || !input) throw new Error("Missing share link controls");
    return { button, input };
}
describe("map invite copy confirmation", () => {
    it.each([true, false])("confirms copy without the Clipboard API only when it succeeds (%s)", async (success) => {
        vi.spyOn(console, "error").mockImplementation(() => {});
        const { button, input } = await show();
        expect(navigator.clipboard).toBeUndefined();
        const copy = vi.fn(() => success);
        Object.defineProperty(document, "execCommand", { value: copy, configurable: true });
        button.click();
        await tick();
        expect(copy).toHaveBeenCalledWith("copy");
        expect(input.selectionStart).toBe(0);
        expect(input.selectionEnd).toBe(input.value.length);
        expect(button.classList.contains("btn-success")).toBe(success);
        expect(trackEvent).toHaveBeenCalledTimes(success ? 1 : 0);
        expect(console.error).not.toHaveBeenCalled();
    });
    it("confirms the copy only after the clipboard write succeeds", async () => {
        let finish: (() => void) | undefined;
        const pending = new Promise<void>((resolve) => {
            finish = resolve;
        });
        const write = vi.fn(() => pending);
        const { button, input } = await show(write);
        button.click();
        await tick();
        expect(write).toHaveBeenCalledWith(input.value);
        expect(button.classList.contains("btn-success")).toBe(false);
        finish?.();
        await tick();
        await vi.waitFor(() => expect(button.classList.contains("btn-success")).toBe(true));
        expect(trackEvent).toHaveBeenCalledWith("invite.sent", { inviteType: "copy_link" });
    });
    it("counts a successful fallback copy only once when native sharing fails", async () => {
        vi.spyOn(console, "error").mockImplementation(() => {});
        Object.defineProperty(navigator, "share", {
            value: vi.fn().mockRejectedValue(new Error("Share unavailable")),
            configurable: true,
        });
        const write = vi.fn().mockResolvedValue(undefined);
        await show(write);
        const shareButton = document.querySelector("button");
        if (!shareButton) throw new Error("Missing native share button");
        shareButton.click();
        await vi.waitFor(() => expect(trackEvent).toHaveBeenCalledOnce());
        expect(write).toHaveBeenCalledOnce();
    });
    it("clears a previous copy confirmation when a later write fails", async () => {
        vi.spyOn(console, "error").mockImplementation(() => {});
        const write = vi
            .fn()
            .mockResolvedValueOnce(undefined)
            .mockRejectedValue(new Error("Clipboard permission denied"));
        const { button } = await show(write);
        button.click();
        await vi.waitFor(() => expect(button.classList.contains("btn-success")).toBe(true));
        trackEvent.mockClear();
        button.click();
        await vi.waitFor(() => expect(button.classList.contains("btn-success")).toBe(false));
        expect(trackEvent).not.toHaveBeenCalled();
        expect(console.error).not.toHaveBeenCalled();
    });
});

describe("walk-to-me option", () => {
    it("is reported by its own switch only, not by the entry point one", async () => {
        await show(vi.fn().mockResolvedValue(undefined));
        const entryPoint = document.querySelector<HTMLInputElement>("#showZoneSelect");
        const walk = document.querySelector<HTMLInputElement>("#walkto");
        if (!entryPoint || !walk) throw new Error("Missing switches");
        entryPoint.click();
        await tick();
        expect(trackEvent).not.toHaveBeenCalled();
        walk.click();
        await tick();
        expect(trackEvent).toHaveBeenCalledWith("invite.walk_link_option_changed", { value: true });
    });
});
