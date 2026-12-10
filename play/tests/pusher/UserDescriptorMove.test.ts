import { describe, expect, it } from "vitest";
import { AvailabilityStatus, PositionMessage_Direction, type UserJoinedZoneMessage } from "@workadventure/messages";
import { UserDescriptor } from "../../src/pusher/models/Zone";

function createUser(): UserDescriptor {
    return UserDescriptor.createFromUserJoinedZoneMessage({
        userId: 7,
        userUuid: "uuid-7",
        name: "Alice",
        characterTextures: [],
        position: { x: 10, y: 20, direction: PositionMessage_Direction.DOWN, moving: false },
        availabilityStatus: AvailabilityStatus.ONLINE,
        visitCardUrl: "",
        variables: {},
        hasOutline: false,
        outlineColor: 0,
    } as unknown as UserJoinedZoneMessage);
}

describe("UserDescriptor.toUserMovedSubMessage", () => {
    it("gives every listener the same message for a given position", () => {
        const user = createUser();

        expect(user.toUserMovedSubMessage()).toBe(user.toUserMovedSubMessage());
    });

    it("builds a new message with the new position after a move", () => {
        const user = createUser();
        const before = user.toUserMovedSubMessage();

        const position = { x: 30, y: 40, direction: PositionMessage_Direction.LEFT, moving: true };
        user.update({ userId: 7, position });
        const after = user.toUserMovedSubMessage();

        expect(after).not.toBe(before);
        expect(after).toEqual({
            message: { $case: "userMovedMessage", userMovedMessage: { userId: 7, position } },
        });
        expect(before.message?.$case === "userMovedMessage" && before.message.userMovedMessage.position).toEqual({
            x: 10,
            y: 20,
            direction: PositionMessage_Direction.DOWN,
            moving: false,
        });
    });
});
