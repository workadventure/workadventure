import type { CalendarEventInterface, CalendarSourceInterface } from "@workadventure/shared-utils";
import { derived, get, writable } from "svelte/store";
import { z } from "zod";

export const isActivatedStore = writable(false);
export const isCalendarVisibleStore = writable(false);
/** Every meeting the calendar module read, from every calendar it reads. Written by the module only. */
export const allCalendarEventsStore = writable(new Map<string, CalendarEventInterface>());
/** The calendars of the account, published by the calendar module. Empty for a module that does not publish them. */
export const calendarSourcesStore = writable(new Map<string, CalendarSourceInterface>());

const SELECTION_KEY = "calendarSelection";

function readSelection(): Record<string, boolean> {
    try {
        const parsed = z
            .record(z.string(), z.boolean())
            .safeParse(JSON.parse(localStorage.getItem(SELECTION_KEY) ?? "{}"));
        return parsed.success ? parsed.data : {};
    } catch {
        return {};
    }
}

/** The user's choices that differ from each calendar's default, by calendar id. Kept on this device. */
export const calendarSelectionStore = writable<Record<string, boolean>>(readSelection());

/** The main calendar is always shown; any other follows the user's choice, else its default. */
export function isCalendarShown(source: CalendarSourceInterface, selection: Record<string, boolean>): boolean {
    return source.primary || (selection[source.id] ?? source.selectedByDefault);
}

/** Ticks or unticks a calendar. A choice equal to the default is not kept, so the calendar follows its default again. */
export function setCalendarChoice(source: CalendarSourceInterface, shown: boolean): void {
    const next = { ...get(calendarSelectionStore) };
    if (shown === source.selectedByDefault) {
        delete next[source.id];
    } else {
        next[source.id] = shown;
    }
    calendarSelectionStore.set(next);
    localStorage.setItem(SELECTION_KEY, JSON.stringify(next));
}

/**
 * The meetings of the shown calendars. A meeting is kept if one of its calendars is shown, so a meeting the user
 * is invited to stays when they untick the colleague's calendar that also holds it. A meeting from a calendar the
 * module did not publish is kept.
 */
export function visibleEvents(
    events: Map<string, CalendarEventInterface>,
    sources: Map<string, CalendarSourceInterface>,
    selection: Record<string, boolean>,
): Map<string, CalendarEventInterface> {
    const isShown = (calendarId: string) => {
        const source = sources.get(calendarId);
        return source === undefined || isCalendarShown(source, selection);
    };
    return new Map(
        [...events].filter(([, event]) => event.calendarIds === undefined || event.calendarIds.some(isShown)),
    );
}

/** The calendars whose meetings are in the agenda. */
export const shownCalendarsStore = derived([calendarSourcesStore, calendarSelectionStore], ([$sources, $selection]) =>
    [...$sources.values()].filter((source) => isCalendarShown(source, $selection)),
);

/** The meetings the agenda, the reminders and the mini window show: those of the shown calendars. */
export const calendarEventsStore = derived(
    [allCalendarEventsStore, calendarSourcesStore, calendarSelectionStore],
    ([$events, $sources, $selection]) => visibleEvents($events, $sources, $selection),
);
