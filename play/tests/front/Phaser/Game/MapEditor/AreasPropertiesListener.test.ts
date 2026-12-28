// @vitest-environment jsdom
import { get } from "svelte/store";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as Sentry from "@sentry/svelte";
import type { AreaData, AreaDataProperty } from "@workadventure/map-editor";
import { AbortError } from "@workadventure/shared-utils/src/Abort/AbortError";
import type { GameScene } from "../../../../../src/front/Phaser/Game/GameScene";
import type { ProximityChatRoom } from "../../../../../src/front/Chat/Connection/Proximity/ProximityChatRoom";
import type { ProximityChatRoomManager } from "../../../../../src/front/Chat/Connection/Proximity/ProximityChatRoomManager";
import type { SpaceInterface } from "../../../../../src/front/Space/SpaceInterface";
import { AreasPropertiesListener } from "../../../../../src/front/Phaser/Game/MapEditor/AreasPropertiesListener";
import { isListenerStore, isSpeakerStore } from "../../../../../src/front/Stores/MediaStore";

vi.mock("@sentry/svelte", () => ({ captureException: vi.fn() }));
// The real one pulls in the whole game (scene, chat, media) through import cycles.
vi.mock("../../../../../src/front/Phaser/Game/GameManager", () => ({ gameManager: {} }));

function createArea(id: string, properties: AreaDataProperty[]): AreaData {
    return { id, name: "", x: 0, y: 0, width: 32, height: 32, visible: true, properties };
}

const podium = createArea("podium", [
    { id: "speaker", type: "speakerMegaphone", name: "Podium", chatEnabled: false, seeAttendees: false },
]);
const audience = createArea("audience", [
    {
        id: "listener",
        type: "listenerMegaphone",
        speakerZoneName: "podium",
        chatEnabled: false,
        allowTalking: false,
        raiseHandEnabled: true,
    },
]);

/**
 * `ignoreSignal` stands for a join that completes even though the area was left in the meantime, like a join
 * that finds the room already in the space.
 */
function givenAnAreasPropertiesListener({ ignoreSignal }: { ignoreSignal: boolean }) {
    const startStreaming = vi.fn();
    const startListenerStreaming = vi.fn();
    const space = { startStreaming, startListenerStreaming } as unknown as SpaceInterface;
    const room = { getCurrentSpace: () => space } as unknown as ProximityChatRoom;
    const pendingJoins: (() => void)[] = [];

    const proximityChatRoomManager = {
        joinSpace: vi.fn(
            (...[, , , , , , signal]: Parameters<ProximityChatRoomManager["joinSpace"]>) =>
                new Promise<ProximityChatRoom>((resolve, reject) => {
                    pendingJoins.push(() => resolve(room));
                    if (!ignoreSignal) {
                        signal?.addEventListener("abort", () => reject(new AbortError()), { once: true });
                    }
                }),
        ),
        leaveSpace: vi.fn(() => Promise.resolve()),
        resolveTargetRoom: vi.fn(() => undefined),
    };

    const scene = {
        landingAreas: [],
        proximityChatRoomManager,
        getGameMap: () => ({
            getWamFile: () => ({
                getGameMapAreas: () => ({
                    getAreas: () => new Map([podium, audience].map((area) => [area.id, area])),
                }),
            }),
        }),
    } as unknown as GameScene;

    return {
        listener: new AreasPropertiesListener(scene),
        startStreaming,
        startListenerStreaming,
        completePendingJoins: () => pendingJoins.forEach((complete) => complete()),
    };
}

const flushPromises = () => new Promise(setImmediate);

describe("AreasPropertiesListener", () => {
    afterEach(() => {
        isListenerStore.set(false);
        isSpeakerStore.set(false);
        vi.restoreAllMocks();
        vi.clearAllMocks();
    });

    describe("megaphone areas left before their space is joined", () => {
        it.each([false, true])(
            "does not stay a listener after leaving the audience area (join ignores the signal: %s)",
            async (ignoreSignal) => {
                const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
                const { listener, startListenerStreaming, completePendingJoins } = givenAnAreasPropertiesListener({
                    ignoreSignal,
                });

                listener.onEnterAreasHandler([audience]);
                listener.onLeaveAreasHandler([audience]);
                await flushPromises();
                completePendingJoins();
                await flushPromises();

                expect(get(isListenerStore)).toBe(false);
                expect(startListenerStreaming).not.toHaveBeenCalled();
                expect(consoleError).not.toHaveBeenCalled();
                expect(Sentry.captureException).not.toHaveBeenCalled();
            },
        );

        it.each([false, true])(
            "does not stay a speaker after leaving the podium (join ignores the signal: %s)",
            async (ignoreSignal) => {
                const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
                const { listener, startStreaming, completePendingJoins } = givenAnAreasPropertiesListener({
                    ignoreSignal,
                });

                listener.onEnterAreasHandler([podium]);
                listener.onLeaveAreasHandler([podium]);
                await flushPromises();
                completePendingJoins();
                await flushPromises();

                expect(get(isSpeakerStore)).toBe(false);
                expect(startStreaming).not.toHaveBeenCalled();
                expect(consoleError).not.toHaveBeenCalled();
                expect(Sentry.captureException).not.toHaveBeenCalled();
            },
        );

        it("becomes a listener once the space of the audience area it stays in is joined", async () => {
            const { listener, completePendingJoins } = givenAnAreasPropertiesListener({ ignoreSignal: false });

            listener.onEnterAreasHandler([audience]);
            completePendingJoins();
            await flushPromises();

            expect(get(isListenerStore)).toBe(true);
        });
    });
});
