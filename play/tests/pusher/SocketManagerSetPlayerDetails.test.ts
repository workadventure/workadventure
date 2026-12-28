import { describe, expect, it, vi } from "vitest";
import { mock } from "vitest-mock-extended";
import { AvailabilityStatus, FilterType, SetPlayerDetailsMessage } from "@workadventure/messages";

vi.mock("../../src/pusher/enums/EnvironmentVariable", () => import("./mocks/pusherEnvironmentVariableMock"));

import { EventProcessor } from "../../src/pusher/models/EventProcessor";
import { Space } from "../../src/pusher/models/Space";
import type { SpaceConnectionInterface } from "../../src/pusher/models/SpaceConnection";
import { SocketManager } from "../../src/pusher/services/SocketManager";
import type { PusherWebSocket } from "../../src/pusher/services/PusherWebSocket";

describe("SocketManager.handleSetPlayerDetails", () => {
    it.each([
        { property: "cameraState", visible: true },
        { property: "microphoneState", visible: true },
        { property: "screenSharingState", visible: true },
        { property: "showVoiceIndicator", visible: true },
        { property: "chatID", visible: false },
    ])("scopes voice snapshots and changes to spaces requesting $property", async ({ property, visible }) => {
        const socketData = {
            name: "Alice",
            spaceUserId: "alice_1",
            availabilityStatus: AvailabilityStatus.ONLINE,
            spaces: new Set<string>(),
            backConnection: { write: vi.fn() },
        };
        const client = mock<PusherWebSocket>({ getUserData: vi.fn().mockReturnValue(socketData) });
        const manager = new SocketManager();
        const start = SetPlayerDetailsMessage.fromPartial({ showVoiceIndicator: true });
        const stop = SetPlayerDetailsMessage.fromPartial({ showVoiceIndicator: false });
        const away = SetPlayerDetailsMessage.fromPartial({ availabilityStatus: AvailabilityStatus.AWAY });
        const join = async (name: string, speaking: boolean) => {
            const space = new Space(
                name,
                name,
                new EventProcessor(),
                FilterType.ALL_USERS,
                vi.fn(),
                mock<SpaceConnectionInterface>(),
                "world",
                [property],
            );
            const send = vi.spyOn(space.query, "send").mockResolvedValue({
                $case: "addSpaceUserAnswer",
                addSpaceUserAnswer: { spaceName: name, spaceUserId: socketData.spaceUserId },
            });
            await space.forwarder.registerUser(client, FilterType.ALL_USERS);
            expect(send.mock.calls[0][0]).toMatchObject({
                addSpaceUserQuery: {
                    user: { showVoiceIndicator: speaking, availabilityStatus: AvailabilityStatus.AWAY },
                },
            });
            return space;
        };

        await manager.handleSetPlayerDetails(client, start);
        await manager.handleSetPlayerDetails(client, away);
        const first = await join("first", visible);
        const update = first.applyAndGetUpdatedFieldsForUserFromSetPlayerDetails(client, stop);
        expect(update?.changedFields).toEqual(visible ? ["showVoiceIndicator"] : undefined);
        expect(first.applyAndGetUpdatedFieldsForUserFromSetPlayerDetails(client, stop)).toBeNull();
        const mixed = SetPlayerDetailsMessage.fromPartial({ showVoiceIndicator: true, chatID: "alice" });
        const change = first.applyAndGetUpdatedFieldsForUserFromSetPlayerDetails(client, mixed);
        expect(change?.changedFields).toEqual(visible ? ["chatID", "showVoiceIndicator"] : ["chatID"]);
        expect(change?.partialSpaceUser.showVoiceIndicator).toBe(visible);

        socketData.spaces.delete("first");
        await manager.handleSetPlayerDetails(client, stop);
        await join("second", false);
    });

    it("keeps the latest status for the spaces the user joins later", async () => {
        const socketData = {
            availabilityStatus: AvailabilityStatus.ONLINE,
            spaces: new Set<string>(),
            backConnection: { write: vi.fn() },
        };
        const client = mock<PusherWebSocket>({ getUserData: vi.fn().mockReturnValue(socketData) });
        const manager = new SocketManager();

        await manager.handleSetPlayerDetails(
            client,
            SetPlayerDetailsMessage.fromPartial({ availabilityStatus: AvailabilityStatus.AWAY }),
        );
        expect(socketData.availabilityStatus).toBe(AvailabilityStatus.AWAY);

        // A message that only changes another detail leaves the status alone.
        await manager.handleSetPlayerDetails(client, SetPlayerDetailsMessage.fromPartial({ showVoiceIndicator: true }));
        expect(socketData.availabilityStatus).toBe(AvailabilityStatus.AWAY);
    });
});
