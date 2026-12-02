import { expect, test, vi } from "vitest";
import { fetchWorldIcon } from "./world-icon";

// nativeImage decodes PNG and JPEG only: "png" stands for one, anything else for what it cannot decode.
vi.mock("electron", () => ({
    app: {},
    nativeImage: {
        createFromBuffer: (body: Buffer) => ({ isEmpty: () => body.toString() !== "png" }),
    },
}));

function pageServing(body: BodyInit, headers: Record<string, string> = {}, status = 200) {
    const fetch = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>(() =>
        Promise.resolve(new Response(body, { status, headers }))
    );
    return { contents: { session: { fetch } } as unknown as Electron.WebContents, fetch };
}

test("downloads the icon a world names, with the world's session", async () => {
    const { contents, fetch } = pageServing("png");
    expect(await fetchWorldIcon(contents, "https://cdn.example.com/icon.png")).toBeDefined();
    expect(fetch).toHaveBeenCalledWith("https://cdn.example.com/icon.png", expect.anything());
});

test("downloads nothing but http(s)", async () => {
    for (const url of ["file:///etc/passwd", "javascript:alert(1)", "not a url", ""]) {
        const { contents, fetch } = pageServing("png");
        expect(await fetchWorldIcon(contents, url), url).toBeUndefined();
        expect(fetch).not.toHaveBeenCalled();
    }
});

test("keeps WorkAdventure's icon for what is not one", async () => {
    // An error page, an SVG, a file announcing a size bigger than any PWA icon.
    expect(await fetchWorldIcon(pageServing("png", {}, 404).contents, "https://x/icon.png")).toBeUndefined();
    expect(await fetchWorldIcon(pageServing("<svg/>").contents, "https://x/icon.svg")).toBeUndefined();
    const announced = pageServing("png", { "content-length": "2000000" });
    expect(await fetchWorldIcon(announced.contents, "https://x/icon.png")).toBeUndefined();
});

test("stops downloading a body without a length once it outgrows any icon", async () => {
    // A body that never ends: reading it all would never return.
    const endless = new ReadableStream<Uint8Array>({ pull: (controller) => controller.enqueue(new Uint8Array(65536)) });
    const { contents, fetch } = pageServing(endless);
    expect(await fetchWorldIcon(contents, "https://x/icon.png")).toBeUndefined();
    expect(fetch.mock.calls[0][1]?.signal?.aborted).toBe(true);
});
