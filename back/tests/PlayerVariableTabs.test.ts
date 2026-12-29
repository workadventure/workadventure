import {
    AvailabilityStatus,
    SetPlayerDetailsMessage,
    SetPlayerVariableMessage_Scope as Scope,
} from "@workadventure/messages";
import { expect, it, vi } from "vitest";
import { User, type UserSocket } from "../src/Model/User";
import { PositionNotifier } from "../src/Model/PositionNotifier";
import { PlayerVariables } from "../src/Services/PlayersRepository/PlayerVariables";

async function tabs(authenticated = true) {
    const notifier = new PositionNotifier(300, 300, vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn(), vi.fn());
    const broadcast = vi.spyOn(notifier, "updatePlayerDetails");
    const saveVariable = vi.fn().mockResolvedValue(undefined);
    const users: User[] = [];
    async function join(id: number, logged: boolean) {
        const variables = new PlayerVariables(
            "alice",
            "room",
            "office",
            { loadVariables: () => Promise.resolve(new Map()), saveVariable },
            logged,
        );
        await variables.load();
        const user = new User(
            id,
            "alice",
            logged,
            "127.0.0.1",
            { x: 20, y: 20, moving: false, direction: "down" },
            notifier,
            AvailabilityStatus.ONLINE,
            {} as UserSocket,
            [],
            false,
            null,
            "Alice",
            [],
            variables,
            { getBrothers: (self) => users.filter((other) => other !== self) },
        );
        users.push(user);
        const owner = vi.spyOn(user, "emitInBatch").mockImplementation(() => {});
        const set = (scope: Scope, value: string, isPublic = true, persist = true, ttl?: number) =>
            user.updateDetails(
                SetPlayerDetailsMessage.fromPartial({
                    setVariable: { scope, name: "score", value, public: isPublic, persist, ttl },
                }),
            );
        return { user, owner, set, current: () => variables.getVariables().get("score")?.value };
    }
    const first = await join(1, authenticated);
    const second = await join(2, authenticated);
    const outsider = await join(3, !authenticated);
    const visible = (user: User) =>
        broadcast.mock.calls
            .filter(([target]) => target === user)
            .flatMap(([, details]) => (details.setVariable ? [details.setVariable.value] : []));
    return { first, second, outsider, saveVariable, visible };
}

it("replicates a world write without replacing another tab's private room override", async () => {
    const { first, second, outsider, saveVariable, visible } = await tabs();
    second.set(Scope.ROOM, "3", false, false);
    first.set(Scope.WORLD, "7");
    expect(first.current()).toBe("7");
    expect(second.current()).toBe("3");
    expect(second.owner).not.toHaveBeenCalled();
    expect(visible(second.user)).toEqual([]);
    expect(outsider.current()).toBeUndefined();
    expect(outsider.owner).not.toHaveBeenCalled();
    expect(saveVariable).toHaveBeenCalledTimes(1);
    second.set(Scope.ROOM, "", false, false);
    expect(second.current()).toBe("7");
    expect(visible(second.user)).toEqual(["7"]);
});

it("clears public values and restores the world value for both tabs without publishing private data", async () => {
    const { first, second, visible, saveVariable } = await tabs();
    first.set(Scope.WORLD, "7");
    first.set(Scope.ROOM, "secret", false);
    second.set(Scope.ROOM, "", false);
    for (const tab of [first, second]) {
        expect(tab.current()).toBe("7");
        expect(visible(tab.user)).toEqual(["7", "", "7"]);
        expect(tab.owner.mock.lastCall?.[0]).toMatchObject({
            message: {
                playerDetailsUpdatedMessage: {
                    details: { setVariable: { name: "score", value: "7", scope: Scope.WORLD, persist: false } },
                },
            },
        });
    }
    expect(saveVariable).toHaveBeenCalledTimes(3);
});

it("forwards raw guest writes even when the receiving tab hides the world value", async () => {
    const { first, second, outsider, saveVariable, visible } = await tabs(false);
    second.set(Scope.ROOM, "3", false, false);
    first.set(Scope.WORLD, "7");
    expect(second.current()).toBe("3");
    expect(visible(second.user)).toEqual([]);
    expect(second.owner.mock.lastCall?.[0]).toMatchObject({
        message: {
            playerDetailsUpdatedMessage: {
                details: { setVariable: { name: "score", value: "7", scope: Scope.WORLD, persist: true } },
            },
        },
    });

    first.set(Scope.ROOM, "", false);
    expect(second.owner.mock.lastCall?.[0]).toMatchObject({
        message: {
            playerDetailsUpdatedMessage: {
                details: { setVariable: { name: "score", value: "", scope: Scope.ROOM, persist: true } },
            },
        },
    });
    expect(second.current()).toBe("7");
    expect(visible(second.user)).toEqual(["7"]);
    expect(first.owner).not.toHaveBeenCalled();
    expect(outsider.owner).not.toHaveBeenCalled();
    expect(outsider.current()).toBeUndefined();
    expect(saveVariable).not.toHaveBeenCalled();
});

it("restores each guest tab's own temporary world value for observers", async () => {
    const { first, second, visible } = await tabs(false);
    first.set(Scope.WORLD, "7", true, false);
    second.set(Scope.WORLD, "8", true, false);
    first.set(Scope.ROOM, "3");
    first.set(Scope.ROOM, "");
    expect(visible(first.user)).toEqual(["7", "3", "7"]);
    expect(visible(second.user)).toEqual(["8", "3", "8"]);
    expect(first.owner).not.toHaveBeenCalled();
    expect(second.owner).toHaveBeenCalledTimes(2);
});

it("never restores an expired world value when either tab removes a private override", async () => {
    const { first, second, visible } = await tabs();
    const now = vi.spyOn(Date, "now").mockReturnValue(1000);
    try {
        first.set(Scope.WORLD, "7", true, true, 1);
        first.set(Scope.ROOM, "private", false);
        now.mockReturnValue(2000);
        second.set(Scope.ROOM, "", false);
        for (const tab of [first, second]) {
            expect(tab.current()).toBeUndefined();
            expect(visible(tab.user)).toEqual(["7", ""]);
        }
    } finally {
        now.mockRestore();
    }
});

it("lets a world update replace an expired room override on both tabs", async () => {
    const { first, second, visible } = await tabs();
    const now = vi.spyOn(Date, "now").mockReturnValue(1000);
    try {
        second.set(Scope.ROOM, "private", false, true, 1);
        now.mockReturnValue(2000);
        first.set(Scope.WORLD, "9");
        for (const tab of [first, second]) {
            expect(tab.current()).toBe("9");
            expect(visible(tab.user)).toEqual(["9"]);
        }
    } finally {
        now.mockRestore();
    }
});
