// @vitest-environment jsdom
import { flushSync, mount, unmount } from "svelte";
import { SvelteMap } from "svelte/reactivity";
import { readable, writable } from "svelte/store";
import { expect, it, vi } from "vitest";
import ExitPropertyEditor from "./ExitPropertyEditor.svelte";

const { queryRoomsFromSameWorld, get } = vi.hoisted(() => ({
    queryRoomsFromSameWorld: vi.fn(),
    get: vi.fn(),
}));
vi.mock("axios", () => ({ default: { get } }));
vi.mock("../../../Phaser/Game/GameManager", () => ({
    gameManager: { getCurrentGameScene: () => ({ connection: { queryRoomsFromSameWorld } }) },
}));
vi.mock("../../../Onboarding/OnboardingAnchors", () => ({ onboarding: () => () => undefined }));
vi.mock("../../../Stores/UserInputStore", () => ({ inputFormFocusStore: writable(false) }));
vi.mock("../../Icons", () => ({
    IconDoorOut: () => undefined,
    IconInfoCircle: () => undefined,
    IconX: () => undefined,
}));
vi.mock("../../../../i18n/i18n-svelte", () => ({
    LL: readable({
        mapEditor: {
            properties: { exit: { label: () => "Exit", exitMap: () => "Map", defaultStartArea: () => "Start" } },
        },
    }),
}));

it.each([
    ["/~/Main Hall.wam", "/~/Main%20Hall.wam"],
    ["/~/floor/Café + #1%20.wam", "/~/floor/Caf%C3%A9%20%2B%20%231%2520.wam"],
    ["/~/Main%20Hall.wam", "/~/Main%20Hall.wam"],
    ["/~/Main Hall.wam", "/~/Main Hall.wam"],
    ["/~/Bob's (Hall)!.wam", "/~/Bob%27s%20%28Hall%29%21.wam"],
])("shows the saved exit %s with the listed destination %s without editing it", async (url, listed) => {
    const values = new SvelteMap([
        ["url", url],
        ["areaName", "Garden"],
    ]);
    const property = {
        id: "door",
        type: "exit" as const,
        get url() {
            return values.get("url") ?? "";
        },
        set url(value: string) {
            values.set("url", value);
        },
        get areaName() {
            return values.get("areaName") ?? "";
        },
        set areaName(value: string) {
            values.set("areaName", value);
        },
    };
    const onchange = vi.fn(() => [property.url, property.areaName]);
    const wamUrl = "https://maps.test/destination.wam";
    queryRoomsFromSameWorld.mockResolvedValue([
        { name: "Other", roomUrl: "/~/Other.wam", wamUrl: "https://maps.test/other.wam" },
        { name: "Literal %20", roomUrl: "/~/Main%2520Hall.wam", wamUrl: "https://maps.test/literal.wam" },
        { name: "Destination", roomUrl: listed, wamUrl },
    ]);
    get.mockClear().mockResolvedValue({
        data: {
            version: "2.1.0",
            mapUrl: "./destination.tmj",
            entities: {},
            entityCollections: [],
            areas: [
                {
                    id: "garden",
                    name: "Garden",
                    visible: true,
                    x: 0,
                    y: 0,
                    width: 32,
                    height: 32,
                    properties: [{ id: "spawn", type: "start" }],
                },
            ],
        },
    });
    const target = document.createElement("div");
    document.body.appendChild(target);
    const editor = mount(ExitPropertyEditor, { target, props: { property, onchange } });
    try {
        await vi.waitFor(() =>
            expect(target.querySelector("#startAreaNameSelector option:checked")?.textContent).toBe("Garden"),
        );
        expect(target.querySelector("#exitMapSelector option:checked")?.textContent).toBe("Destination");
        expect(get).toHaveBeenCalledExactlyOnceWith(wamUrl, { signal: expect.any(AbortSignal) });
        expect(property.url).toBe(url);
        expect(onchange).not.toHaveBeenCalled();
        const picker = target.querySelector<HTMLSelectElement>("#exitMapSelector");
        if (!picker) {
            throw new Error("Missing exit picker");
        }
        picker.value = "/~/Other.wam";
        picker.dispatchEvent(new Event("change"));
        await vi.waitFor(() => expect(get).toHaveBeenCalledTimes(2));
        expect(get).toHaveBeenLastCalledWith("https://maps.test/other.wam", { signal: expect.any(AbortSignal) });
        expect(onchange).toHaveReturnedWith(["/~/Other.wam", ""]);

        const area = target.querySelector<HTMLSelectElement>("#startAreaNameSelector");
        if (!area) {
            throw new Error("Missing start area picker");
        }
        await vi.waitFor(() => expect(area.options).toHaveLength(2));
        expect(area.value).toBe("");
        area.value = "Garden";
        area.dispatchEvent(new Event("change"));
        flushSync();
        expect(onchange).toHaveLastReturnedWith(["/~/Other.wam", "Garden"]);
        expect(get).toHaveBeenCalledTimes(2);
    } finally {
        await unmount(editor);
        target.remove();
    }
});
