// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { mount, tick, unmount } from "svelte";
import MapList from "../../../src/front/Components/Exploration/MapList.svelte";

const scene = vi.hoisted(() => ({
    room: { href: "" },
    connection: { queryRoomsFromSameWorld: vi.fn() },
}));
vi.mock("../../../src/front/Phaser/Game/GameManager", () => ({ gameManager: { getCurrentGameScene: () => scene } }));
vi.mock("../../../src/front/Stores/ModalStore", () => ({ roomListVisibilityStore: { set: vi.fn() } }));
vi.mock("../../../src/front/Api/ScriptUtils", () => ({ scriptUtils: { goToPage: vi.fn() } }));
vi.mock("../../../src/front/Administration/AnalyticsClient", () => ({ analyticsClient: { trackAdminEvent: vi.fn() } }));
vi.mock("../../../src/i18n/i18n-svelte", async () => {
    const { readable } = await import("svelte/store");
    const listRoom = {
        searchLabel: () => "Search",
        close: () => "Close",
        isFetching: () => "Loading",
        noRoomFound: () => "Empty",
        items: () => "Items",
    };
    return { default: readable({ mapEditor: { listRoom }, camera: { active: () => "Current" } }) };
});

describe("room picker", () => {
    const encoded = "/~/maps/Lobby%282%29.wam";
    const literal = "/~/maps/Lobby(2).wam";
    it.each([
        { current: literal, rooms: [encoded], selected: [encoded] },
        { current: literal, rooms: [encoded, literal], selected: [literal] },
        { current: encoded + "?alone=true#door", rooms: [encoded], selected: [encoded] },
        { current: "/~/maps/Lobby%25282%2529.wam", rooms: [encoded], selected: [] },
        { current: "/~/maps%2FLobby(2).wam", rooms: [encoded], selected: [] },
        { current: literal, rooms: ["https://elsewhere.test" + encoded], selected: [] },
        { current: "/_/outside.test" + literal, rooms: [encoded], selected: [] },
    ])("marks the current room once for $current among $rooms", async ({ current, rooms, selected }) => {
        scene.room.href = new URL(current, window.location.href).href;
        scene.connection.queryRoomsFromSameWorld.mockResolvedValue(
            rooms.map((roomUrl) => ({ roomUrl, name: "Lobby" })),
        );
        const target = document.createElement("div");
        const component = mount(MapList, { target, intro: false });
        try {
            await tick();
            await tick();
            expect(target.querySelectorAll("button[id]").length).toBe(rooms.length);
            const active = Array.from(target.querySelectorAll('[aria-current="true"]'), (button) => button.id);
            expect(active).toEqual(selected);
        } finally {
            await unmount(component, { outro: false });
        }
    });
});
