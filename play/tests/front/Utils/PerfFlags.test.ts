// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

async function load(search: string) {
    window.history.replaceState(null, "", `/${search}`);
    vi.resetModules();
    return import("../../../src/front/Utils/PerfFlags");
}

describe("PerfFlags", () => {
    beforeEach(() => {
        localStorage.clear();
        document.documentElement.className = "";
    });

    it("turns on the flags named in the URL, ignores unknown ones and remembers them", async () => {
        const flags = await load("?perf=noBlur,cap60,nope");

        expect(flags.isPerfFlagOn("noBlur")).toBe(true);
        expect(flags.isPerfFlagOn("cap60")).toBe(true);
        expect(flags.isPerfFlagOn("alwaysRender")).toBe(false);
        expect(document.documentElement.classList.contains("perf-no-blur")).toBe(true);

        const reloaded = await load("");
        expect(reloaded.isPerfFlagOn("cap60")).toBe(true);
    });

    it("turns every flag off with an empty perf parameter", async () => {
        await load("?perf=noBlur");
        const flags = await load("?perf=");

        expect(flags.isPerfFlagOn("noBlur")).toBe(false);
        expect(document.documentElement.classList.contains("perf-no-blur")).toBe(false);
    });

    it("lets the console toggle a flag live", async () => {
        const flags = await load("");

        window.WA_PERF?.set("noBlur", true);

        expect(flags.isPerfFlagOn("noBlur")).toBe(true);
        expect(document.documentElement.classList.contains("perf-no-blur")).toBe(true);
    });
});
