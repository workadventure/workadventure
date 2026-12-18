// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, unmount } from "svelte";
import RangeSlider from "./RangeSlider.svelte";

describe("RangeSlider", () => {
    let target: HTMLElement;
    let component: ReturnType<typeof mount>;

    afterEach(async () => {
        await unmount(component);
        target.remove();
    });

    it("previews every move with onchange, and commits once with oncommit when the thumb is released", () => {
        const onchange = vi.fn();
        const oncommit = vi.fn();
        target = document.createElement("div");
        document.body.appendChild(target);
        component = mount(RangeSlider, { target, props: { min: 0, max: 100, value: 10, onchange, oncommit } });
        flushSync();
        const input = target.querySelector<HTMLInputElement>('input[type="range"]');
        if (input === null) throw new Error("The range input was not rendered");

        for (const value of ["20", "30", "40"]) {
            input.value = value;
            input.dispatchEvent(new Event("input", { bubbles: true }));
            flushSync();
        }
        expect(onchange).toHaveBeenCalledTimes(3);
        expect(oncommit).not.toHaveBeenCalled();

        input.dispatchEvent(new Event("change", { bubbles: true }));
        flushSync();
        expect(oncommit).toHaveBeenCalledOnce();
        expect(oncommit).toHaveBeenCalledWith(40);
    });
});
