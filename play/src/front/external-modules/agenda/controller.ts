import type { CalendarEventInterface } from "@workadventure/shared-utils";
import { get, writable } from "svelte/store";
import { z } from "zod";
import { localUserStore } from "../../Connection/LocalUserStore";
import type { ExtensionModuleOptions } from "../../ExternalModule/ExtensionModule";
import { nextStatus, type BusyState } from "./busyStatus";

const REFRESH_MS = 2 * 60_000;
const STATUS_MS = 30_000;
const CONNECT_POLL_MS = 5_000;
const CONNECT_TIMEOUT_MS = 5 * 60_000;
const AUTO_BUSY_KEY = "agenda.autoBusy";
const SET_BUSY_KEY = "agenda.setBusy";

const Events = z.object({
    connected: z.boolean(),
    account: z.string().optional(),
    events: z.array(
        z.object({
            id: z.string(),
            title: z.string(),
            description: z.string(),
            start: z.string(),
            end: z.string(),
            allDay: z.boolean(),
            busy: z.boolean(),
            joinUrl: z.string().optional(),
            isWorkAdventure: z.boolean().optional(),
        }),
    ),
});

export interface AgendaState {
    loading: boolean;
    connected: boolean;
    account?: string;
    failed: boolean;
    autoBusy: boolean;
}

type Meeting = CalendarEventInterface & { busy: boolean; isWorkAdventure?: boolean };

/** An all-day date is that day where the person is, not at midnight UTC. */
function toDate(value: string, allDay: boolean): Date {
    return new Date(allDay ? `${value}T00:00:00` : value);
}

export class AgendaController {
    readonly state = writable<AgendaState>({
        loading: true,
        connected: false,
        failed: false,
        autoBusy: localStorage.getItem(AUTO_BUSY_KEY) !== "false",
    });
    private readonly url: string;
    private readonly options: ExtensionModuleOptions;
    private readonly busy: BusyState = {
        setByAgenda: localStorage.getItem(SET_BUSY_KEY) === "true",
        handled: new Set(),
    };
    private meetings: Meeting[] = [];
    private loaded = false;
    private timers: ReturnType<typeof setInterval>[] = [];
    private connectTimer: ReturnType<typeof setInterval> | undefined;
    private readonly onFocus = () => this.refreshInBackground();

    constructor(url: string, options: ExtensionModuleOptions) {
        this.url = url.replace(/\/+$/, "");
        this.options = options;
    }

    start(): void {
        this.timers = [
            setInterval(() => this.refreshInBackground(), REFRESH_MS),
            setInterval(() => this.applyStatus(), STATUS_MS),
        ];
        window.addEventListener("focus", this.onFocus);
        this.refreshInBackground();
    }

    destroy(): void {
        this.timers.forEach(clearInterval);
        clearInterval(this.connectTimer);
        window.removeEventListener("focus", this.onFocus);
        this.publish([]);
    }

    async refresh(): Promise<void> {
        try {
            const data = Events.parse(await this.call("GET", "/agenda/events"));
            this.publish(
                data.events.map((event) => ({
                    id: event.id,
                    title: event.title,
                    description: event.description,
                    start: toDate(event.start, event.allDay),
                    end: toDate(event.end, event.allDay),
                    allDay: event.allDay,
                    busy: event.busy,
                    isWorkAdventure: event.isWorkAdventure,
                    resource: event.joinUrl
                        ? { onlineMeeting: { joinUrl: event.joinUrl, isWorkAdventure: event.isWorkAdventure } }
                        : undefined,
                })),
            );
            this.loaded = true;
            this.state.update((state) => ({
                ...state,
                loading: false,
                failed: false,
                connected: data.connected,
                account: data.account,
            }));
            this.applyStatus();
        } catch (error) {
            this.state.update((state) => ({ ...state, loading: false, failed: true }));
            throw error;
        }
    }

    /** Must be called from a click: the window is opened before anything is awaited, or the browser blocks it. */
    async connect(): Promise<void> {
        const popup = window.open("about:blank", "agenda", "width=520,height=700");
        try {
            const { url } = z.object({ url: z.string().url() }).parse(await this.call("POST", "/agenda/connect"));
            if (!popup) {
                throw new Error("The browser blocked the window");
            }
            popup.location.href = url;
        } catch (error) {
            popup?.close();
            this.state.update((state) => ({ ...state, failed: true }));
            throw error;
        }
        const deadline = Date.now() + CONNECT_TIMEOUT_MS;
        clearInterval(this.connectTimer);
        this.connectTimer = setInterval(() => {
            if (get(this.state).connected || Date.now() > deadline) {
                clearInterval(this.connectTimer);
                return;
            }
            this.refreshInBackground();
        }, CONNECT_POLL_MS);
    }

    async disconnect(): Promise<void> {
        await this.call("POST", "/agenda/disconnect");
        await this.refresh();
    }

    setAutoBusy(autoBusy: boolean): void {
        localStorage.setItem(AUTO_BUSY_KEY, String(autoBusy));
        this.state.update((state) => ({ ...state, autoBusy }));
        this.applyStatus();
    }

    private refreshInBackground(): void {
        this.refresh().catch((error: unknown) => console.warn("Could not read the agenda", error));
    }

    private publish(meetings: Meeting[]): void {
        this.meetings = meetings;
        this.options.calendarEventsStoreUpdate?.(() => new Map(meetings.map((meeting) => [meeting.id, meeting])));
    }

    private applyStatus(): void {
        // Before the first answer, "no meeting" would wrongly end a busy status kept from before a reload.
        if (!this.loaded) {
            return;
        }
        const status = nextStatus(
            this.busy,
            this.meetings,
            get(this.options.workadventureStatusStore),
            get(this.state).autoBusy,
            new Date(),
        );
        localStorage.setItem(SET_BUSY_KEY, String(this.busy.setByAgenda));
        if (status !== undefined) {
            this.options.onExtensionModuleStatusChange(status);
        }
    }

    private async call(method: "GET" | "POST", path: string): Promise<unknown> {
        const token = localUserStore.getAuthToken() ?? this.options.userAccessToken;
        const response = await fetch(`${this.url}${path}`, {
            method,
            headers: { authorization: `Bearer ${token}` },
        });
        if (!response.ok) {
            throw new Error(`The agenda service answered ${response.status}`);
        }
        return response.json();
    }
}
