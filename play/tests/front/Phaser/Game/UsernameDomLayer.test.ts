// @vitest-environment jsdom
import * as Phaser from "phaser";
import { describe, expect, it, vi } from "vitest";
import { UsernameDomLayer } from "../../../../src/front/Phaser/Game/UsernameDomLayer";
import type { GameScene } from "../../../../src/front/Phaser/Game/GameScene";

function createLayer() {
    const captured: { container?: HTMLDivElement } = {};
    const domElement = { setOrigin: () => domElement, setDepth: () => domElement, destroy: vi.fn() };
    const events = new Phaser.Events.EventEmitter();
    const scene = {
        add: {
            dom: (_x: number, _y: number, element: HTMLDivElement) => {
                captured.container = element;
                return domElement;
            },
        },
        events,
    } as unknown as GameScene;
    const layer = new UsernameDomLayer(scene);
    const probe = captured.container?.firstElementChild;
    if (!(probe instanceof HTMLDivElement)) {
        throw new Error("Scale probe not found");
    }
    const measure = vi.spyOn(probe, "getBoundingClientRect").mockReturnValue({ width: 200 } as DOMRect);
    return { layer, events, measure };
}

describe("UsernameDomLayer", () => {
    it("measures the ancestor scale only at render time, once per invalidation", () => {
        const { layer, events, measure } = createLayer();

        // Reading never measures: a username built from a timer must not force a layout.
        expect(layer.getAncestorScale()).toBe(1);
        expect(measure).not.toHaveBeenCalled();

        events.emit(Phaser.Scenes.Events.RENDER);
        expect(layer.getAncestorScale()).toBe(2);

        // Adding a username does not change the scale: no re-measure.
        layer.addUsername(document.createElement("div"));
        events.emit(Phaser.Scenes.Events.RENDER);
        expect(measure).toHaveBeenCalledTimes(1);

        layer.invalidateAncestorScale();
        expect(layer.getAncestorScale()).toBe(2);
        events.emit(Phaser.Scenes.Events.RENDER);
        events.emit(Phaser.Scenes.Events.RENDER);
        expect(measure).toHaveBeenCalledTimes(2);

        layer.destroy();
        expect(events.listenerCount(Phaser.Scenes.Events.RENDER)).toBe(0);
    });

    it("runs each scheduled callback once at the next render, after measuring the ancestor scale", () => {
        const { layer, events } = createLayer();
        const scalesSeen: number[] = [];
        const move = vi.fn(() => scalesSeen.push(layer.getAncestorScale()));
        const restyle = vi.fn();

        layer.runAtNextRender(move);
        layer.runAtNextRender(move);
        layer.runAtNextRender(restyle);
        expect(move).not.toHaveBeenCalled();
        expect(events.listenerCount(Phaser.Scenes.Events.RENDER)).toBe(1);

        events.emit(Phaser.Scenes.Events.RENDER);
        expect(move).toHaveBeenCalledTimes(1);
        expect(restyle).toHaveBeenCalledTimes(1);
        expect(scalesSeen).toEqual([2]);

        events.emit(Phaser.Scenes.Events.RENDER);
        expect(move).toHaveBeenCalledTimes(1);

        layer.runAtNextRender(move);
        layer.destroy();
        events.emit(Phaser.Scenes.Events.RENDER);
        expect(move).toHaveBeenCalledTimes(1);
    });
});
