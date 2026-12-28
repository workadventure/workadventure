// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { flushSync, mount, unmount } from "svelte";
import { readable } from "svelte/store";
import type { AuthDict, MatrixClient } from "matrix-js-sdk";
import { MatrixError } from "matrix-js-sdk";

/** Every translation renders as its key path, so assertions do not depend on the copy. */
function translationProxy(path: string[] = []): unknown {
    return new Proxy(() => path.join("."), {
        get: (_target, key) => translationProxy([...path, String(key)]),
    });
}

vi.mock("../../../../../i18n/i18n-svelte", () => ({
    default: readable(translationProxy()),
    LL: readable(translationProxy()),
}));

const { default: InteractiveAuthDialog } = await import("../InteractiveAuthDialog.svelte");

const MAS_RESET_URL = "http://auth.example.test/account/?action=org.matrix.cross_signing_reset";

async function settle() {
    await new Promise<void>((resolve) => {
        setTimeout(resolve, 0);
    });
    flushSync();
}

function button(target: HTMLElement, label: string): HTMLButtonElement {
    const found = Array.from(target.querySelectorAll("button")).find((element) => element.textContent?.includes(label));
    if (found === undefined) throw new Error(`No "${label}" button`);
    return found;
}

describe("InteractiveAuthDialog with Matrix authentication delegated to MAS", () => {
    let target: HTMLElement;
    let component: ReturnType<typeof mount> | undefined;

    afterEach(async () => {
        if (component) await unmount(component);
        target.remove();
        vi.restoreAllMocks();
    });

    it("opens the MAS page to approve the cross-signing reset, then sends the request again", async () => {
        // What Synapse answers when MAS handles authentication and the user already has cross-signing keys.
        const makeRequest = vi
            .fn<(auth: AuthDict | null) => Promise<void>>()
            .mockRejectedValueOnce(
                new MatrixError(
                    {
                        flows: [{ stages: ["org.matrix.cross_signing_reset"] }],
                        params: { "org.matrix.cross_signing_reset": { url: MAS_RESET_URL } },
                    },
                    401,
                ),
            )
            .mockResolvedValue(undefined);
        const onFinished = vi.fn();
        const open = vi.spyOn(window, "open").mockReturnValue(null);
        const matrixClient = {
            getFallbackAuthUrl: () => "http://matrix.example.test/fallback",
            getHomeserverUrl: () => "http://matrix.example.test",
            generateClientSecret: () => "client-secret",
        } as unknown as MatrixClient;

        target = document.createElement("div");
        document.body.appendChild(target);
        component = mount(InteractiveAuthDialog, {
            target,
            props: { isOpen: true, matrixClient, onFinished, makeRequest },
        });
        await settle();

        button(target, "continueSSO").click();
        flushSync();
        expect(open).toHaveBeenCalledWith(MAS_RESET_URL, "_blank");

        button(target, "finish").click();
        await settle();
        expect(makeRequest).toHaveBeenCalledTimes(2);
        expect(onFinished).toHaveBeenCalledWith(true);
    });
});
