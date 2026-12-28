// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { GameMapFrontWrapper } from "../../../../../src/front/Phaser/Game/GameMap/GameMapFrontWrapper";

describe("area deletion during room entry", () => {
    const area = { id: "gate", name: "Gate", x: 0, y: 0, width: 64, height: 64, visible: true, properties: [] };

    it("accepts a replayed deletion before the player has a position", () => {
        const wrapper = Object.create(GameMapFrontWrapper.prototype) as GameMapFrontWrapper;
        const error = vi.spyOn(console, "error");
        try {
            wrapper.listenAreaDeletion(area);
            expect(error).not.toHaveBeenCalled();
        } finally {
            error.mockRestore();
        }
    });

    it("notifies the player and removes the area once the player is inside", () => {
        const leave = vi.fn();
        const removeArea = vi.fn();
        const wrapper = Object.create(GameMapFrontWrapper.prototype) as GameMapFrontWrapper;
        Object.assign(wrapper, {
            position: { x: 16, y: 16 },
            areasManager: { removeArea },
            areasWithMaxUsersProperty: new Set([area.id]),
            triggerSpecificAreaOnLeave: leave,
        });
        wrapper.listenAreaDeletion(area);
        expect(leave).toHaveBeenCalledWith(area);
        expect(removeArea).toHaveBeenCalledWith(area.id);
    });
});
