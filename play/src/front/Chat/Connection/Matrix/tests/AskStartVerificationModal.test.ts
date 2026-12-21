// @vitest-environment jsdom
import { EventEmitter } from "events";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mount, tick, unmount } from "svelte";
import type { VerificationRequest } from "matrix-js-sdk/lib/crypto-api";
import { VerificationPhase, VerificationRequestEvent, VerifierEvent } from "matrix-js-sdk/lib/crypto-api";
import { loadLocale } from "../../../../../i18n/i18n-util.sync";
import { setLocale } from "../../../../../i18n/i18n-svelte";

vi.mock("../MatrixSecurity", () => ({ matrixSecurity: { openVerificationEmojiDialog: vi.fn() } }));
vi.mock("@wa-modals", () => ({ modals: { close: vi.fn() } }));

import AskStartVerificationModal from "../AskStartVerificationModal.svelte";

let component: ReturnType<typeof mount> | undefined;

beforeEach(() => {
    loadLocale("en-US");
    setLocale("en-US");
});

afterEach(async () => {
    const mounted = component;
    component = undefined;
    if (mounted) await unmount(mounted);
    document.body.replaceChildren();
});

describe("AskStartVerificationModal", () => {
    it("lets the device that asked start the emoji comparison, then accepts its start", async () => {
        const verifier = Object.assign(new EventEmitter(), { verify: vi.fn(() => new Promise<void>(() => {})) });
        const request = Object.assign(new EventEmitter(), {
            phase: VerificationPhase.Requested,
            verifier: undefined as typeof verifier | undefined,
            initiatedByMe: false,
            accept: vi.fn(() => {
                request.phase = VerificationPhase.Ready;
                return Promise.resolve();
            }),
            startVerification: vi.fn(),
            cancel: vi.fn(),
        });
        component = mount(AskStartVerificationModal, {
            target: document.body,
            props: {
                isOpen: true,
                props: {
                    request: request as unknown as VerificationRequest,
                    otherDeviceInformation: { id: "OTHER", ip: undefined, name: "WorkAdventure" },
                },
            },
        });
        await tick();

        document.querySelector<HTMLButtonElement>("[data-testid='VerifyTheSessionButton']")?.click();
        await vi.waitFor(() => expect(request.accept).toHaveBeenCalled());
        request.emit(VerificationRequestEvent.Change);
        // Starting here too would cross the other device's start, and the SDK cancels both.
        expect(request.startVerification).not.toHaveBeenCalled();

        request.phase = VerificationPhase.Started;
        request.verifier = verifier;
        request.emit(VerificationRequestEvent.Change);

        expect(verifier.verify).toHaveBeenCalledTimes(1);
        expect(verifier.listenerCount(VerifierEvent.ShowSas)).toBe(1);
    });
});
