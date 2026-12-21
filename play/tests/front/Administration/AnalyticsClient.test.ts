// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { analyticsClient } from "../../../src/front/Administration/AnalyticsClient";
import { meetingEnded, meetingStarted } from "../../../src/front/Administration/CurrentMeeting";

describe("AnalyticsClient admin analytics sink", () => {
    beforeEach(() => {
        // analyticsClient is a singleton, so an interval left open by one test would
        // still be open in the next. Dropping the sender is what a disconnect does,
        // and it clears them.
        analyticsClient.setAdminAnalyticsSender(undefined);
    });

    afterEach(() => {
        analyticsClient.setAdminAnalyticsSender(undefined);
        window.capabilities = {};
        delete window.posthog;
        vi.restoreAllMocks();
    });

    it("does not send admin events without the generic analytics capability", () => {
        const sendAdmin = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = {};

        analyticsClient.trackAdminEvent("bubble.say.opened");

        expect(sendAdmin).not.toHaveBeenCalled();
    });

    it("keeps PostHog active and sends allowlisted admin events when capability is present", () => {
        const sendAdmin = vi.fn();
        const capture = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = {
            "api/analytics/events-batch": "v1",
        };
        window.posthog = { capture } as never;

        analyticsClient.trackAdminEvent("map_editor.property.added", { name: "openWebsite", type: "area" });

        expect(capture).toHaveBeenCalledWith("wa_map-editor_add_property", {
            name: "openWebsite",
            type: "area",
        });
        expect(sendAdmin).toHaveBeenCalledWith({
            events: [
                expect.objectContaining({
                    eventName: "map_editor.property.added",
                    source: "front",
                    properties: {
                        name: "openWebsite",
                        type: "area",
                    },
                }),
            ],
        });
    });

    it("tracks bubble lock and chat actions in the admin sink", () => {
        const sendAdmin = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = {
            "api/analytics/events-batch": "v1",
        };

        analyticsClient.trackAdminEvent("bubble.lock.toggled");
        analyticsClient.trackAdminEvent("chat.message_sent", { chatContext: "room" });

        expect(sendAdmin).toHaveBeenCalledWith({
            events: [
                expect.objectContaining({
                    eventName: "bubble.lock.toggled",
                    source: "front",
                }),
            ],
        });
        expect(sendAdmin).toHaveBeenCalledWith({
            events: [
                expect.objectContaining({
                    eventName: "chat.message_sent",
                    source: "front",
                    properties: {
                        chatContext: "room",
                    },
                }),
            ],
        });
    });

    it("tracks say and think bubbles in the admin sink", () => {
        const sendAdmin = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = {
            "api/analytics/events-batch": "v1",
        };

        analyticsClient.trackAdminEvent("bubble.say.opened");
        analyticsClient.trackAdminEvent("bubble.think.opened");

        expect(sendAdmin).toHaveBeenCalledWith({
            events: [
                expect.objectContaining({
                    eventName: "bubble.say.opened",
                    source: "front",
                }),
            ],
        });
        expect(sendAdmin).toHaveBeenCalledWith({
            events: [
                expect.objectContaining({
                    eventName: "bubble.think.opened",
                    source: "front",
                }),
            ],
        });
    });

    it("gives each meeting its own handle, so closing one leaves the others open", () => {
        const sendAdmin = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = {
            "api/analytics/events-batch": "v1",
        };

        // SpaceRegistry keeps several spaces live at once. This used to be a single
        // global provider store, so leaving one space ended the meeting of every
        // other one — the handle is per-caller precisely to make that impossible.
        const endFirst = analyticsClient.openTimedEvent("meeting.ended", {
            meetingProvider: "webrtc",
            meetingId: "space-a",
        });
        const endSecond = analyticsClient.openTimedEvent("meeting.ended", {
            meetingProvider: "livekit",
            meetingId: "space-b",
        });
        endFirst();

        const events = sendAdmin.mock.calls.flatMap(([message]) => message.events);
        const opens = events.filter((event) => event.eventName === "timed_event.open");
        const closes = events.filter((event) => event.eventName === "timed_event.close");

        expect(opens.map((event) => event.properties.properties.meetingId)).toEqual(["space-a", "space-b"]);
        expect(closes).toHaveLength(1);
        expect(closes[0].properties.handle).toBe(opens[0].properties.handle);

        endSecond();
        expect(
            sendAdmin.mock.calls
                .flatMap(([message]) => message.events)
                .filter((event) => event.eventName === "timed_event.close"),
        ).toHaveLength(2);
    });

    // The PostHog name now comes off the catalog rather than a second call at the
    // call site, which puts every capture behind trackAdminEvent. These pin the two
    // ways that fold could quietly change what PostHog receives.
    it("captures to PostHog even without the admin analytics capability", () => {
        const capture = vi.fn();
        window.capabilities = {};
        window.posthog = { capture } as never;

        analyticsClient.trackAdminEvent("bubble.say.opened");

        // PostHog predates this pipeline and is the only sink on a world whose pusher
        // does not advertise the capability. Folding it behind the gate would switch
        // analytics off for all of them.
        expect(capture).toHaveBeenCalledWith("wa_say_bubble_open", {});
    });

    it("sends PostHog the declared subset of an interval's properties, and nothing else", () => {
        const capture = vi.fn();
        window.capabilities = {};
        window.posthog = { capture } as never;

        analyticsClient.openTimedEvent("cowebsite.closed", {
            url: "https://docs.example",
            targetUrl: "https://docs.example",
            mediaKind: "pdf",
            triggerProperty: "openWebsite",
            fileName: "NDA-acme.pdf",
            fileExtension: "pdf",
            areaId: "area-1",
            areaName: "Meeting room",
            schemaVersion: 1,
        });

        // The whole reason `opensProperties` exists. A document name is for the world
        // that opened it: the admin strips it for a world that opted out of user-level
        // activity and the internal Kiosk never projects the column, so shipping it to
        // PostHog would walk around both.
        expect(capture).toHaveBeenCalledWith("wa_opened_website", { url: "https://docs.example" });
        expect(JSON.stringify(capture.mock.calls)).not.toContain("NDA-acme.pdf");
    });

    it("never sends PostHog another participant's identifier, which the admin still receives", () => {
        const sendAdmin = vi.fn();
        const capture = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = {
            "api/analytics/events-batch": "v1",
        };
        window.posthog = { capture } as never;

        analyticsClient.trackAdminEvent("media.video_stream_missing", {
            meetingProvider: "livekit",
            remoteSpaceUserId: "https://play.example/@/org/world/room_42",
            pending: false,
        });

        // PostHog is not gated by the world's consent policy; the admin strips the key itself for a world that
        // opted out of user-level activity.
        expect(capture).toHaveBeenCalledWith("wa_no_video_stream_received", {
            meetingProvider: "livekit",
            pending: false,
        });
        expect(sendAdmin).toHaveBeenCalledWith({
            events: [
                expect.objectContaining({
                    properties: expect.objectContaining({
                        remoteSpaceUserId: "https://play.example/@/org/world/room_42",
                    }),
                }),
            ],
        });
    });

    it("leaves PostHog alone for events it never knew", () => {
        const sendAdmin = vi.fn();
        const capture = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = {
            "api/analytics/events-batch": "v1",
        };
        window.posthog = { capture } as never;

        // Added with the new pipeline: no postHogKey in the catalog, so reporting it
        // must not invent PostHog volume that never existed.
        analyticsClient.trackAdminEvent("chat.message_sent", { chatContext: "proximity" });

        expect(capture).not.toHaveBeenCalled();
        expect(sendAdmin).toHaveBeenCalledWith({
            events: [expect.objectContaining({ eventName: "chat.message_sent" })],
        });
    });

    it("keeps the two PostHog names of an event two UI paths reach", () => {
        const sendAdmin = vi.fn();
        const capture = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = {
            "api/analytics/events-batch": "v1",
        };
        window.posthog = { capture } as never;

        analyticsClient.trackAdminEvent("profile.opened", { source: "menu" });
        analyticsClient.trackAdminEvent("profile.opened", { source: "profile_button" });

        // One event to this pipeline, two to PostHog. The property the call site was
        // already passing is what picks the name, so neither of these two sites — nor
        // any of the other 199 — has to know a PostHog name exists.
        expect(capture).toHaveBeenNthCalledWith(1, "wa_menu_profile", { source: "menu" });
        expect(capture).toHaveBeenNthCalledWith(2, "wa_open_profile_menu", { source: "profile_button" });
        expect(sendAdmin).toHaveBeenCalledTimes(2);
        expect(sendAdmin).toHaveBeenNthCalledWith(1, {
            events: [expect.objectContaining({ eventName: "profile.opened" })],
        });
        expect(sendAdmin).toHaveBeenNthCalledWith(2, {
            events: [expect.objectContaining({ eventName: "profile.opened" })],
        });
    });

    it("places an in-meeting action on every meeting this tab is in, once each", () => {
        const sendAdmin = vi.fn();
        analyticsClient.setAdminAnalyticsSender(sendAdmin);
        window.capabilities = { "api/analytics/events-batch": "v1" };
        meetingStarted("bubble-1");
        meetingStarted("area-2");

        analyticsClient.trackAdminEvent("meeting.microphone.muted");
        // Not a meeting event: it carries no meeting, whatever this tab is in.
        analyticsClient.trackAdminEvent("bubble.say.opened");

        const rows = sendAdmin.mock.calls.flatMap(([message]) => message.events);
        expect(rows.map((row) => row.properties)).toEqual([{ meetingId: "bubble-1" }, { meetingId: "area-2" }, {}]);
        expect(new Set(rows.map((row) => row.eventId)).size).toBe(3);

        // An action on one participant belongs to that participant's meeting alone.
        sendAdmin.mockClear();
        analyticsClient.trackAdminEvent("meeting.participant.kicked", { meetingId: "area-2" });
        expect(sendAdmin.mock.calls.flatMap(([message]) => message.events).map((row) => row.properties)).toEqual([
            { meetingId: "area-2" },
        ]);

        meetingEnded("bubble-1");
        meetingEnded("area-2");
        sendAdmin.mockClear();
        analyticsClient.trackAdminEvent("meeting.microphone.muted");

        expect(sendAdmin.mock.calls[0][0].events[0].properties).toEqual({});
    });
});

describe("AnalyticsClient eventNamesSent", () => {
    afterEach(() => {
        window.capabilities = {};
    });

    // The client is a singleton, and each name is emitted once per page load: these names are used by no other test.
    it("emits a name the first time it is sent, without the admin capability, and replays it to a late subscriber", () => {
        window.capabilities = {};
        const names: string[] = [];
        const subscription = analyticsClient.eventNamesSent.subscribe((name) => names.push(name));

        analyticsClient.trackAdminEvent("chat.matrix_folder.created");
        analyticsClient.trackAdminEvent("chat.matrix_folder.created");
        analyticsClient.openTimedEvent("area.dwell", { areaId: "a", areaName: "A" })();
        subscription.unsubscribe();

        expect(names.filter((name) => name === "chat.matrix_folder.created")).toHaveLength(1);
        expect(names).toContain("area.dwell");

        const late: string[] = [];
        analyticsClient.eventNamesSent.subscribe((name) => late.push(name)).unsubscribe();
        expect(late).toEqual(expect.arrayContaining(["chat.matrix_folder.created", "area.dwell"]));
    });
});
