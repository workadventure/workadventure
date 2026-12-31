// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { localUserStore } from "../../../../src/front/Connection/LocalUserStore";
import { PlayerVariablesManager } from "../../../../src/front/Phaser/Game/PlayerVariablesManager";

const iframeListener = vi.hoisted(() => ({
    registerAnswerer: vi.fn(),
    correctPlayerVariable: vi.fn(),
    unregisterAnswerer: vi.fn(),
    dispatchPlayerVariableToOtherIframes: vi.fn(),
}));
vi.mock("@workadventure/messages", () => ({ SetPlayerVariableMessage_Scope: { ROOM: 0, WORLD: 1 } }));
vi.mock("../../../../src/front/Api/IframeListener", () => ({ iframeListener }));
vi.mock("../../../../src/front/Connection/RoomConnection", () => ({
    RoomConnection: { unserializeVariable: (raw: string) => (raw ? JSON.parse(raw) : undefined) },
}));
vi.mock("../../../../src/front/Stores/Utils/emojiSchema", () => ({ arrayEmoji: {} }));
vi.mock("../../../../src/front/Rules/StatusRules/StatusFactory/RequestedStatusFactory", () => ({
    requestedStatusFactory: {},
}));
vi.mock("../../../../src/front/Stores/ChatStore", () => ({ INITIAL_SIDEBAR_WIDTH: 320 }));
vi.mock("../../../../src/front/Api/Desktop/desktopCanNotify", () => ({ desktopCanNotify: vi.fn() }));
vi.mock("../../../../src/front/Connection/LocalUserUtils", () => ({
    areCharacterTexturesValid: vi.fn(),
    isUserNameValid: vi.fn(),
}));

describe("player variable scopes", () => {
    const emitPlayerSetVariable = vi.fn();
    function join(world: string | undefined) {
        return new PlayerVariablesManager({ emitPlayerSetVariable }, new Map(), "room", world);
    }

    beforeEach(() => {
        vi.clearAllMocks();
        localStorage.clear();
    });
    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("never broadcasts a shadowed public value when restoring a guest", () => {
        localUserStore.setUserProperty("badge", 7, "world", true, undefined);
        localUserStore.setUserProperty("expired", 1, "room", true, Date.now() - 1);
        localUserStore.setUserProperty("badge", "private:badge", "room", false, undefined);
        const player = join("world");
        expect(player.variables.get("badge")).toBe("private:badge");
        expect(player.variables.has("expired")).toBe(false);
        expect(emitPlayerSetVariable).not.toHaveBeenCalled();
        player.setVariableFromApp("badge", 8, { scope: "world", public: true });
        expect(player.variables.get("badge")).toBe("private:badge");
        expect(emitPlayerSetVariable).not.toHaveBeenCalled();
        player.setVariableFromApp("badge", undefined, { scope: "room" });
        expect(player.variables.get("badge")).toBe(8);
        expect(emitPlayerSetVariable).toHaveBeenNthCalledWith(1, {
            key: "badge",
            value: 8,
            scope: "world",
            public: true,
            persist: false,
        });
    });

    it("restores just the public room override and respects equal-value privacy changes", () => {
        localUserStore.setUserProperty("badge", 7, "world", true, undefined);
        localUserStore.setUserProperty("badge", 3, "room", true, undefined);
        const player = join("world");
        expect(emitPlayerSetVariable).toHaveBeenCalledTimes(1);
        expect(emitPlayerSetVariable).toHaveBeenCalledWith({
            key: "badge",
            value: 3,
            scope: "room",
            public: true,
            persist: false,
        });
        player.setVariableFromApp("badge", 3, { scope: "room", public: false });
        expect(localUserStore.getAllUserProperties("room").get("badge")).toEqual({ value: 3, isPublic: false });
        expect(emitPlayerSetVariable).toHaveBeenLastCalledWith({
            key: "badge",
            value: 3,
            scope: "room",
            public: false,
            persist: true,
        });
        expect(iframeListener.dispatchPlayerVariableToOtherIframes).not.toHaveBeenCalled();
    });

    it("clears stale public world data before deleting a room override", () => {
        const player = join("world");
        player.setVariableFromApp("badge", 7, { scope: "world", public: true });
        player.setVariableFromApp("badge", 3, { scope: "room", public: true });
        player.setVariableFromApp("badge", 8, { scope: "world", public: false });
        emitPlayerSetVariable.mockClear();
        player.setVariableFromApp("badge", undefined, { scope: "room" });
        expect(emitPlayerSetVariable.mock.calls).toEqual([
            [{ key: "badge", scope: "world", value: undefined, public: false, persist: false }],
            [{ key: "badge", scope: "room", value: undefined, public: false, persist: true }],
        ]);
        expect(player.variables.get("badge")).toBe(8);
    });

    it("uses room storage without a world and expires zero TTL immediately", () => {
        const player = join(undefined);
        player.setVariableFromApp("a", 1);
        expect(localUserStore.getAllUserProperties("room").get("a")?.value).toBe(1);
        localUserStore.setUserProperty("b", 2, "room", true, Date.now());
        expect(localUserStore.getAllUserProperties("room").has("b")).toBe(false);
    });

    it("corrects only the initiating script when a room override hides its optimistic write", () => {
        localUserStore.setUserProperty("badge", 3, "room", false, undefined);
        join("world");
        const save = iframeListener.registerAnswerer.mock.calls[0][1];
        save({ key: "badge", value: 7, public: true, persist: true, scope: "world" }, window);
        expect(iframeListener.correctPlayerVariable).toHaveBeenCalledWith(window, "badge", 3);
        expect(iframeListener.dispatchPlayerVariableToOtherIframes).not.toHaveBeenCalled();
        save({ key: "badge", value: undefined, public: false, persist: true, scope: "room" }, window);
        expect(iframeListener.correctPlayerVariable).toHaveBeenLastCalledWith(window, "badge", 7);
        expect(iframeListener.dispatchPlayerVariableToOtherIframes).toHaveBeenCalledWith("badge", 7, window);
    });

    it("sends a persisted world update past a room override local to the writing tab", () => {
        localUserStore.setUserProperty("badge", 7, "world", true, undefined);
        const author = join("world");
        const sibling = join("world");
        author.setVariableFromApp("badge", 3, { scope: "room", public: true, persist: false });
        emitPlayerSetVariable.mockClear();

        author.setVariableFromApp("badge", 8, { scope: "world", public: true });
        expect(author.variables.get("badge")).toBe(3);
        expect(emitPlayerSetVariable.mock.calls).toEqual([
            [{ key: "badge", value: 8, public: true, persist: true, scope: "world" }],
        ]);
        sibling.updateVariable({ name: "badge", value: "8", scope: 1, public: true, persist: true, ttl: undefined });
        expect(sibling.variables.get("badge")).toBe(8);

        author.setVariableFromApp("badge", undefined, { scope: "room", persist: false });
        expect(author.variables.get("badge")).toBe(8);
    });

    it("keeps a public world write hidden when a temporary value covers a saved private room value", () => {
        localUserStore.setUserProperty("badge", 3, "room", false, undefined);
        const author = join("world");
        author.setVariableFromApp("badge", 4, { scope: "room", persist: false });
        emitPlayerSetVariable.mockClear();
        author.setVariableFromApp("badge", 8, { scope: "world", public: true });
        expect(author.variables.get("badge")).toBe(4);
        expect(emitPlayerSetVariable).not.toHaveBeenCalled();
    });

    it("retains a transient guest override across another tab's persisted world write", () => {
        const player = join("world");
        player.setVariableFromApp("badge", 3, { scope: "room", persist: false });
        emitPlayerSetVariable.mockClear();
        player.updateVariable({ name: "badge", value: "7", scope: 1, public: true, persist: true, ttl: undefined });
        expect(player.variables.get("badge")).toBe(3);
        player.updateVariable({ name: "badge", value: "", scope: 0, public: false, persist: true, ttl: undefined });
        expect(player.variables.get("badge")).toBe(7);
        expect(emitPlayerSetVariable).toHaveBeenCalledTimes(1);
        expect(emitPlayerSetVariable).toHaveBeenCalledWith({
            key: "badge",
            value: 7,
            public: true,
            persist: false,
            scope: "world",
        });
    });

    it.each([true, false])("restores a sibling tab's own world fallback with public=%s", (isPublic) => {
        localUserStore.setUserProperty("badge", 7, "world", isPublic, undefined);
        localUserStore.setUserProperty("badge", 3, "room", true, undefined);
        const player = join("world");
        emitPlayerSetVariable.mockClear();

        const deletion = { name: "badge", value: "", scope: 0, public: false, persist: true, ttl: undefined };
        player.updateVariable(deletion);
        player.updateVariable(deletion);
        expect(player.variables.get("badge")).toBe(7);
        expect(emitPlayerSetVariable.mock.calls).toEqual([
            [{ key: "badge", value: isPublic ? 7 : undefined, public: isPublic, persist: false, scope: "world" }],
        ]);
    });

    it.each([8, undefined])(
        "refreshes a hidden persisted world value of %s before revealing it in both tabs",
        (value) => {
            localUserStore.setUserProperty("badge", 7, "world", true, undefined);
            localUserStore.setUserProperty("badge", 3, "room", true, undefined);
            const author = join("world");
            const sibling = join("world");
            author.setVariableFromApp("badge", value, { scope: "world", public: false });
            expect(sibling.variables.get("badge")).toBe(3);
            emitPlayerSetVariable.mockClear();

            author.setVariableFromApp("badge", undefined, { scope: "room" });
            sibling.updateVariable({
                name: "badge",
                value: "",
                scope: 0,
                public: false,
                persist: true,
                ttl: undefined,
            });
            expect(author.variables.get("badge")).toBe(value);
            expect(sibling.variables.get("badge")).toBe(value);
            expect(emitPlayerSetVariable.mock.calls.some(([event]) => event.public)).toBe(false);
        },
    );

    it("does not republish a world value that expired behind a room override", () => {
        localUserStore.setUserProperty("badge", 7, "world", true, undefined);
        localUserStore.setUserProperty("badge", 3, "room", true, undefined);
        const player = join("world");
        localUserStore.setUserProperty("badge", 7, "world", true, Date.now() - 1);
        emitPlayerSetVariable.mockClear();

        player.setVariableFromApp("badge", undefined, { scope: "room" });
        expect(player.variables.get("badge")).toBeUndefined();
        expect(emitPlayerSetVariable.mock.calls.some(([event]) => event.public)).toBe(false);
    });

    it("keeps a transient world fallback local when another guest tab changes storage", () => {
        localUserStore.setUserProperty("badge", 3, "room", true, undefined);
        const author = join("world");
        const sibling = join("world");
        sibling.setVariableFromApp("badge", 9, { scope: "world", persist: false });
        author.setVariableFromApp("badge", 8, { scope: "world" });
        sibling.setVariableFromApp("badge", undefined, { scope: "room" });
        expect(sibling.variables.get("badge")).toBe(9);
    });

    it("accepts the authenticated owner's correction without writing it back", () => {
        vi.spyOn(localUserStore, "isLogged").mockReturnValue(true);
        const player = join("world");
        player.setVariableFromApp("badge", 3, { scope: "room" });
        player.setVariableFromApp("badge", undefined, { scope: "room" });
        player.updateVariable({ name: "badge", value: "7", scope: 1, public: false, persist: false, ttl: undefined });
        expect(player.variables.get("badge")).toBe(7);
        expect(iframeListener.dispatchPlayerVariableToOtherIframes).toHaveBeenLastCalledWith("badge", 7, null);
        expect(emitPlayerSetVariable).toHaveBeenCalledTimes(2);
    });

    it("sends equal-value metadata changes for logged-in players without using local storage", () => {
        vi.spyOn(localUserStore, "isLogged").mockReturnValue(true);
        const player = join("world");
        player.setVariableFromApp("badge", 7, { public: true });
        player.setVariableFromApp("badge", 7, { public: false });
        expect(emitPlayerSetVariable).toHaveBeenCalledTimes(2);
        expect(iframeListener.dispatchPlayerVariableToOtherIframes).toHaveBeenCalledTimes(1);
        expect(localUserStore.getAllUserProperties("world").size).toBe(0);
    });
});
