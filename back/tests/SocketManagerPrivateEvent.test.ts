import { afterEach, describe, expect, it, vi } from "vitest";
import type { PrivateEvent } from "@workadventure/messages";
import type { Space } from "../src/Model/Space";
import type { SpacesWatcher } from "../src/Model/SpacesWatcher";
import { socketManager } from "../src/Services/SocketManager";

const SPACE = "world.space";

describe("SocketManager.handlePrivateEvent", () => {
    const spaces = (socketManager as unknown as { spaces: Map<string, Space> }).spaces;

    afterEach(() => {
        spaces.delete(SPACE);
        vi.restoreAllMocks();
    });

    const send = (event: NonNullable<PrivateEvent["spaceEvent"]>["event"]) => {
        const dispatchPrivateEvent = vi.fn();
        spaces.set(SPACE, { dispatchPrivateEvent } as unknown as Space);
        socketManager.handlePrivateEvent({} as SpacesWatcher, {
            spaceName: SPACE,
            senderUserId: "attacker",
            receiverUserId: "victim",
            spaceEvent: { event },
        });
        return dispatchPrivateEvent;
    };

    it("drops the audio capture orders a client sends to another member", () => {
        vi.spyOn(console, "warn").mockImplementation(() => undefined);
        expect(
            send({
                $case: "audioCaptureStartMessage",
                audioCaptureStartMessage: {
                    gatewayUrl: "wss://attacker.example",
                    trackId: "track",
                    token: "token",
                    vad: true,
                },
            }),
        ).not.toHaveBeenCalled();
        expect(
            send({ $case: "audioCaptureStopMessage", audioCaptureStopMessage: { trackId: "track" } }),
        ).not.toHaveBeenCalled();
    });

    it("still forwards the other private events", () => {
        expect(send({ $case: "blockUserMessage", blockUserMessage: {} })).toHaveBeenCalledOnce();
    });
});
