import { UploadedFileKind } from "@workadventure/messages";
import { expect, it } from "vitest";
import { uploadedFileUrl } from "./uploadedFileUrl";

it.each([
    [UploadedFileKind.Document, "Budget #1%20.pdf", "private/files/Budget #1%20-id.pdf"],
    [UploadedFileKind.Sound, "intro?100%.mp3", "assets/sounds/intro?100%-id.mp3"],
] as const)("keeps the uploaded filename inside one URL segment for kind %s", (kind, name, path) => {
    const root = new URL("https://maps.test/my%20world/");
    const link = new URL(uploadedFileUrl(root, kind, name, "id"));
    expect(decodeURIComponent(link.pathname)).toBe("/my world/" + path);
    expect(link.search).toBe("");
    expect(link.hash).toBe("");
});
