import { get } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { wokaMenuStore } from "../../../src/front/Stores/WokaMenuStore";

describe("wokaMenuStore", () => {
    beforeEach(() => {
        wokaMenuStore.initialize("Bob", 1, "bob-uuid", undefined);
        for (const actionName of ["Talk to", "Ask to tell a joke", "Moderate"]) {
            wokaMenuStore.addAction({ actionName, callback: () => {} });
        }
    });

    afterEach(() => {
        wokaMenuStore.clear();
    });

    function getActionNames(): string[] | undefined {
        return get(wokaMenuStore)?.actions.map((action) => action.actionName);
    }

    describe("removeAction", () => {
        it("should remove only the given action", () => {
            wokaMenuStore.removeAction("Ask to tell a joke");

            expect(getActionNames()).toEqual(["Talk to", "Moderate"]);
        });

        it("should keep all the actions when the given one is not in the menu", () => {
            wokaMenuStore.removeAction("Unknown");

            expect(getActionNames()).toEqual(["Talk to", "Ask to tell a joke", "Moderate"]);
        });
    });
});
