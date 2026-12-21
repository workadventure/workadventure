import type { PostHog } from "@posthog/types";
import { ReplaySubject } from "rxjs";
import type {
    AnalyticsEventArgs,
    AnalyticsEventName,
    AnalyticsEventReportMessage,
    TimedAnalyticsEventName,
    TimedAnalyticsEventOpenProperties,
} from "@workadventure/messages";
// By path rather than through the package barrel, and that is the point: this
// module's only import is a type, so what lands in the bundle is 117 strings. The
// same table used to live on the catalog entries, which pulled ~166 live Zod
// schemas into the browser to look one up.
import { postHogEventKey, postHogIntervalKeys } from "@workadventure/messages/src/JsonMessages/AnalyticsPostHogKeys";
import { POSTHOG_API_KEY, POSTHOG_URL } from "../Enum/EnvironmentVariable";
import { hasCapability } from "../Connection/Capabilities";
import { appClient } from "../Utils/AppClient";
import { liveMeetingContexts, openTimedEventPerMeeting } from "./CurrentMeeting";
import type { EndTimedAnalyticsEvent } from "./TimedAnalyticsEvent";
import {
    forgetOpenTimedAnalyticsEvents,
    openTimedAnalyticsEvent,
    resumeOpenTimedAnalyticsEvents,
} from "./TimedAnalyticsEvent";

type AdminAnalyticsSender = (message: AnalyticsEventReportMessage) => void;
type AdminAnalyticsEvent = AnalyticsEventReportMessage["events"][number];

const MAX_PENDING_ADMIN_EVENTS = 100;

/** Handed back when the admin sink is off: an end that measures nothing. */
const NO_INTERVAL: EndTimedAnalyticsEvent = () => {};

/** The declared subset of an interval's properties that travels to PostHog, or all of it. */
function pick(properties: Record<string, unknown>, keys: readonly string[] | undefined): Record<string, unknown> {
    return keys === undefined
        ? properties
        : Object.fromEntries(keys.filter((key) => key in properties).map((key) => [key, properties[key]]));
}

declare global {
    interface Window {
        posthog?: PostHog;
    }
}

/**
 * Whether an in-meeting event has to be placed on the meetings this tab is in.
 *
 * Centrally rather than at each of the dozen call sites: the answer is the same for
 * all of them and a field that has to be remembered eleven times is a field that will
 * be forgotten once. Without it these rows say a microphone was muted somewhere, by
 * someone, and cannot be placed on a meeting.
 *
 * An explicit `meetingId` wins: an action on one participant belongs to that
 * participant's space, and the Jitsi lifecycle events are the authority on themselves.
 * Without one, the event is about this tab as a whole and is reported once per live
 * meeting — the microphone is heard in all of them.
 */
function needsMeetingContext(eventName: string, properties: object): boolean {
    return eventName.startsWith("meeting.") && !("meetingId" in properties);
}

class AnalyticsClient {
    private isEnabled_ = false;
    private adminAnalyticsSender: AdminAnalyticsSender | undefined;
    private pendingAdminEvents: AdminAnalyticsEvent[] = [];
    private previousRoomId: string | undefined;
    private readonly namesSent = new Set<AnalyticsEventName>();

    /**
     * Each event name the first time this page load sends it, replayed to a late subscriber. Onboarding learns from it
     * which features this user already used, so that a tip about one of them is skipped.
     */
    // Unbounded, yet at most one value per catalog event: each name is emitted once.
    public readonly eventNamesSent = new ReplaySubject<AnalyticsEventName>(Number.POSITIVE_INFINITY);

    constructor() {
        if ((POSTHOG_API_KEY || POSTHOG_URL) && (!POSTHOG_API_KEY || !POSTHOG_URL)) {
            console.warn("PostHog is partially configured. Analytics will not be sent.");
        }

        if (POSTHOG_API_KEY && POSTHOG_URL && !this.posthog) {
            console.warn("PostHog is configured but not initialized. Analytics will not be sent.");
        }

        this.isEnabled_ = POSTHOG_API_KEY != undefined && POSTHOG_URL != undefined;
    }

    private get posthog(): PostHog | undefined {
        return window.posthog;
    }

    public get isEnabled(): boolean {
        return this.isEnabled_;
    }

    setAdminAnalyticsSender(sender: AdminAnalyticsSender | undefined): void {
        this.adminAnalyticsSender = sender;
        if (!sender) {
            // The connection is going away (ConnectionManager clears the sender on
            // cleanup). Every interval this socket still holds open is closed by the
            // pusher itself as socket_closed, so these handles are already spent —
            // and this now says so for handles held anywhere, not just the ones
            // filed here. CoWebsiteStore keeps its own and has no idea a socket
            // exists; a later close from it is a no-op rather than an unpaired frame.
            forgetOpenTimedAnalyticsEvents();
        } else {
            // A socket is back. Whatever is still happening starts measuring again.
            resumeOpenTimedAnalyticsEvents();
        }
        this.flushPendingAdminEvents();
    }

    /**
     * The single choke point every analytics event goes through — both sinks.
     *
     * Called straight from the code that does the thing. There used to be a method
     * here per event — 133 of them, each a name and a signature wrapping this one
     * line — so reading what a button reported meant opening this file and finding
     * `menuCredit()` to learn it sends `menu.credit.opened`. The event name at the
     * point of use says that without the hop, and 133 names stopped being invented.
     *
     * Generic over the event name so the catalog checks both halves of the call: an
     * unknown name and a property the event does not declare are both compile errors
     * at the call site, rather than an event the admin silently drops months later.
     * The properties argument is optional for the bare signals, which declare none.
     *
     * PostHog is fed from the same call, by looking the event up in
     * POSTHOG_EVENT_KEYS — the only place a PostHog name is written down, bar the
     * methods left below. Those reach two PostHog names for one event, which a map
     * keyed by event cannot express, so they capture on their own line; keeping them
     * here is what keeps `posthog.capture("wa_…")` out of the call sites.
     */
    public trackAdminEvent<N extends AnalyticsEventName>(eventName: N, ...args: AnalyticsEventArgs<N>): void {
        this.noteSent(eventName);
        const [given = {}] = args;

        // Ahead of the capability gate, and deliberately: PostHog is the sink that
        // predates this pipeline, and on a world whose pusher does not advertise
        // api/analytics/events-batch it is the only one there is. Gating it on that
        // capability would switch analytics off for every such world. Once, whatever
        // the number of meetings: PostHog counts the action, not where it happened.
        const postHogKey = postHogEventKey(eventName, given);
        if (postHogKey) {
            // PostHog is not gated by the world's consent policy: it never gets another participant's identifier.
            const postHogProperties: Record<string, unknown> = { ...given };
            delete postHogProperties.remoteSpaceUserId;
            this.posthog?.capture(postHogKey, postHogProperties);
        }

        if (!this.canSendAdminAnalytics()) {
            return;
        }

        const contexts = needsMeetingContext(eventName, given) ? liveMeetingContexts() : [{}];
        for (const context of contexts) {
            const clientEventTimeMs = Date.now();
            this.dispatchAdminEvent({
                eventName,
                source: "front",
                clientEventTimeMs,
                eventId: `${eventName}:${clientEventTimeMs}:${Math.random().toString(36).slice(2)}`,
                properties: { ...context, ...given },
            } satisfies AdminAnalyticsEvent);
        }
    }

    /**
     * Opens an interval and hands the handle to the caller, who is the only one who
     * knows when the thing it measures ends.
     *
     * Always returns a handle, even when the admin sink is off, so no caller has to
     * branch on a capability it should not know about — the returned handle simply
     * measures nothing.
     */
    public openTimedEvent<N extends TimedAnalyticsEventName>(
        eventName: N,
        openProperties: TimedAnalyticsEventOpenProperties<N>,
        options: { reopenOnReconnect?: boolean } = {},
    ): EndTimedAnalyticsEvent {
        this.noteSent(eventName);
        // Ahead of the capability gate, exactly as in trackAdminEvent and for the same
        // reason: on a world whose pusher does not advertise the batch endpoint,
        // PostHog is the only sink there is.
        const keys = postHogIntervalKeys(eventName);
        if (keys) {
            this.posthog?.capture(keys.opens, pick(openProperties, keys.opensProperties));
        }

        const end = needsMeetingContext(eventName, openProperties)
            ? openTimedEventPerMeeting((context) =>
                  this.openAdminInterval(eventName, { ...context, ...openProperties }, options),
              )
            : this.openAdminInterval(eventName, openProperties, options);

        if (!keys?.closes) {
            return end;
        }

        // One capture however often it is called: `end` is idempotent and PostHog has
        // to be too, or a holder that closes twice counts two.
        const closes = keys.closes;
        let captured = false;
        return () => {
            end();
            if (captured) {
                return;
            }
            captured = true;
            this.posthog?.capture(closes, pick(openProperties, keys.opensProperties));
        };
    }

    /**
     * Ahead of both sinks and of the capability gate: onboarding needs it on every install, with or without an admin,
     * and whatever the world's analytics settings, which apply only in the admin. Once per name, so the subject holds
     * at most one value per catalog event.
     */
    private noteSent(eventName: AnalyticsEventName): void {
        if (!this.namesSent.has(eventName)) {
            this.namesSent.add(eventName);
            this.eventNamesSent.next(eventName);
        }
    }

    private openAdminInterval<N extends TimedAnalyticsEventName>(
        eventName: N,
        properties: TimedAnalyticsEventOpenProperties<N>,
        options: { reopenOnReconnect?: boolean },
    ): EndTimedAnalyticsEvent {
        return this.canSendAdminAnalytics()
            ? openTimedAnalyticsEvent(eventName, properties, this.sendTimedEventReport, options)
            : NO_INTERVAL;
    }

    private dispatchAdminEvent(event: AdminAnalyticsEvent): void {
        if (!this.adminAnalyticsSender) {
            this.pendingAdminEvents.push(event);
            if (this.pendingAdminEvents.length > MAX_PENDING_ADMIN_EVENTS) {
                this.pendingAdminEvents.shift();
            }
            return;
        }

        this.adminAnalyticsSender({ events: [event] });
    }

    /**
     * Routes a timed event's control frames through the same buffer as everything
     * else, rather than straight at the sender.
     *
     * The buffer is why: before the room connection exists there is nowhere to send,
     * and an interval opened then would otherwise vanish while its close still went
     * out — the pusher drops an unpaired close, so the interval would be lost with no
     * trace. Buffered, both frames arrive in order and the pusher pairs them.
     *
     * The pusher starts timing when the open *reaches* it, so a frame that waits in
     * this buffer shortens the interval it reports. Nothing here opens an interval
     * before the connection is up (you cannot stand in an area, or share a screen, in
     * a room you have not joined), so the wait is bounded by the flush that
     * setAdminAnalyticsSender triggers. If the buffer overflows and drops an open,
     * the pusher drops the close too: a lost interval, never an invented one.
     */
    private readonly sendTimedEventReport = (message: AnalyticsEventReportMessage): void => {
        for (const event of message.events ?? []) {
            this.dispatchAdminEvent(event);
        }
    };

    private canSendAdminAnalytics(): boolean {
        return "capabilities" in window && hasCapability("api/analytics/events-batch") === "v1";
    }

    private flushPendingAdminEvents(): void {
        if (!this.adminAnalyticsSender || this.pendingAdminEvents.length === 0) {
            return;
        }

        const events = this.pendingAdminEvents;
        this.pendingAdminEvents = [];
        this.adminAnalyticsSender({ events });
    }

    identifyUser(uuid: string, email: string | null, roomId: string | null): void {
        this.posthog?.identify(uuid, { uuid, email, wa: true, roomId });
        this.trackAdminEvent("auth.user_identified", { roomId });
    }

    enteredRoom(roomId: string, roomGroup: string | null): void {
        // PostHog gets it too, as a property of $pageView: the share of each client in both places.
        this.trackAdminEvent("room.visited", { roomId, roomGroup, client: appClient() });
        if (this.previousRoomId && this.previousRoomId !== roomId) {
            this.trackAdminEvent("room.changed", { fromRoomId: this.previousRoomId, toRoomId: roomId });
        }
        this.previousRoomId = roomId;
    }

    // The two ends of one broadcast, named for PostHog, which counts each press. The
    // admin gets the time on air from the back instead, as `broadcast.participation.ended`.
    //
    // The interval is the caller's: startMegaphoneLive is reachable twice without an
    // intervening stop (the modal and the action bar both lead there), and only the
    // caller can tell a second press from a second broadcast. Everything that ends a
    // broadcast goes through stopMegaphoneLive, including being kicked off the stage.
    startMegaphone(): void {
        this.posthog?.capture("wa_start_megaphone");
    }

    stopMegaphone(): void {
        this.posthog?.capture("wa_stop_megaphone");
    }

    // enterArea/leaveArea keep their own posthog.capture for the same reason megaphone
    // does: PostHog counts an enter and a leave, the admin gets one `area.dwell` row.
    enterArea(id: string, name: string): EndTimedAnalyticsEvent {
        this.posthog?.capture(`wa_map-editor_enter_area`, { id, name });

        return this.openTimedEvent("area.dwell", { areaId: id, areaName: name }, { reopenOnReconnect: true });
    }

    leaveArea(id: string, name: string): void {
        this.posthog?.capture(`wa_map-editor_leaver_area`, { id, name });
    }

    // PostHog only. `cowebsite.closed` is now the end of an interval the store opens
    // and closes, so reporting it from the close BUTTON would both duplicate it and
    // miss the fifteen other ways a cowebsite goes away.
    closeCowebsite(): void {
        this.posthog?.capture("wa_close_cowebsite");
    }

    transcriptionStart(): void {
        this.posthog?.capture("wa_transcription_start");
    }

    transcriptionStop(): void {
        this.posthog?.capture("wa_transcription_stop");
    }
}
export const analyticsClient = new AnalyticsClient();
