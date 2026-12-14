import type { MatrixEvent, Room } from "matrix-js-sdk";
import { get } from "svelte/store";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Deferred } from "@workadventure/shared-utils";
import { MatrixChatMessage } from "../MatrixChatMessage";
import {
    isMediaAuthEnabled,
    resolveAttachmentMediaFromEvent,
    resolveImageMediaFromEvent,
} from "../MatrixMediaResolver";

vi.mock("../MatrixChatUser", () => ({ chatUserFactoryFromEvent: () => undefined }));
vi.mock("../MatrixMediaResolver", () => ({
    resolveImageMediaFromEvent: vi.fn(),
    resolveAttachmentMediaFromEvent: vi.fn(),
    isMediaAuthEnabled: vi.fn(),
}));

beforeEach(() => {
    vi.mocked(resolveAttachmentMediaFromEvent).mockReset();
    vi.mocked(isMediaAuthEnabled).mockResolvedValue(false);
});

function createMessage(content: Record<string, unknown>): MatrixChatMessage {
    const event = {
        getId: () => "$event",
        getDate: () => new Date(0),
        getSender: () => "@alice:matrix.test",
        getContent: () => content,
        getOriginalContent: () => content,
        isDecryptionFailure: () => false,
        isRedacted: () => false,
        replacingEventId: () => undefined,
        replyEventId: undefined,
        status: null,
        on: vi.fn(),
        off: vi.fn(),
    } as unknown as MatrixEvent;
    const roomState = { maySendEvent: () => true, hasSufficientPowerLevelFor: () => true };
    const room = {
        client: {
            getUserId: () => "@alice:matrix.test",
            getSafeUserId: () => "@alice:matrix.test",
            mxcUrlToHttp: (url: string | undefined) => (url ? `https://matrix.test/${url}` : null),
        },
        getLiveTimeline: () => ({ getState: () => roomState }),
        getUnfilteredTimelineSet: () => ({ relations: { getChildEventsForEvent: () => undefined } }),
        getMember: () => null,
    } as unknown as Room;
    return new MatrixChatMessage(event, room);
}

describe("MatrixChatMessage attachment", () => {
    it("has no attachment on a text message", () => {
        expect(createMessage({ msgtype: "m.text", body: "hello" }).attachment).toBeUndefined();
    });

    it("is loading while an encrypted image is decrypted, then ready with its URL", async () => {
        const media = new Deferred<Awaited<ReturnType<typeof resolveImageMediaFromEvent>>>();
        vi.mocked(resolveImageMediaFromEvent).mockReturnValue(media.promise);

        const message = createMessage({
            msgtype: "m.image",
            body: "red.png",
            info: { mimetype: "image/png" },
            file: { url: "mxc://matrix.test/red" },
        });

        expect(get(message.attachment!.status)).toEqual({ state: "loading" });
        media.resolve({
            sourceUrl: "blob:red",
            thumbnailUrl: undefined,
            isEncrypted: true,
            error: undefined,
            cleanup: () => {},
        });
        await vi.waitFor(() => expect(get(message.attachment!.status)).toEqual({ state: "ready" }));
        expect(get(message.content).url).toBe("blob:red");
    });

    it("reports a file that cannot be decrypted", async () => {
        vi.mocked(resolveAttachmentMediaFromEvent).mockResolvedValue({
            sourceUrl: undefined,
            isEncrypted: true,
            error: "decrypt",
            cleanup: () => {},
        });

        const message = createMessage({
            msgtype: "m.file",
            body: "notes.txt",
            file: { url: "mxc://matrix.test/notes" },
        });

        await vi.waitFor(() => expect(get(message.attachment!.status)).toEqual({ state: "error", error: "decrypt" }));
    });

    describe("large unencrypted attachment", () => {
        const bigVideo = {
            msgtype: "m.video",
            body: "talk.mp4",
            url: "mxc://matrix.test/talk",
            info: { mimetype: "video/mp4", size: 200 * 1024 * 1024 },
        };
        const resolved = {
            sourceUrl: "blob:talk",
            isEncrypted: false,
            error: undefined,
            cleanup: () => {},
        };

        it("waits for the user on a homeserver with authenticated media, then downloads", async () => {
            vi.mocked(isMediaAuthEnabled).mockResolvedValue(true);
            vi.mocked(resolveAttachmentMediaFromEvent).mockResolvedValue(resolved);

            const message = createMessage(bigVideo);

            const consent = message.attachment!.consent!;
            await vi.waitFor(() => expect(get(consent.decision)).toBe("pending"));
            expect(resolveAttachmentMediaFromEvent).not.toHaveBeenCalled();
            expect(get(message.content).url).toBeUndefined();

            await consent.accept();
            await vi.waitFor(() => expect(get(message.content).url).toBe("blob:talk"));
            expect(get(consent.decision)).toBe("accepted");
        });

        it("is resolved at once on a homeserver without authenticated media", async () => {
            vi.mocked(resolveAttachmentMediaFromEvent).mockResolvedValue(resolved);

            const message = createMessage(bigVideo);

            await vi.waitFor(() => expect(get(message.content).url).toBe("blob:talk"));
            expect(get(message.attachment!.consent!.decision)).toBe("accepted");
        });
    });
});
