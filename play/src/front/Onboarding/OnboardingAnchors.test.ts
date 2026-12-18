// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { anchorClicked, anchorNode, onboarding } from "./OnboardingAnchors";

describe("onboarding()", () => {
    it("ignores a click on a greyed-out button, and reports the node once inserted", async () => {
        const button = document.createElement("button");
        document.body.append(button);
        const clicks: string[] = [];
        const subscription = anchorClicked.subscribe((anchor) => clicks.push(anchor));
        const detach = onboarding("meetingBar.annotate")(button);

        // jsdom has no IntersectionObserver: the node counts as visible, after a microtask.
        expect(anchorNode("meetingBar.annotate")).toBeUndefined();
        await Promise.resolve();
        expect(anchorNode("meetingBar.annotate")).toBe(button);

        button.setAttribute("aria-disabled", "true");
        button.click();
        expect(clicks).toEqual([]);
        button.setAttribute("aria-disabled", "false");
        button.click();
        expect(clicks).toEqual(["meetingBar.annotate"]);

        if (typeof detach === "function") {
            detach();
        }
        subscription.unsubscribe();
        expect(anchorNode("meetingBar.annotate")).toBeUndefined();
    });
});
