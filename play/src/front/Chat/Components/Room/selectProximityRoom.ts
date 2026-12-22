import { gameManager } from "../../../Phaser/Game/GameManager";
import type { ChatConversation } from "../../Connection/ChatConnection";
import { ProximityChatRoom } from "../../Connection/Proximity/ProximityChatRoom";
import { selectedRoomStore } from "../../Stores/SelectRoomStore";

export function selectProximityRoom(room: ProximityChatRoom): void {
    selectedRoomStore.set(room);
    gameManager.getCurrentGameScene().proximityChatRoomManager.selectRoom(room);
    room.setTimelineAsRead();
}

/** Opens a conversation picked from a list of unread ones. */
export function openConversation(conversation: ChatConversation): void {
    if (conversation instanceof ProximityChatRoom) {
        selectProximityRoom(conversation);
    } else {
        selectedRoomStore.set(conversation);
    }
}
