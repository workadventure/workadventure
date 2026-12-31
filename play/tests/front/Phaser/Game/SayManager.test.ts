import { EventEmitter } from "node:events";
import { SayMessageType } from "@workadventure/messages";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RoomConnection } from "../../../../src/front/Connection/RoomConnection";
import { SayManager } from "../../../../src/front/Phaser/Game/Say/SayManager";
import type { Player } from "../../../../src/front/Phaser/Player/Player";

vi.mock("../../../../src/front/Phaser/Player/Player", () => ({ hasMovedEventName: "hasMoved" }));

function setup() {
    const player = Object.assign(new EventEmitter(), { say: vi.fn() });
    const connection = { emitPlayerSayMessage: vi.fn() };
    const manager = new SayManager(connection as unknown as RoomConnection, player as unknown as Player);
    return { player, manager, send: connection.emitPlayerSayMessage };
}

describe("SayManager", () => {
    beforeEach(() => {
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it("keeps replacement speech until its own deadline", () => {
        const { manager, player, send } = setup();
        manager.say("First", SayMessageType.ThinkingCloud, 1000);
        manager.say("Second", SayMessageType.SpeechBubble, 5000);
        player.emit("hasMoved", { moving: true });
        vi.advanceTimersByTime(4999);
        expect(player.say).toHaveBeenCalledTimes(2);
        expect(send).toHaveBeenCalledTimes(2);
        vi.advanceTimersByTime(1);
        expect(player.say).toHaveBeenLastCalledWith("", SayMessageType.SpeechBubble);
        expect(send).toHaveBeenLastCalledWith({ message: "", type: SayMessageType.SpeechBubble });
    });

    it("clears only the current thought once when walking starts", () => {
        const { manager, player, send } = setup();
        manager.say("First", SayMessageType.ThinkingCloud);
        manager.say("Second", SayMessageType.ThinkingCloud);
        player.emit("hasMoved", { moving: false });
        expect(send).toHaveBeenCalledTimes(2);
        player.emit("hasMoved", { moving: true });
        player.emit("hasMoved", { moving: true });
        expect(send).toHaveBeenCalledTimes(3);
        expect(send).toHaveBeenLastCalledWith({ message: "", type: SayMessageType.ThinkingCloud });
    });

    it("detaches the movement listener on expiry and shutdown", () => {
        const { manager, player, send } = setup();
        manager.say("First", SayMessageType.ThinkingCloud, 1000);
        vi.advanceTimersByTime(1000);
        expect(player.listenerCount("hasMoved")).toBe(0);
        manager.say("Second", SayMessageType.ThinkingCloud, 1000);
        manager.close();
        expect(player.listenerCount("hasMoved")).toBe(0);
        vi.advanceTimersByTime(1000);
        expect(send).toHaveBeenCalledTimes(3);
    });
});
