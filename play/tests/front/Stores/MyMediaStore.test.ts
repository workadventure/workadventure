import { get } from "svelte/store";
import { describe, expect, it } from "vitest";
import { enterExternalService, inExternalServiceStore } from "../../../src/front/Stores/MyMediaStore";

describe("external meeting media", () => {
    it.each([0, 1])("keeps capture paused when meeting %i closes first", (first) => {
        expect(get(inExternalServiceStore)).toBe(false);
        const leave = [enterExternalService(), enterExternalService()];
        expect(get(inExternalServiceStore)).toBe(true);

        leave[first]();
        leave[first]();
        expect(get(inExternalServiceStore)).toBe(true);

        leave[1 - first]();
        expect(get(inExternalServiceStore)).toBe(false);
    });
});
