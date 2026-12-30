// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Subject } from "rxjs";
import { writable } from "svelte/store";
import type { SignalData } from "@workadventure/simple-peer";

// A controllable RemotePeer double: records the onDestroy callback and the connectionId,
// and faithfully replays destroy() -> onDestroy(intentionalClose) so the retry wiring is exercised.
const { RemotePeerMock, remotePeerInstances } = vi.hoisted(() => {
    class RemotePeerMock {
        public readonly user: unknown;
        public readonly connectionId: string;
        public readonly uniqueId: string;
        public readonly initiator: boolean;
        public readonly type: string;
        public destroyed = false;
        private intentionalClose = false;
        private readonly onDestroy: (intentionalClose: boolean) => void;

        public readonly markAsIntentionalClose = vi.fn(() => {
            this.intentionalClose = true;
        });
        public readonly destroy = vi.fn(() => {
            if (this.destroyed) {
                return;
            }
            this.destroyed = true;
            this.onDestroy(this.intentionalClose);
        });
        public readonly on = vi.fn();
        public readonly dispatchStream = vi.fn();
        public readonly signal = vi.fn();
        public readonly stopStreamToRemoteUser = vi.fn();
        public readonly isReceivingScreenSharingStream = vi.fn(() => false);

        constructor(...args: unknown[]) {
            this.user = args[0];
            this.initiator = args[1] as boolean;
            this.type = args[6] as string;
            this.onDestroy = args[9] as (intentionalClose: boolean) => void;
            this.connectionId = args[10] as string;
            this.uniqueId = `peer-${instances.length}`;
            instances.push(this);
        }
    }
    const instances: RemotePeerMock[] = [];
    return { RemotePeerMock, remotePeerInstances: instances };
});

vi.mock("../../../src/front/WebRtc/RemotePeer", () => ({ RemotePeer: RemotePeerMock }));
vi.mock("../../../src/front/WebRtc/IceServersManager", () => ({
    iceServersManager: { getIceServersConfig: vi.fn().mockResolvedValue([]) },
}));
// Cut the heavy media/store import chain pulled in transitively by SimplePeer (MediaStore ->
// MediaManager -> ScreenSharingStore), which runs top-level derived() calls that need a full app runtime.
vi.mock("../../../src/front/WebRtc/MediaManager", () => ({ mediaManager: {}, MediaManager: vi.fn() }));
vi.mock("../../../src/front/Stores/ScreenSharingStore", async () => {
    const { writable } = await import("svelte/store");
    return {
        requestedScreenSharingState: writable(false),
        screenSharingLocalStreamStore: writable({ type: "success", stream: undefined }),
        screenShareQualityStore: writable("recommended"),
        screenSharingAvailableStore: writable(false),
    };
});
vi.mock("../../../src/front/Stores/MegaphoneStore", async () => {
    const { writable } = await import("svelte/store");
    return {
        liveStreamingEnabledStore: writable(false),
        requestedMegaphoneStore: writable(false),
        megaphoneSpaceStore: writable(undefined),
        megaphoneCanBeUsedStore: writable(false),
    };
});
vi.mock("../../../src/front/Stores/NoMicrophoneSoundWarningVisibleStore", async () => {
    const { writable } = await import("svelte/store");
    return { noMicrophoneSoundWarningVisibleStore: writable(false) };
});
vi.mock("../../../src/front/Stores/OrderedStreamableCollectionStore", async () => {
    const { writable } = await import("svelte/store");
    return { triggerReorderStore: writable(0) };
});
vi.mock("../../../src/front/Stores/StreamableCollectionStore", async () => {
    const { writable } = await import("svelte/store");
    return { streamableCollectionStore: writable([]) };
});
// Reached again through MediaStore -> ... -> GameScene -> Space -> SpacePeerManager, while MediaStore is still loading.
vi.mock("../../../src/front/Stores/HeldMediaStore", async () => {
    const { writable } = await import("svelte/store");
    return { heldMediaStore: writable({ camera: false, microphone: false, status: undefined }) };
});

import { SimplePeer } from "../../../src/front/WebRtc/SimplePeer";
import { iceServersManager } from "../../../src/front/WebRtc/IceServersManager";
import type { SpaceInterface } from "../../../src/front/Space/SpaceInterface";
import type { LocalStreamStoreValue } from "../../../src/front/Stores/MediaStore";

const BOB = "bob";

function makeSpace() {
    const channels = new Map<string, Subject<unknown>>();
    const observePrivateEvent = vi.fn((name: string) => {
        let channel = channels.get(name);
        if (!channel) {
            channel = new Subject();
            channels.set(name, channel);
        }
        return channel;
    });

    const emitBackEvent = vi.fn();
    const userLeft = new Subject<{ spaceUserId: string }>();
    const bob = { spaceUserId: BOB, uuid: `uuid-${BOB}`, screenSharingState: false };
    const getSpaceUserBySpaceUserId = vi.fn(() => bob);

    const space = {
        observePrivateEvent,
        emitBackEvent,
        getSpaceUserBySpaceUserId,
        getSpaceName: () => "test-space",
        observeUserLeft: userLeft,
    } as unknown as SpaceInterface;

    const emitWebRtcStart = (connectionId: string, initiator: boolean) => {
        channels.get("webRtcStartMessage")?.next({
            webRtcStartMessage: { connectionId, initiator },
            sender: { spaceUserId: BOB, uuid: `uuid-${BOB}` },
        });
    };

    const emitScreenSharingSignal = (signal: SignalData, connectionId = "conn-1") => {
        channels.get("webRtcScreenSharingSignal")?.next({
            webRtcScreenSharingSignal: { connectionId, signal: JSON.stringify(signal) },
            sender: { spaceUserId: BOB, uuid: `uuid-${BOB}` },
        });
    };

    return { space, bob, emitBackEvent, emitWebRtcStart, emitScreenSharingSignal, userLeft };
}

function makeStreamableSubjects() {
    return {
        videoPeerAdded: new Subject(),
        videoPeerRemoved: new Subject(),
        screenSharingPeerAdded: new Subject(),
        screenSharingPeerRemoved: new Subject(),
    };
}

describe("SimplePeer connectionId replacement", () => {
    beforeEach(() => {
        remotePeerInstances.length = 0;
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    it("marks the superseded peer as an intentional close and does not trigger the retry flow", async () => {
        const { space, emitBackEvent, emitWebRtcStart } = makeSpace();
        // One entry point, because that is what the client exposes now. The stub used
        // to name the two methods this path calls, and a stub that names methods goes
        // stale in silence: the call throws inside peer creation, the replacement
        // never reaches markAsIntentionalClose, and the failure points at the teardown
        // rather than at the stub.
        const analyticsClient = { trackAdminEvent: vi.fn() };

        // Spy on the private retry entrypoint: replacing a live peer must NOT enter it.
        const handleConnectionFailureSpy = vi.spyOn(
            SimplePeer.prototype as unknown as { handleConnectionFailure: (...args: unknown[]) => void },
            "handleConnectionFailure",
        );

        new SimplePeer(
            space,
            makeStreamableSubjects() as never,
            writable(new Set<string>()),
            writable(undefined),
            analyticsClient as never,
            { info: vi.fn() } as never,
            writable(undefined) as never,
        );

        // First webRtcStart establishes the connection with connectionId "conn-1".
        emitWebRtcStart("conn-1", true);
        await vi.waitFor(() => expect(remotePeerInstances).toHaveLength(1));
        const firstPeer = remotePeerInstances[0];

        // Second webRtcStart carries a new connectionId "conn-2": the backend replaced the connection.
        emitWebRtcStart("conn-2", false);
        await vi.waitFor(() => expect(remotePeerInstances).toHaveLength(2));

        // The superseded peer is torn down as an intentional close (Copilot's fix)...
        expect(firstPeer.markAsIntentionalClose).toHaveBeenCalled();
        expect(firstPeer.destroy).toHaveBeenCalled();
        // ...so the internal replacement never enters the retry flow, and no stale restart / analytics is produced.
        expect(handleConnectionFailureSpy).not.toHaveBeenCalled();
        expect(analyticsClient.trackAdminEvent).not.toHaveBeenCalledWith("media.connection_retry", expect.anything());
        expect(
            emitBackEvent.mock.calls.some((call) => call[0]?.event?.$case === "meetingConnectionRestartMessage"),
        ).toBe(false);

        // The replacement peer is created with the new connectionId.
        expect(remotePeerInstances[1].connectionId).toBe("conn-2");
    });
});

describe("SimplePeer restart request without answer", () => {
    beforeEach(() => {
        remotePeerInstances.length = 0;
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("schedules the next backoff attempt when the back never answers the restart request", async () => {
        const { space, emitBackEvent, emitWebRtcStart } = makeSpace();
        const restartRequests = () =>
            emitBackEvent.mock.calls
                .map((call) => call[0]?.event)
                .filter((event) => event?.$case === "meetingConnectionRestartMessage")
                .map((event) => event.meetingConnectionRestartMessage);

        new SimplePeer(
            space,
            makeStreamableSubjects() as never,
            writable(new Set<string>()),
            writable(undefined),
            { trackAdminEvent: vi.fn() } as never,
            { info: vi.fn() } as never,
            writable(undefined) as never,
        );

        emitWebRtcStart("conn-1", true);
        await vi.waitFor(() => expect(remotePeerInstances).toHaveLength(1));

        // The peer dies for real: first backoff attempt (500 ms) sends a restart for conn-1.
        remotePeerInstances[0].destroy();
        await vi.advanceTimersByTimeAsync(500);
        expect(restartRequests()).toEqual([{ userId: BOB, connectionId: "conn-1" }]);

        // No webRtcStartMessage comes back: the next attempt (600 ms) fires after the answer timeout,
        // without the connectionId so that the back does not discard it as stale.
        await vi.advanceTimersByTimeAsync(10_000 + 600);
        expect(restartRequests()).toEqual([
            { userId: BOB, connectionId: "conn-1" },
            { userId: BOB, connectionId: undefined },
        ]);

        // The back finally answers: no further restart is sent.
        emitWebRtcStart("conn-2", false);
        await vi.waitFor(() => expect(remotePeerInstances).toHaveLength(2));
        await vi.advanceTimersByTimeAsync(30_000);
        expect(restartRequests()).toHaveLength(2);
    });
});

describe("SimplePeer peer lifecycle", () => {
    beforeEach(() => {
        remotePeerInstances.length = 0;
    });

    afterEach(() => {
        vi.restoreAllMocks();
    });

    function createSimplePeer(space: SpaceInterface) {
        return new SimplePeer(
            space,
            makeStreamableSubjects() as never,
            writable(new Set<string>()),
            writable(undefined),
            { trackAdminEvent: vi.fn() } as never,
            { info: vi.fn() } as never,
            writable(undefined) as never,
        );
    }

    function spyOnRetryEntrypoint() {
        return vi.spyOn(
            SimplePeer.prototype as unknown as { handleConnectionFailure: (...args: unknown[]) => void },
            "handleConnectionFailure",
        );
    }

    it("closes the peer of a user who left the space without entering the retry flow", async () => {
        const { space, emitWebRtcStart, userLeft } = makeSpace();
        const handleConnectionFailureSpy = spyOnRetryEntrypoint();
        createSimplePeer(space);

        emitWebRtcStart("conn-1", true);
        await vi.waitFor(() => expect(remotePeerInstances).toHaveLength(1));

        userLeft.next({ spaceUserId: BOB });

        expect(remotePeerInstances[0].markAsIntentionalClose).toHaveBeenCalled();
        expect(remotePeerInstances[0].destroy).toHaveBeenCalled();
        expect(handleConnectionFailureSpy).not.toHaveBeenCalled();
    });

    it("registers the replacement peer even when the superseded one is still starting up", async () => {
        const { space, emitWebRtcStart } = makeSpace();
        const handleConnectionFailureSpy = spyOnRetryEntrypoint();
        let releaseFirstStartup: (iceServers: never[]) => void = () => {};
        vi.mocked(iceServersManager).getIceServersConfig.mockReturnValueOnce(
            new Promise((resolve) => {
                releaseFirstStartup = resolve;
            }),
        );
        createSimplePeer(space);

        // The first start is stuck waiting for the ICE servers when the replacement arrives.
        emitWebRtcStart("conn-1", true);
        emitWebRtcStart("conn-2", false);
        await vi.waitFor(() => expect(remotePeerInstances).toHaveLength(1));
        expect(remotePeerInstances[0].connectionId).toBe("conn-2");

        // The superseded start completes: it must neither create a peer nor count as a failure.
        releaseFirstStartup([]);
        await new Promise((resolve) => {
            setTimeout(resolve, 0);
        });
        expect(remotePeerInstances).toHaveLength(1);
        expect(handleConnectionFailureSpy).not.toHaveBeenCalled();
    });
});

describe("SimplePeer screen sharing", () => {
    const SCREEN = { type: "success", stream: {} as MediaStream } as LocalStreamStoreValue;
    const screenPeers = () => remotePeerInstances.filter((peer) => peer.type === "screenSharing");
    const offer = (sessionId: string, version: number) => ({
        type: "offer",
        sdp: `v=0\r\no=- ${sessionId} ${version} IN IP4 127.0.0.1\r\ns=-\r\n`,
    });

    beforeEach(() => {
        remotePeerInstances.length = 0;
        vi.useFakeTimers();
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    /** Bob is connected in video, and we share our screen when `sharing` is set */
    async function connectToBob({ sharing }: { sharing: boolean }) {
        const mocks = makeSpace();
        const screenStore = writable<LocalStreamStoreValue | undefined>(undefined);
        const simplePeer = new SimplePeer(
            mocks.space,
            makeStreamableSubjects() as never,
            writable(new Set<string>()),
            screenStore,
            { trackAdminEvent: vi.fn() } as never,
            { info: vi.fn() } as never,
            writable(undefined) as never,
        );
        mocks.emitWebRtcStart("conn-1", true);
        await vi.advanceTimersByTimeAsync(0);
        if (sharing) {
            screenStore.set(SCREEN);
            await vi.advanceTimersByTimeAsync(0);
        }
        return { ...mocks, screenStore, simplePeer };
    }

    it("sends the screen again when its connection fails", async () => {
        await connectToBob({ sharing: true });
        expect(screenPeers()).toHaveLength(1);

        screenPeers()[0].destroy();
        await vi.advanceTimersByTimeAsync(499);
        expect(screenPeers()).toHaveLength(1);
        await vi.advanceTimersByTimeAsync(1);
        expect(screenPeers()).toHaveLength(2);
        expect(screenPeers()[1].initiator).toBe(true);

        // The second attempt fails too: the next one waits longer
        screenPeers()[1].destroy();
        await vi.advanceTimersByTimeAsync(599);
        expect(screenPeers()).toHaveLength(2);
        await vi.advanceTimersByTimeAsync(1);
        expect(screenPeers()).toHaveLength(3);
    });

    it.each([
        ["we stop sharing", ({ screenStore }) => screenStore.set(undefined)],
        ["the user leaves", ({ userLeft }) => userLeft.next({ spaceUserId: BOB })],
        ["the meeting moves to another transport", ({ simplePeer }) => simplePeer.shutdown()],
        ["the space is destroyed", ({ simplePeer }) => simplePeer.destroy()],
    ] as [string, (context: Awaited<ReturnType<typeof connectToBob>>) => void][])(
        "does not send the screen again once %s",
        async (_, end) => {
            // While the screen is shared
            end(await connectToBob({ sharing: true }));
            await vi.advanceTimersByTimeAsync(30_000);
            expect(screenPeers()).toHaveLength(1);

            // While a retry is pending
            remotePeerInstances.length = 0;
            const context = await connectToBob({ sharing: true });
            screenPeers()[0].destroy();
            end(context);
            await vi.advanceTimersByTimeAsync(30_000);
            expect(screenPeers()).toHaveLength(1);
        },
    );

    it("does not retry on the side of the viewer", async () => {
        const { emitScreenSharingSignal } = await connectToBob({ sharing: false });
        emitScreenSharingSignal(offer("1", 1));
        await vi.advanceTimersByTimeAsync(0);
        expect(screenPeers()).toHaveLength(1);

        screenPeers()[0].destroy();
        await vi.advanceTimersByTimeAsync(30_000);
        expect(screenPeers()).toHaveLength(1);
    });

    it("lets the user who opened a connection shared by two screens open it again", async () => {
        const { bob, emitScreenSharingSignal, screenStore } = await connectToBob({ sharing: false });
        emitScreenSharingSignal(offer("1", 1));
        await vi.advanceTimersByTimeAsync(0);
        // Our screen goes through the connection Bob opened
        bob.screenSharingState = true;
        screenStore.set(SCREEN);
        await vi.advanceTimersByTimeAsync(0);
        expect(screenPeers()).toHaveLength(1);

        screenPeers()[0].destroy();
        await vi.advanceTimersByTimeAsync(30_000);
        expect(screenPeers()).toHaveLength(1);

        // Bob opens it again, then stops sharing: from now on, it is up to us
        emitScreenSharingSignal(offer("2", 1));
        await vi.advanceTimersByTimeAsync(0);
        expect(screenPeers()).toHaveLength(2);
        bob.screenSharingState = false;
        screenPeers()[1].destroy();
        await vi.advanceTimersByTimeAsync(1_000);
        expect(screenPeers()).toHaveLength(3);
        expect(screenPeers()[2].initiator).toBe(true);
    });

    it("replaces the viewer's peer when the sharer opens a new connection, not when they renegotiate", async () => {
        const { emitScreenSharingSignal } = await connectToBob({ sharing: false });
        emitScreenSharingSignal(offer("1", 1));
        await vi.advanceTimersByTimeAsync(0);
        emitScreenSharingSignal(offer("1", 2));
        await vi.advanceTimersByTimeAsync(0);
        expect(screenPeers()).toHaveLength(1);
        expect(screenPeers()[0].signal).toHaveBeenCalledTimes(2);

        emitScreenSharingSignal(offer("2", 1));
        await vi.advanceTimersByTimeAsync(0);
        expect(screenPeers()).toHaveLength(2);
        expect(screenPeers()[0].destroyed).toBe(true);
        expect(screenPeers()[0].signal).toHaveBeenCalledTimes(2);
        expect(screenPeers()[1].signal).toHaveBeenCalledExactlyOnceWith(offer("2", 1));
    });
});
