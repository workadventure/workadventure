import { afterEach, describe, expect, it, vi } from "vitest";
import type { JitsiRoomPropertyData } from "@workadventure/map-editor";
import type { GameScene } from "../../../../../src/front/Phaser/Game/GameScene";

const { trackAdminEvent, env, openCoWebsites, FakeJitsiCoWebsite } = vi.hoisted(() => {
    class FakeJitsiCoWebsite {
        constructor(
            public readonly url: URL,
            public readonly width: number | undefined,
            public readonly closable: boolean | undefined,
            public readonly roomName: string,
        ) {}
    }
    return {
        trackAdminEvent: vi.fn(),
        env: { privateMode: false },
        openCoWebsites: [] as unknown[],
        FakeJitsiCoWebsite,
    };
});

vi.mock("../../../../../src/front/WebRtc/CoWebsite/JitsiCoWebsite", () => ({ JitsiCoWebsite: FakeJitsiCoWebsite }));
vi.mock("../../../../../src/front/Stores/CoWebsiteStore", () => ({
    coWebsites: {
        // Just enough of a store for svelte's get() to read it.
        subscribe: (run: (value: unknown[]) => void) => {
            run(openCoWebsites);
            return () => {};
        },
        add: (coWebsite: unknown) => openCoWebsites.push(coWebsite),
        keepOnly: (predicate: (coWebsite: unknown) => boolean) =>
            openCoWebsites.splice(0, openCoWebsites.length, ...openCoWebsites.filter(predicate)),
    },
}));
vi.mock("../../../../../src/front/Enum/EnvironmentVariable", () => ({
    get JITSI_PRIVATE_MODE() {
        return env.privateMode;
    },
    JITSI_URL: "meet.example.com",
}));
vi.mock("../../../../../src/front/Stores/MediaStore", () => ({ inJitsiStore: { set: vi.fn() } }));
vi.mock("../../../../../src/front/Stores/PopupStore", () => ({ popupStore: { removePopup: vi.fn() } }));
vi.mock("../../../../../src/front/Administration/AnalyticsClient", () => ({
    analyticsClient: { trackAdminEvent },
}));
vi.mock("../../../../../src/front/WebRtc/JitsiMeetingAnalytics", () => ({
    jitsiMeetingStarted: vi.fn(),
    jitsiMeetingEnded: vi.fn(),
}));
vi.mock("../../../../../src/front/Phaser/Game/GameManager", () => ({
    gameManager: { getPlayerName: () => "Alice" },
}));
vi.mock("../../../../../src/front/Connection/LocalUserStore", () => ({
    localUserStore: { getForceCowebsiteTrigger: () => false },
}));
vi.mock("../../../../../src/front/Touch/TouchScreenManager", () => ({ touchScreenManager: {} }));
vi.mock("../../../../../src/front/Components/PopUp/PopUpJitsi.svelte", () => ({ default: {} }));

import { inJitsiStore } from "../../../../../src/front/Stores/MediaStore";
import { jitsiMeetingStarted } from "../../../../../src/front/WebRtc/JitsiMeetingAnalytics";
import { JitsiRoomPropertyHandler } from "../../../../../src/front/Phaser/Game/PropertyHandlers/JitsiRoomPropertyHandler";

function aJitsiProperty(overrides: Partial<JitsiRoomPropertyData> = {}): JitsiRoomPropertyData {
    return { id: "prop-1", type: "jitsiRoomProperty", roomName: "standup", jitsiRoomConfig: {}, ...overrides };
}

const scene = { roomUrl: "https://play.example.com/_/global/maps/map.json" } as unknown as GameScene;

describe("JitsiRoomPropertyHandler.activate", () => {
    it("opens the meeting with the entity's own settings, and activating again keeps it", async () => {
        openCoWebsites.length = 0;
        const handler = new JitsiRoomPropertyHandler(scene);
        const property = aJitsiProperty({ jitsiUrl: "jitsi.acme.test", width: 70, closable: false, noPrefix: true });

        handler.activate(property);
        await vi.waitFor(() => expect(openCoWebsites).toHaveLength(1));
        const meeting = openCoWebsites[0] as InstanceType<typeof FakeJitsiCoWebsite>;
        expect(meeting.url.toString()).toBe("https://jitsi.acme.test/");
        expect(meeting.width).toBe(70);
        expect(meeting.closable).toBe(false);
        expect(meeting.roomName).toBe("standup");

        handler.activate(property);
        await new Promise((resolve) => {
            setTimeout(resolve, 0);
        });
        expect(openCoWebsites).toHaveLength(1);
        expect(openCoWebsites[0]).toBe(meeting);
    });

    it("replaces the meeting of another room", async () => {
        openCoWebsites.length = 0;
        const handler = new JitsiRoomPropertyHandler(scene);

        handler.activate(aJitsiProperty({ roomName: "standup", noPrefix: true }));
        await vi.waitFor(() => expect(openCoWebsites).toHaveLength(1));
        handler.activate(aJitsiProperty({ roomName: "retro", noPrefix: true }));
        await vi.waitFor(() =>
            expect(openCoWebsites.map((c) => (c as InstanceType<typeof FakeJitsiCoWebsite>).roomName)).toEqual([
                "retro",
            ]),
        );
    });

    it("does not open the meeting twice while its token is on its way", async () => {
        openCoWebsites.length = 0;
        env.privateMode = true;
        let sendToken: (answer: { jwt: string; url: string }) => void = () => {};
        const queryJitsiJwtToken = vi.fn(
            () =>
                new Promise<{ jwt: string; url: string }>((resolve) => {
                    sendToken = resolve;
                }),
        );
        const privateScene = { ...scene, connection: { queryJitsiJwtToken } } as unknown as GameScene;
        const handler = new JitsiRoomPropertyHandler(privateScene);
        const property = aJitsiProperty({ noPrefix: true });

        handler.activate(property);
        handler.activate(property);
        sendToken({ jwt: "token", url: "jitsi.acme.test" });

        await vi.waitFor(() => expect(openCoWebsites).toHaveLength(1));
        await new Promise((resolve) => {
            setTimeout(resolve, 0);
        });
        expect(openCoWebsites).toHaveLength(1);
        expect(queryJitsiJwtToken).toHaveBeenCalledTimes(1);
        env.privateMode = false;
    });
});

describe("private Jitsi joins", () => {
    afterEach(() => {
        env.privateMode = false;
    });

    function setup() {
        vi.clearAllMocks();
        openCoWebsites.length = 0;
        env.privateMode = true;
        const pending: Array<() => void> = [];
        const queryJitsiJwtToken = vi.fn(
            (room: string, _signal?: AbortSignal) =>
                new Promise<{ jwt: string; url: string }>((resolve) => {
                    pending.push(() => resolve({ jwt: room, url: "httpmeet.example.org:8443/team/" }));
                }),
        );
        const handler = new JitsiRoomPropertyHandler({
            ...scene,
            connection: { queryJitsiJwtToken },
        } as unknown as GameScene);
        return { handler, pending, queryJitsiJwtToken };
    }

    it("ignores a token arriving after the player leaves an area", async () => {
        const { handler, pending, queryJitsiJwtToken } = setup();
        handler.onEnter(aJitsiProperty());
        handler.onLeave();
        pending[0]();
        await Promise.resolve();
        expect(openCoWebsites).toHaveLength(0);
        expect(inJitsiStore.set).not.toHaveBeenCalledWith(true);
        expect(jitsiMeetingStarted).not.toHaveBeenCalled();
        expect(trackAdminEvent).not.toHaveBeenCalled();
        expect(queryJitsiJwtToken.mock.calls[0][1]?.aborted).toBe(true);
    });

    it("allows the same room to reopen without accepting a cancelled reply", async () => {
        const { handler, pending, queryJitsiJwtToken } = setup();
        const property = aJitsiProperty();
        handler.activate(property);
        handler.cancelPendingJoin();
        handler.activate(property);
        pending[0]();
        await Promise.resolve();
        handler.activate(property);
        expect(openCoWebsites).toHaveLength(0);
        expect(queryJitsiJwtToken).toHaveBeenCalledTimes(2);
        pending[1]();
        await Promise.resolve();
        expect(openCoWebsites).toHaveLength(1);
    });

    it("keeps only the latest meeting when an area reply follows an entity reply", async () => {
        const { handler, pending } = setup();
        handler.onEnter(aJitsiProperty({ roomName: "first", noPrefix: true }));
        handler.activate(aJitsiProperty({ roomName: "second", noPrefix: true }));
        pending[1]();
        await Promise.resolve();
        pending[0]();
        await Promise.resolve();
        expect(openCoWebsites).toHaveLength(1);
        const meeting = openCoWebsites[0] as InstanceType<typeof FakeJitsiCoWebsite>;
        expect(meeting.roomName).toBe("second");
        expect(meeting.url.href).toBe("https://httpmeet.example.org:8443/team/");
        expect(jitsiMeetingStarted).toHaveBeenCalledTimes(1);
        expect(trackAdminEvent).toHaveBeenCalledTimes(1);
    });
});
