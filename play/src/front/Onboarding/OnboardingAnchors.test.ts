// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { onboarding } from "./OnboardingAnchors";

describe("onboarding()", () => {
    it("watches a node from the window it is inserted in", async () => {
        const child = document.createElement("iframe");
        document.body.append(child);
        const observe = vi.fn();
        const observer = vi.fn(function () {
            return { observe, disconnect: vi.fn() };
        });
        Object.assign(child.contentWindow ?? {}, { IntersectionObserver: observer });

        // Built in this document, then inserted in the other one, like Svelte does.
        const button = document.createElement("button");
        const detach = onboarding("miniWindow.status")(button);
        child.contentDocument?.body.append(button);
        await Promise.resolve();
        expect(observe).toHaveBeenCalledWith(button);

        if (typeof detach === "function") {
            detach();
        }
        child.remove();
    });
});
