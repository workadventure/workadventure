import {
    AvailabilityStatus,
    SetPlayerDetailsMessage,
    SetPlayerVariableMessage_Scope as Scope,
} from "@workadventure/messages";
import { expect, it, vi } from "vitest";
import { User, type UserSocket } from "../src/Model/User";
import { PositionNotifier } from "../src/Model/PositionNotifier";
import { PlayerVariables } from "../src/Services/PlayersRepository/PlayerVariables";

async function tabs() {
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
        const set = (scope: Scope, value: string, isPublic = true, persist = true) =>
            user.updateDetails(
                SetPlayerDetailsMessage.fromPartial({
                    setVariable: { scope, name: "score", value, public: isPublic, persist },
                }),
            );
        return { user, owner, set, current: () => variables.getVariables().get("score")?.value };
    }
    const first = await join(1, true);
    const second = await join(2, true);
    const guest = await join(3, false);
    const visible = (user: User) =>
        broadcast.mock.calls
            .filter(([target]) => target === user)
            .flatMap(([, details]) => (details.setVariable ? [details.setVariable.value] : []));
    return { first, second, guest, saveVariable, visible };
}

it("replicates a world write without replacing another tab's private room override", async () => {
    const { first, second, guest, saveVariable, visible } = await tabs();
    second.set(Scope.ROOM, "3", false, false);
    first.set(Scope.WORLD, "7");
    expect(first.current()).toBe("7");
    expect(second.current()).toBe("3");
    expect(second.owner).not.toHaveBeenCalled();
    expect(visible(second.user)).toEqual([]);
    expect(guest.current()).toBeUndefined();
    expect(guest.owner).not.toHaveBeenCalled();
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
