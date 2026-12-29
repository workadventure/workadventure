// @vitest-environment jsdom
import { get } from "svelte/store";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@workadventure/messages", () => ({}));

vi.mock("../../../src/front/Stores/MediaStore", async () => {
    const { writable } = await import("svelte/store");
    return {
        inBbbStore: writable(false),
        inJitsiStore: writable(false),
        requestedCameraState: writable(true),
        requestedMicrophoneState: writable(true),
    };
});

vi.mock("../../../src/front/WebRtc/JitsiMeetingAnalytics", () => ({
    jitsiMeetingEnded: vi.fn(),
}));

import { analyticsClient } from "../../../src/front/Administration/AnalyticsClient";
import type { CoWebsite } from "../../../src/front/WebRtc/CoWebsite/CoWebsite";
import { coWebsites, createCoWebsiteStore } from "../../../src/front/Stores/CoWebsiteStore";
import { inBbbStore, inJitsiStore } from "../../../src/front/Stores/MediaStore";
import { bbbFactory } from "../../../src/front/WebRtc/BBBFactory";
import { JitsiCoWebsite } from "../../../src/front/WebRtc/CoWebsite/JitsiCoWebsite";
import { SimpleCoWebsite } from "../../../src/front/WebRtc/CoWebsite/SimpleCoWebsite";
import { jitsiMeetingEnded } from "../../../src/front/WebRtc/JitsiMeetingAnalytics";

const makeSender = () => vi.fn();

it("restores availability when closing a BBB tab inside the meeting area", async () => {
    const area = new AbortController();
    const hash = vi.spyOn(bbbFactory, "parametrizeMeetingId").mockResolvedValue("meeting");
    try {
        const clientURL = "https://bbb.example/join?checksum=example";
        const join = () => Promise.resolve({ clientURL });
        await bbbFactory.join("board", join, area.signal);
        await bbbFactory.join("replacement", join, area.signal);
        expect(get(coWebsites)).toHaveLength(1);
        const [meeting] = get(coWebsites);
        expect(meeting.getUrl().href).toBe(clientURL);
        expect(meeting.getHideUrl()).toBe(true);
        expect(get(inBbbStore)).toBe(true);
        coWebsites.remove(meeting);
        expect(get(inBbbStore)).toBe(false);
    } finally {
        area.abort();
        hash.mockRestore();
    }
});

function fakeCoWebsite(id: string, url = `https://${id}.example`): CoWebsite {
    return {
        getId: () => id,
        getUrl: () => new URL(url),
        getWidthPercent: () => undefined,
    } as unknown as CoWebsite;
}

function framesFrom(sendAdmin: ReturnType<typeof makeSender>) {
    const events = sendAdmin.mock.calls.flatMap(([message]) => message.events);
    return {
        opens: events.filter((event: { eventName: string }) => event.eventName === "timed_event.open"),
        closes: events.filter((event: { eventName: string }) => event.eventName === "timed_event.close"),
    };
}

/**
 * The interval that measures a cowebsite visit lives here now, next to the thing it
 * measures. These used to be written against the analytics client's own map of ids,
 * which meant they proved that map worked — not that opening and closing a cowebsite
 * produced one interval. They go through the store's real API now: add, remove,
 * keepOnly, empty.
 */
describe("CoWebsiteStore analytics intervals", () => {
    let sendAdmin: ReturnType<typeof makeSender>;

    beforeEach(() => {
        sendAdmin = makeSender();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = { "api/analytics/events-batch": "v1" };
    });

    afterEach(() => {
        analyticsClient.setAdminAnalyticsSender(undefined);
        window.capabilities = {};
        delete window.posthog;
        vi.restoreAllMocks();
    });

    it("opens one interval per cowebsite, carrying the context the caller gave", () => {
        const store = createCoWebsiteStore();

        store.add(fakeCoWebsite("cowebsite-1", "https://example.com/secured/file.pdf?token=secret#frag"), undefined, {
            targetUrl: "https://example.com/files/file.pdf?sas=otherSecret",
            triggerProperty: "openLink",
            areaId: "docs-zone",
            areaName: "Docs zone",
        });

        const { opens } = framesFrom(sendAdmin);
        expect(opens).toHaveLength(1);
        expect(opens[0].properties).toEqual(
            expect.objectContaining({
                eventName: "cowebsite.closed",
                properties: {
                    url: "https://example.com",
                    targetUrl: "https://example.com",
                    mediaKind: "pdf",
                    triggerProperty: "openLink",
                    fileName: "file.pdf",
                    fileExtension: "pdf",
                    areaId: "docs-zone",
                    areaName: "Docs zone",
                    schemaVersion: 1,
                },
            }),
        );
    });

    it("measures each cowebsite separately, so closing one leaves the others open", () => {
        const store = createCoWebsiteStore();
        const first = fakeCoWebsite("cowebsite-1");
        const second = fakeCoWebsite("cowebsite-2");

        store.add(first);
        store.add(second);
        store.remove(first);

        const { opens, closes } = framesFrom(sendAdmin);
        expect(opens).toHaveLength(2);
        expect(closes).toHaveLength(1);
        expect(closes[0].properties.handle).toBe(opens[0].properties.handle);
    });

    it("closes the visits that keepOnly drops, which is the case no caller could report", () => {
        // keepOnly takes a predicate: it does not know what it removed, and neither did
        // the code that used to have to tell the analytics client. Sixteen call sites
        // remove a cowebsite and exactly one used to report a close.
        const store = createCoWebsiteStore();
        store.add(fakeCoWebsite("keep-me"));
        store.add(fakeCoWebsite("drop-me"));

        store.keepOnly((coWebsite) => coWebsite.getId() === "keep-me");

        const { opens, closes } = framesFrom(sendAdmin);
        expect(closes).toHaveLength(1);
        expect(closes[0].properties.handle).toBe(opens[1].properties.handle);
    });

    it("closes every visit when the store is emptied", () => {
        const store = createCoWebsiteStore();
        store.add(fakeCoWebsite("cowebsite-1"));
        store.add(fakeCoWebsite("cowebsite-2"));

        store.empty();

        expect(framesFrom(sendAdmin).closes).toHaveLength(2);
    });

    it("ends the previous visit when the same id is opened twice", () => {
        // The close never arrived — end that visit here rather than stranding it until
        // the socket dies, which would date it to the end of the session.
        const store = createCoWebsiteStore();
        store.add(fakeCoWebsite("cowebsite-1"));
        store.add(fakeCoWebsite("cowebsite-1"));

        const { opens, closes } = framesFrom(sendAdmin);
        expect(opens).toHaveLength(2);
        expect(closes).toHaveLength(1);
        expect(closes[0].properties.handle).toBe(opens[0].properties.handle);
    });

    it("still opens the cowebsite when the admin sink is off", () => {
        // The store must not learn what a capability is: it gets a handle either way,
        // and the one it gets here simply measures nothing.
        window.capabilities = {};
        const store = createCoWebsiteStore();

        store.add(fakeCoWebsite("cowebsite-1"));
        store.empty();

        expect(sendAdmin).not.toHaveBeenCalled();
        expect(store.findById("cowebsite-1")).toBeUndefined();
    });
});

function makeJitsiCoWebsite(roomName = "test-room"): JitsiCoWebsite {
    return new JitsiCoWebsite(
        new URL("https://meet.jit.si"),
        50,
        true,
        roomName,
        "Alice",
        undefined,
        undefined,
        undefined,
        null,
    );
}

describe("Jitsi meeting links", () => {
    it.each([
        ["", ""],
        ["/", ""],
        ["/team", "/team"],
        ["/team/", "/team"],
    ])("preserves the deployment prefix %s for both the iframe and the share link", (path, prefix) => {
        const url = new URL(`https://meet.example.org:8443${path}?unused=1#fragment`);
        const meeting = new JitsiCoWebsite(url, 50, true, "board", "Alice", "private-jwt", undefined, undefined, null);
        expect(meeting.getUrl().href).toBe(`https://meet.example.org:8443${prefix}/board`);
        expect(meeting.getJitsiApiDomain()).toBe(`meet.example.org:8443${prefix}`);
        expect(meeting.roomName).toBe("board");
        expect(meeting.jwt).toBe("private-jwt");
    });
});

describe("CoWebsiteStore Jitsi lifecycle", () => {
    beforeEach(() => {
        inJitsiStore.set(false);
        vi.mocked(jitsiMeetingEnded).mockClear();
    });

    it("resets inJitsiStore and calls jitsiMeetingEnded when a JitsiCoWebsite is removed", () => {
        const store = createCoWebsiteStore();
        const jitsiCoWebsite = makeJitsiCoWebsite();

        store.add(jitsiCoWebsite);
        inJitsiStore.set(true);

        store.remove(jitsiCoWebsite);

        expect(get(inJitsiStore)).toBe(false);
        expect(jitsiMeetingEnded).toHaveBeenCalledTimes(1);
    });

    it("resets inJitsiStore and calls jitsiMeetingEnded when removeAll or keepOnly removes JitsiCoWebsite", () => {
        const store = createCoWebsiteStore();
        const jitsi1 = makeJitsiCoWebsite("room-1");
        const other = new SimpleCoWebsite(new URL("https://example.com"));

        store.add(jitsi1);
        store.add(other);
        inJitsiStore.set(true);

        store.keepOnly((coWebsite) => !(coWebsite instanceof JitsiCoWebsite));

        expect(get(inJitsiStore)).toBe(false);
        expect(jitsiMeetingEnded).toHaveBeenCalledTimes(1);

        vi.mocked(jitsiMeetingEnded).mockClear();
        const jitsi2 = makeJitsiCoWebsite("room-2");
        store.add(jitsi2);
        inJitsiStore.set(true);

        store.removeAll();

        expect(get(inJitsiStore)).toBe(false);
        expect(jitsiMeetingEnded).toHaveBeenCalledTimes(1);
    });

    it("does not reset inJitsiStore or call jitsiMeetingEnded when a non-Jitsi co-website is removed while Jitsi is open", () => {
        const store = createCoWebsiteStore();
        const jitsiCoWebsite = makeJitsiCoWebsite();
        const otherCoWebsite = new SimpleCoWebsite(new URL("https://example.com"));

        store.add(jitsiCoWebsite);
        store.add(otherCoWebsite);
        inJitsiStore.set(true);

        store.remove(otherCoWebsite);

        expect(get(inJitsiStore)).toBe(true);
        expect(jitsiMeetingEnded).not.toHaveBeenCalled();
    });

    it("does not reset inJitsiStore or call jitsiMeetingEnded when one JitsiCoWebsite is removed while another remains", () => {
        const store = createCoWebsiteStore();
        const jitsi1 = makeJitsiCoWebsite("room-1");
        const jitsi2 = makeJitsiCoWebsite("room-2");

        store.add(jitsi1);
        store.add(jitsi2);
        inJitsiStore.set(true);

        store.remove(jitsi1);

        expect(get(inJitsiStore)).toBe(true);
        expect(jitsiMeetingEnded).not.toHaveBeenCalled();
    });
});
