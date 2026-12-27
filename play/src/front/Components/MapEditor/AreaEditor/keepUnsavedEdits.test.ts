import { describe, expect, it } from "vitest";
import { isUnchanged, keepUnsavedEdits } from "./keepUnsavedEdits";

describe("keepUnsavedEdits", () => {
    const docs = { id: "docs", link: "" };
    const sheets = { id: "sheets", link: "" };

    it("keeps a link being typed when another property's save comes back", () => {
        const shown = [
            { id: "docs", link: "https://docs.google.com/document/d/1/edit?embedded=true" },
            { id: "sheets", link: "https://docs.google.com/spreadsheets/d/2/edit" },
        ];
        const saved = [{ id: "docs", link: "https://docs.google.com/document/d/1/edit?embedded=true" }, sheets];

        const result = keepUnsavedEdits(saved, [docs, sheets], shown);

        expect(result).toEqual(shown);
        expect(result[1]).toBe(shown[1]);
    });

    it("takes a property the area changed, as an undo does", () => {
        const shown = [{ id: "docs", link: "https://example.com" }];

        expect(keepUnsavedEdits([docs], [{ id: "docs", link: "https://example.com" }], shown)).toEqual([docs]);
    });

    it("follows the area for added and removed properties, with copies of its own", () => {
        const result = keepUnsavedEdits([sheets], [docs], [docs]);

        expect(result).toEqual([sheets]);
        expect(result[0]).not.toBe(sheets);
    });
});

describe("isUnchanged", () => {
    const saved = { id: "site", type: "openWebsite", link: "https://workadventu.re", newTab: false };

    it("finds nothing to save in a property its editor only re-checked", () => {
        expect(isUnchanged(saved, { ...saved, buttonLabel: undefined })).toBe(true);
    });

    it("saves a changed property", () => {
        expect(isUnchanged(saved, { ...saved, newTab: true })).toBe(false);
        expect(isUnchanged(saved, { ...saved, policy: "fullscreen" })).toBe(false);
    });
});
