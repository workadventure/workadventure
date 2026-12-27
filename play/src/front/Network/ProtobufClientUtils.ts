import { PositionMessage_Direction } from "@workadventure/messages";

export interface MucRoomDefinition {
    name: string;
    url: string;
    type: string;
}

export class ProtobufClientUtils {
    /** The direction a character faces when looking along (dx, dy): the dominant axis wins, vertical on a tie. */
    public static directionFromDelta(dx: number, dy: number): PositionMessage_Direction {
        if (Math.abs(dx) > Math.abs(dy)) {
            return dx < 0 ? PositionMessage_Direction.LEFT : PositionMessage_Direction.RIGHT;
        }
        return dy < 0 ? PositionMessage_Direction.UP : PositionMessage_Direction.DOWN;
    }

    public static toDirectionString(direction: PositionMessage_Direction): "up" | "down" | "left" | "right" {
        switch (direction) {
            case PositionMessage_Direction.UP:
                return "up";
            case PositionMessage_Direction.DOWN:
                return "down";
            case PositionMessage_Direction.LEFT:
                return "left";
            case PositionMessage_Direction.RIGHT:
                return "right";
            default:
                throw new Error("Unexpected direction");
        }
    }
}
