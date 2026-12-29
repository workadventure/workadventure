import type { GoogleEvent } from "./google.ts";

/** What the module receives. Dates are ISO instants, or "YYYY-MM-DD" for an all-day event. */
export interface AgendaEvent {
    id: string;
    title: string;
    description: string;
    start: string;
    end: string;
    allDay: boolean;
    /** Whether the person is taken during this event: what sets their status to busy. */
    busy: boolean;
    joinUrl?: string;
    isWorkAdventure?: boolean;
}

export function toAgendaEvents(items: GoogleEvent[], worldUrl: string): AgendaEvent[] {
    const worldHost = new URL(worldUrl).host;
    return items.flatMap((item) => {
        const allDay = item.start?.date !== undefined;
        const start = item.start?.dateTime ?? item.start?.date;
        const end = item.end?.dateTime ?? item.end?.date;
        const declined = item.attendees?.some((a) => a.self && a.responseStatus === "declined");
        // "workingLocation" entries say where someone works that day: they are not meetings.
        if (!start || !end || declined || item.status === "cancelled" || item.eventType === "workingLocation") {
            return [];
        }
        const worldLink = [item.location, item.description]
            .flatMap((text) => text?.match(/https:\/\/[^\s"'<>]+/g) ?? [])
            .find((link) => URL.canParse(link) && new URL(link).host === worldHost);
        const videoLink =
            item.hangoutLink ?? item.conferenceData?.entryPoints?.find((e) => e.entryPointType === "video")?.uri;
        const joinUrl = worldLink ?? (videoLink?.startsWith("https://") ? videoLink : undefined);
        return [
            {
                id: item.id,
                title: item.summary ?? "(sem título)",
                description: item.description ?? "",
                start,
                end,
                allDay,
                busy: !allDay && item.transparency !== "transparent",
                ...(joinUrl ? { joinUrl, isWorkAdventure: joinUrl === worldLink } : {}),
            },
        ];
    });
}
