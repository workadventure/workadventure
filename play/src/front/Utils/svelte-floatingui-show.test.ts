// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";
import type { WorkAdventureComponent } from "../../types/component";
import { floatingUiComponents, showFloatingUi } from "./svelte-floatingui-show";

const flip = vi.hoisted(() => vi.fn(() => ({})));

// jsdom has neither ResizeObserver nor IntersectionObserver, which autoUpdate() relies on.
vi.mock("@floating-ui/dom", () => ({
    autoUpdate: (_reference: Element, _content: Element, update: () => void) => {
        update();
        return () => {};
    },
    computePosition: () => Promise.resolve({ x: 0, y: 0, placement: "bottom", middlewareData: {} }),
    arrow: () => ({}),
    flip,
    shift: () => ({}),
    offset: () => ({}),
    limitShift: () => ({}),
}));

const TestComponent = (() => undefined) as unknown as WorkAdventureComponent;
const referenceNode = {} as Element;

afterEach(() => {
    floatingUiComponents.set(new Map());
});

describe("showFloatingUi", () => {
    it("uses the global floating layer by default", () => {
        const close = showFloatingUi(referenceNode, TestComponent, {});

        expect([...get(floatingUiComponents).values()][0]?.zIndex).toBe(3000);

        close();
    });

    it("allows a popup to override its layer", () => {
        const close = showFloatingUi(referenceNode, TestComponent, {}, undefined, 0, true, false, undefined, 1100);

        expect([...get(floatingUiComponents).values()][0]?.zIndex).toBe(1100);

        close();
    });
});

describe("showFloatingUi closeOnClickOutside", () => {
    /**
     * Arm the click-outside listener the way FloatingUiPopupList does: mount the popup with a real
     * reference node, then run the registered content action against a real content node.
     */
    function open(onClose?: () => void) {
        const reference = document.createElement("div");
        const content = document.createElement("div");
        document.body.append(reference, content);

        showFloatingUi(reference, TestComponent, {}, undefined, 0, false, true, onClose);
        const entry = [...get(floatingUiComponents).values()][0];
        if (entry === undefined) {
            throw new Error("No popup was registered");
        }
        entry.action(content);
        return { reference, content };
    }

    // jsdom does not implement TouchEvent; the handler only reads e.target, so a generic Event of
    // type "touchstart" fires the same listener.
    const touchStart = () => new Event("touchstart", { bubbles: true });

    it("closes on a mousedown outside the reference and content", () => {
        open();

        document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));

        expect(get(floatingUiComponents).size).toBe(0);
    });

    it("closes on a touchstart outside (mobile, where the canvas swallows mousedown)", () => {
        open();

        document.body.dispatchEvent(touchStart());

        expect(get(floatingUiComponents).size).toBe(0);
    });

    it("does not close when the reference or the content is touched", () => {
        const { reference, content } = open();

        reference.dispatchEvent(touchStart());
        content.dispatchEvent(touchStart());

        expect(get(floatingUiComponents).size).toBe(1);
    });

    it("does not close when a tip that points into it is pressed", () => {
        open();
        const tip = document.body.appendChild(document.createElement("div"));
        tip.setAttribute("data-onboarding-popover", "");
        const button = tip.appendChild(document.createElement("button"));

        button.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
        button.dispatchEvent(touchStart());

        expect(get(floatingUiComponents).size).toBe(1);
    });

    it("calls onClose once when a tap fires touchstart then a compatibility mousedown", () => {
        const onClose = vi.fn();
        open(onClose);

        // A single tap on most mobile browsers emits touchstart followed by a mousedown.
        document.body.dispatchEvent(touchStart());
        document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));

        expect(get(floatingUiComponents).size).toBe(0);
        expect(onClose).toHaveBeenCalledTimes(1);
    });
});

describe("showFloatingUi placement", () => {
    it.each([
        ["left", true],
        ["right-start", true],
        ["bottom", false],
        ["top-end", false],
    ] as const)("%s can go to the other axis when neither side has room: %s", (placement, expected) => {
        showFloatingUi(document.createElement("div"), TestComponent, {}, { placement });
        [...get(floatingUiComponents).values()][0]?.action(document.createElement("div"));

        const options = expected ? { fallbackAxisSideDirection: "end", crossAxis: "alignment" } : undefined;
        expect(flip).toHaveBeenLastCalledWith(options);
    });
});
