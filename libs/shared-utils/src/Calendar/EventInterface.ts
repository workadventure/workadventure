export interface CalendarEventInterface {
    id: string;
    title: string;
    description: string;
    start: Date;
    end: Date;
    allDay?: boolean;
    resource?: {
        body?: {
            content?: string;
            contentType?: string;
        };
        onlineMeeting?: {
            joinUrl?: string;
            passcode?: string;
            /**
             * True when the conference of this event is a WorkAdventure meeting (booked through the
             * WorkAdventure add-on of the calendar provider). Such a meeting happens inside
             * WorkAdventure: joining it is a navigation, not an external link.
             */
            isWorkAdventure?: boolean;
        };
    };
    /**
     * Name of the calendar holding this meeting, for modules that read several calendars of the account.
     * Shown on the meeting once the agenda holds meetings from more than one calendar.
     */
    calendarName?: string;
    /**
     * Ids of the calendars holding this meeting (one per copy, once the module collapsed the copies), matching
     * CalendarSourceInterface.id. A meeting without it is always shown.
     */
    calendarIds?: string[];
}

/** One calendar of the user's account, published by the calendar module so the user can pick the ones shown. */
export interface CalendarSourceInterface {
    id: string;
    name: string;
    /** The main calendar of the account: always shown. */
    primary: boolean;
    /**
     * Shown unless the user unticked it: the calendars the user owns. A colleague's calendar the user can edit
     * (a delegation) is not, or an assistant would see the meetings of everyone they manage.
     */
    selectedByDefault: boolean;
}

/**
 * Whether a calendar is shown, so read: the main calendar always; any other follows the user's choice (by calendar
 * id, only the choices that differ from the default are kept), else its default.
 */
export function isCalendarShown(source: CalendarSourceInterface, selection: Record<string, boolean>): boolean {
    return source.primary || (selection[source.id] ?? source.selectedByDefault);
}

/**
 * How far ahead the agenda looks: a week, so the user can see the days ahead and not only the next meeting.
 * A panel that stopped at midnight was empty every evening, and hid the 9am meeting the user needed to see
 * before logging off.
 */
export const CALENDAR_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;

/**
 * The time window the agenda displays: from now to CALENDAR_WINDOW_MS later.
 *
 * Both bounds move with the clock, so an ongoing meeting stays visible (calendar APIs filter on the
 * event end time) while a finished one drops out on the next refresh.
 */
export function calendarWindow(now: Date = new Date()): { from: Date; to: Date } {
    return { from: now, to: new Date(now.getTime() + CALENDAR_WINDOW_MS) };
}
