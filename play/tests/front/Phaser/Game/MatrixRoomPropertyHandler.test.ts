import { writable } from "svelte/store";
import { expect, it, vi } from "vitest";
import type { GameScene } from "../../../../src/front/Phaser/Game/GameScene";
import { MatrixRoomPropertyHandler } from "../../../../src/front/Phaser/Game/PropertyHandlers/MatrixRoomPropertyHandler";

const chat = vi.hoisted(() => ({ joinRoom: vi.fn(), leaveRoom: vi.fn() }));
vi.mock("../../../../src/front/Phaser/Game/GameManager", () => ({
    gameManager: {
        getChatConnection: () =>
            Promise.resolve({
                joinRoom: chat.joinRoom,
                rooms: writable([{ id: "!area:d", leaveRoom: chat.leaveRoom }]),
            }),
    },
}));
vi.mock("../../../../src/front/Chat/Stores/ChatStore", () => ({ navChat: { switchToChat: vi.fn() } }));
vi.mock("../../../../src/front/Chat/Stores/SelectRoomStore", () => ({ selectedRoomStore: writable(undefined) }));
vi.mock("../../../../src/front/Stores/MenuStore", () => ({ userIsConnected: writable(true) }));
vi.mock("../../../../src/front/Stores/ChatStore", () => ({
    chatVisibilityStore: writable(false),
    chatZoneLiveStore: writable(false),
}));

it("leaves through the server and ignores an area invitation that arrives after exit", async () => {
    let answer!: () => void;
    const pending = new Promise<void>((resolve) => {
        answer = resolve;
    });
    const connection = { queryEnterChatRoomArea: vi.fn(() => pending), emitLeaveChatRoomArea: vi.fn() };
    const scene = { connection, chatIdSentDeferred: { promise: Promise.resolve() } } as unknown as GameScene;
    const handler = new MatrixRoomPropertyHandler(scene);
    const property = {
        type: "matrixRoomPropertyData" as const,
        id: "area",
        displayName: "Area",
        serverData: { matrixRoomId: "!area:d" },
        shouldOpenAutomatically: true,
    };
    handler.onEnter(property);
    await vi.waitFor(() => expect(connection.queryEnterChatRoomArea).toHaveBeenCalledOnce());
    handler.onLeave(property);
    answer();
    await new Promise<void>((resolve) => {
        setTimeout(resolve, 0);
    });
    expect(connection.emitLeaveChatRoomArea).toHaveBeenCalledExactlyOnceWith("!area:d");
    expect(chat.leaveRoom).not.toHaveBeenCalled();
    expect(chat.joinRoom).not.toHaveBeenCalled();
});
