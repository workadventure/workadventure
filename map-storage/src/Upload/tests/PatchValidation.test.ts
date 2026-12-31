import type { Operation } from "fast-json-patch";
import { describe, expect, it } from "vitest";
import { applyWamPatch } from "../WamPatch";

describe("WAM JSON Patch", () => {
    it("keeps key order for a move to the same path and requires an existing source", () => {
        const document = { vendor: { first: 1, second: 2 } };
        const move = (path: string) => applyWamPatch(document, [{ op: "move", path, from: path }]);
        expect(Object.keys(move("/vendor/first").vendor)).toEqual(["first", "second"]);
        expect(() => move("/missing")).toThrow();
    });

    it("rejects invalid pointers against the result of preceding operations", () => {
        const document = { vendor: { items: {} } };
        for (const path of ["/vendor/items/0/child", "/vendor/items/01", "/vendor/items/+1", "/vendor/items/~2"]) {
            expect(() =>
                applyWamPatch(document, [
                    { op: "replace", path: "/vendor/items", value: [{ id: 1 }, { id: 2 }] },
                    { op: "move", from: "/vendor/items/0", path },
                ]),
            ).toThrow();
            expect(document).toEqual({ vendor: { items: {} } });
        }
    });

    it("distinguishes object keys from array indices and checks escaped sources", () => {
        const document = { vendor: { "01": 1, "01b": {}, "bad~key": true } };
        expect(applyWamPatch(document, [{ op: "move", from: "/vendor/01", path: "/vendor/01b/value" }])).toEqual({
            vendor: { "01b": { value: 1 }, "bad~key": true },
        });
        expect(() => applyWamPatch(document, [{ op: "copy", from: "/vendor/bad~key", path: "/copy" }])).toThrow();
    });

    it("applies legitimate operations, including a leaf key that collides with a builtin name", () => {
        const document = { metadata: { name: "Old" }, vendor: {} as Record<string, unknown>, layers: [{ id: 1 }] };

        const replaced = applyWamPatch(document, [{ op: "replace", path: "/metadata/name", value: "New" }]);
        expect(replaced.metadata.name).toBe("New");

        const added = applyWamPatch(document, [{ op: "add", path: "/vendor/foo", value: 1 }]);
        expect(added.vendor.foo).toBe(1);

        // A leaf key named like a builtin is only an own assignment and stays allowed.
        const withBuiltinLeaf = applyWamPatch(document, [{ op: "add", path: "/vendor/toString", value: "data" }]);
        // eslint-disable-next-line @typescript-eslint/unbound-method -- reading the own value written by the patch, not invoking a method
        expect(withBuiltinLeaf.vendor.toString).toBe("data");
        expect(Object.hasOwn(withBuiltinLeaf.vendor, "toString")).toBe(true);
    });

    it("rejects operations whose path descends through an inherited property", () => {
        const vectors: Operation[] = [
            { op: "add", path: "/toString/call", value: "x" },
            { op: "add", path: "/hasOwnProperty/x", value: "x" },
            { op: "add", path: "/__proto__/polluted", value: "x" },
            { op: "add", path: "/constructor/prototype/polluted", value: "x" },
        ];

        for (const operation of vectors) {
            // eslint-disable-next-line @typescript-eslint/unbound-method -- reading the property value, not invoking it
            const originalCall = Object.prototype.toString.call;
            // Rejected either by validateOperation (unresolvable path) or by the default
            // banPrototypeModifications guard, depending on the vector.
            expect(() => applyWamPatch({ metadata: {} }, [operation])).toThrow();
            // Nothing on the shared prototype was mutated while rejecting the operation.
            // eslint-disable-next-line @typescript-eslint/unbound-method -- reading the property value, not invoking it
            expect(Object.prototype.toString.call).toBe(originalCall);
            expect(({} as Record<string, unknown>).polluted).toBeUndefined();
        }
    });
});
