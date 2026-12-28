import type { MatrixRoomPropertyData } from "@workadventure/map-editor";
import { get } from "svelte/store";
import { type ChatRoom, hasChatRoomMembershipManagement } from "../../../Chat/Connection/ChatConnection";
import { navChat } from "../../../Chat/Stores/ChatStore";
import { selectedRoomStore } from "../../../Chat/Stores/SelectRoomStore";
import { chatVisibilityStore, chatZoneLiveStore } from "../../../Stores/ChatStore";
import { userIsConnected } from "../../../Stores/MenuStore";
import { gameManager } from "../GameManager";
import type { GameScene } from "../GameScene";
import type { AreaPropertyHandler } from "./AreaPropertyHandler";

/** The player is in the chat room of the area while they are in it. */
export class MatrixRoomPropertyHandler implements AreaPropertyHandler<MatrixRoomPropertyData> {
    /**
     * The Matrix rooms of the chat areas the player is in, each with a token for the latest entry. Entering one waits
     * for the chat connection, then for the server: once it is done, an entry whose token is no longer the current one
     * belongs to a player who left the area (or left and came back) in the meantime.
     */
    private enteredMatrixRoomIds = new Map<string, symbol>();

    constructor(private readonly scene: GameScene) {}

    public onEnter(property: MatrixRoomPropertyData): void {
        const isConnected = get(userIsConnected);
        const matrixRoomId = property.serverData?.matrixRoomId;
        if (this.scene.connection && matrixRoomId && isConnected) {
            const entry = Symbol(matrixRoomId);
            this.enteredMatrixRoomIds.set(matrixRoomId, entry);
            // The map does not wait for the chat connection, so the player can be inside the area (they can even
            // spawn there) before the server knows their Matrix id, which it needs to invite them into the room.
            this.scene.chatIdSentDeferred.promise
                .then(() => {
                    if (this.enteredMatrixRoomIds.get(matrixRoomId) !== entry) {
                        // The player left the area in the meantime (if they came back, that newer entry joins).
                        return undefined;
                    }
                    const connection = this.scene.connection;
                    if (!connection) {
                        throw new Error("Failed to join room : the connection is closed");
                    }
                    return connection
                        .queryEnterChatRoomArea(matrixRoomId)
                        .then(() => gameManager.getChatConnection())
                        .then((chatConnection) => chatConnection.joinRoom(matrixRoomId));
                })
                .then(async (room: ChatRoom | undefined) => {
                    if (!room) return;
                    const currentEntry = this.enteredMatrixRoomIds.get(matrixRoomId);
                    if (currentEntry !== entry) {
                        // The player left while the room was being joined, too late for the leave to find the room:
                        // undo the join. If they came back since, that newer entry takes care of the room.
                        if (!currentEntry && hasChatRoomMembershipManagement(room)) await room.leaveRoom();
                        return;
                    }
                    selectedRoomStore.set(room);
                    navChat.switchToChat();
                    chatZoneLiveStore.set(true);
                    if (property.shouldOpenAutomatically) chatVisibilityStore.set(true);
                })
                .catch((error) => {
                    console.error("Failed to join the chat room of the area", error);
                });
            return;
        }

        if (!isConnected && property.shouldOpenAutomatically) {
            chatVisibilityStore.set(true);
        }
    }

    public onLeave(property: MatrixRoomPropertyData): void {
        if (property.serverData?.matrixRoomId) {
            this.enteredMatrixRoomIds.delete(property.serverData.matrixRoomId);
        }
        if (!get(userIsConnected)) {
            chatVisibilityStore.set(false);
            return;
        }

        const actualRoom = get(selectedRoomStore);
        const chatVisibility = get(chatVisibilityStore);

        if (actualRoom?.id === property.serverData?.matrixRoomId && chatVisibility) {
            chatVisibilityStore.set(false);
            selectedRoomStore.set(undefined);
        }
        chatZoneLiveStore.set(false);

        gameManager
            .getChatConnection()
            .then((chatConnection) =>
                get(chatConnection.rooms)
                    .find((room) => room.id === property.serverData?.matrixRoomId)
                    ?.leaveRoom(),
            )
            .catch((error) => console.error(error));

        if (this.scene.connection && property.serverData?.matrixRoomId) {
            this.scene.connection.emitLeaveChatRoomArea(property.serverData.matrixRoomId);
        }
    }
}
