import { AvailabilityStatus } from "@workadventure/messages";

export interface BusyMeeting {
    id: string;
    start: Date;
    end: Date;
    busy: boolean;
    isWorkAdventure?: boolean;
}

export interface BusyState {
    /** Whether the current "busy" status was set by the agenda, so it is the agenda that takes it back. */
    setByAgenda: boolean;
    /** Meetings already acted on: someone who goes back online during one is not made busy again. */
    handled: Set<string>;
}

/**
 * The status to apply now, if any. A meeting held in WorkAdventure is left alone: "busy" would turn off the camera and
 * microphone the person needs for it. A status the person chose is never replaced.
 */
export function nextStatus(
    state: BusyState,
    meetings: BusyMeeting[],
    current: AvailabilityStatus,
    enabled: boolean,
    now: Date,
): AvailabilityStatus | undefined {
    const ongoing = meetings.filter(
        (meeting) => meeting.busy && !meeting.isWorkAdventure && meeting.start <= now && now < meeting.end,
    );

    if (!enabled || ongoing.length === 0) {
        if (!state.setByAgenda) {
            return undefined;
        }
        state.setByAgenda = false;
        return current === AvailabilityStatus.BUSY ? AvailabilityStatus.ONLINE : undefined;
    }

    const fresh = ongoing.filter((meeting) => !state.handled.has(meeting.id));
    if (fresh.length === 0) {
        return undefined;
    }
    // AWAY is what WorkAdventure shows when its tab is not the one in front, as during a video call elsewhere.
    const free = current === AvailabilityStatus.ONLINE || current === AvailabilityStatus.AWAY;
    if (!free && !(state.setByAgenda && current === AvailabilityStatus.BUSY)) {
        return undefined;
    }
    fresh.forEach((meeting) => state.handled.add(meeting.id));
    state.setByAgenda = true;
    return free ? AvailabilityStatus.BUSY : undefined;
}
