import { expect, test, vi } from "vitest";
import { fetchWorldIcon } from "./world-icon";

// nativeImage decodes PNG and JPEG only: "png" stands for one, anything else for what it cannot decode.
vi.mock("electron", () => ({
    app: {},
    nativeImage: {
        createFromBuffer: (body: Buffer) => ({ isEmpty: () => body.toString() !== "png" }),
    },
}));

function pageServing(body: string, headers: Record<string, string> = {}, status = 200) {
    const fetch = vi.fn(() => Promise.resolve(new Response(body, { status, headers })));
    return { contents: { session: { fetch } } as unknown as Electron.WebContents, fetch };
}

test("downloads the icon a world names, with the world's session", async () => {
    const { contents, fetch } = pageServing("png");
    expect(await fetchWorldIcon(contents, "https://cdn.example.com/icon.png")).toBeDefined();
    expect(fetch).toHaveBeenCalledWith("https://cdn.example.com/icon.png");
});

test("downloads nothing but http(s)", async () => {
    for (const url of ["file:///etc/passwd", "javascript:alert(1)", "not a url", ""]) {
        const { contents, fetch } = pageServing("png");
        expect(await fetchWorldIcon(contents, url), url).toBeUndefined();
        expect(fetch).not.toHaveBeenCalled();
    }
});

test("keeps WorkAdventure's icon for what is not one", async () => {
    // An error page, an SVG, a file bigger than any PWA icon.
    expect(await fetchWorldIcon(pageServing("png", {}, 404).contents, "https://x/icon.png")).toBeUndefined();
    expect(await fetchWorldIcon(pageServing("<svg/>").contents, "https://x/icon.svg")).toBeUndefined();
    expect(await fetchWorldIcon(pageServing("png".padEnd(2_000_000)).contents, "https://x/icon.png")).toBeUndefined();
    const announced = pageServing("png", { "content-length": "2000000" });
    expect(await fetchWorldIcon(announced.contents, "https://x/icon.png")).toBeUndefined();
});
