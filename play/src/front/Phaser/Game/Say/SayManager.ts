import { SayMessageType } from "@workadventure/messages";
import type { RoomConnection } from "../../../Connection/RoomConnection";
import type { Player } from "../../Player/Player";
import { hasMovedEventName } from "../../Player/Player";
import type { HasPlayerMovedInterface } from "../../../Api/Events/HasPlayerMovedInterface";

let lastSayPopupCloseDate: number | undefined = undefined;

export function popupJustClosed(): void {
    lastSayPopupCloseDate = Date.now();
}

export function isPopupJustClosed(): boolean {
    if (lastSayPopupCloseDate) {
        const timeSinceLastClose = Date.now() - lastSayPopupCloseDate;
        return timeSinceLastClose < 500;
    }
    return false;
}

export class SayManager {
    private bubbleDestroyTimeout: ReturnType<typeof setTimeout> | undefined = undefined;

    public constructor(
        private roomConnection: RoomConnection,
        private currentPlayer: Player,
    ) {}

    public say(text: string, type: SayMessageType, duration?: number): void {
        this.close();
        this.currentPlayer.say(text, type);
        this.roomConnection.emitPlayerSayMessage({ message: text, type });
        if (!text) return;

        if (type === SayMessageType.ThinkingCloud) {
            this.currentPlayer.on(hasMovedEventName, this.cancelThoughtOnMovement);
        }
        if (duration) {
            this.bubbleDestroyTimeout = setTimeout(() => this.say("", type), duration);
        }
    }

    private readonly cancelThoughtOnMovement = (event: HasPlayerMovedInterface): void => {
        if (event.moving) this.say("", SayMessageType.ThinkingCloud);
    };

    public close(): void {
        this.currentPlayer.off(hasMovedEventName, this.cancelThoughtOnMovement);
        clearTimeout(this.bubbleDestroyTimeout);
        this.bubbleDestroyTimeout = undefined;
    }
}
